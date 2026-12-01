#!/usr/bin/env python3
"""Patch the freshly built preinstalled Android-x86 image so it boots
reliably everywhere, including hosts without KVM (TCG/software emulation).

Root-cause fixes baked into the image (all verified on real boots):

1. GRUB menu.lst kernel lines get `noapic nomodeset vga=791`:
   - noapic      : under TCG the guest APIC/timer combo stalls the boot at
                   "Detecting Android-x86... found at /dev/..."; the PIC
                   path is reliable everywhere (harmless under KVM/WHPX).
   - nomodeset   : the bochs-drm KMS driver dies in a TTM use-after-free
                   (ttm_bo_vm_open -> kernel panic -> reboot loop) when
                   SurfaceFlinger opens the DRM device. No KMS = no crash.
   - vga=791     : 1024x768 VBE mode set by the firmware so the built-in
                   vesafb provides /dev/graphics/fb0 -> SurfaceFlinger has
                   a framebuffer and the UI is visible.
2. `e2fsck -fy` on the ext4 partition: the image must be 100% clean, any
   bitmap inconsistency makes ext4 remount read-only on first write, which
   aborts both zygotes ("Error changing dalvik-cache ownership : Read-only
   file system") and boot never completes.

The patch runs entirely in user space: qemu-img convert -> dd the ext4
partition out -> debugfs (e2fsprogs) rewrite menu.lst -> fsck -> dd back ->
qcow2 again. No root, no loop devices, no libguestfs.
"""

import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

PART_START = 63          # sectors; Android-x86 MBR layout (GRUB in the gap)
PART_SECTORS = 16771797  # 512-byte sectors of the single ext4 partition
FIX = "noapic nomodeset vga=791"


def sh(cmd, **kw):
    r = subprocess.run(cmd, capture_output=True, text=True, **kw)
    if r.returncode not in (0, 1, 2):  # fsck returns 1/2 for "repaired"
        raise RuntimeError(f"{cmd} -> rc={r.returncode}\n{r.stdout}\n{r.stderr}")
    return r.stdout


def debugfs(img: Path, cmd: str) -> str:
    r = subprocess.run(["debugfs", "-R", cmd, str(img)],
                       capture_output=True, text=True)
    if r.returncode != 0 and not r.stdout:
        raise RuntimeError(f"debugfs {cmd} failed: {r.stderr}")
    return r.stdout


def main():
    qimg = Path(sys.argv[1] if len(sys.argv) > 1 else
                "vm/android-x86-8.1-r6-preinstalled.qcow2").resolve()
    if not qimg.exists():
        sys.exit(f"image not found: {qimg}")

    tools = []  # PATH must contain qemu-img, debugfs, fsck.ext4
    missing = [t for t in ("qemu-img", "debugfs", "fsck.ext4")
               if not shutil.which(t)]
    if missing:
        sys.exit(f"missing tools on PATH: {missing} "
                 f"(apt-get install -y qemu-utils e2fsprogs)")

    with tempfile.TemporaryDirectory(prefix="e02img.") as td:
        td = Path(td)
        raw = td / "disk.raw"
        p1 = td / "part.img"
        out = td / "disk.qcow2"

        print("[1/6] qcow2 -> raw (sparse)")
        sh(["qemu-img", "convert", "-O", "raw", "-S", "1M", str(qimg), str(raw)])

        print("[2/6] extract ext4 partition")
        sh(["dd", f"if={raw}", f"of={p1}", "bs=512",
            f"skip={PART_START}", f"count={PART_SECTORS}",
            "conv=sparse", "status=none"])

        print("[3/5] patch /grub/menu.lst via debugfs")
        menu = debugfs(p1, "cat /grub/menu.lst")
        patched = re.sub(r"^(\tkernel\s+\S+\s+.*)$",
                         rf"\1 {FIX}", menu, flags=re.M)
        if FIX not in patched:
            sys.exit("menu.lst patch produced no fixed kernel lines")
        (td / "menu.lst.new").write_text(patched)
        print(patched)
        sh(["debugfs", "-w", "-R", "rm /grub/menu.lst", str(p1)])
        sh(["debugfs", "-w", "-R",
            f"write {td / 'menu.lst.new'} /grub/menu.lst", str(p1)])

        print("[4/5] patch Android ramdisk: adb-over-TCP + early slirp IP")
        sh(["debugfs", "-R", "dump /android-8.1-r6/ramdisk.img " + str(td / "ramdisk.img"), str(p1)])
        rd = td / "rd"
        rd.mkdir()
        # cpio is available on ubuntu runners
        sh(["sh", "-c", f"cd {rd} && gzip -dc {td}/ramdisk.img | cpio -idm --quiet"])
        dp = rd / "default.prop"
        props = dp.read_text()
        extra = ""
        if "persist.adb.tcp.port" not in props:
            extra += "persist.adb.tcp.port=5555\n"
        if "ro.adb.secure" not in props:
            extra += "ro.adb.secure=0\n"
        if extra:
            dp.write_text(props + "\n# Engine02 bundle defaults\n" + extra)
        rc = rd / "init.android_x86_64.rc"
        rcsrc = rc.read_text()
        if "engine2-net" not in rcsrc:
            rcsrc += (
                "\n# Engine02: bring the slirp NIC up before the framework\n"
                "# (DHCP only starts once ConnectivityService is up, but the\n"
                "# host bridge needs ADB reachable from the first seconds).\n"
                "on boot\n"
                "    exec u:r:init:s0 -- /system/bin/sh -c \"i=0; while [ $i -lt 45 ]; do for d in wifi_eth eth0; do if ip link show $d >/dev/null 2>&1; then ip addr add 10.0.2.15/24 dev $d 2>/dev/null; ip route add default via 10.0.2.2 2>/dev/null; exit 0; fi; done; sleep 1; i=$((i+1)); done\"\n"
            )
            rc.write_text(rcsrc)
        sh(["sh", "-c", f"cd {rd} && find . | cpio -o -H newc --quiet | gzip -9 > {td}/ramdisk.new"])
        sh(["debugfs", "-w", "-R", "rm /android-8.1-r6/ramdisk.img", str(p1)])
        sh(["debugfs", "-w", "-R",
            f"write {td / 'ramdisk.new'} /android-8.1-r6/ramdisk.img", str(p1)])

        print("[5/5] fsck.ext4 -fy (must be 100% clean)")
        sh(["fsck.ext4", "-fy", str(p1)])

        print("[6/6] splice back and rebuild qcow2")
        sh(["dd", f"if={p1}", f"of={raw}", "bs=512", f"seek={PART_START}",
            "conv=notrunc,sparse", "status=none"])
        sh(["qemu-img", "convert", "-O", "qcow2", str(raw), str(out)])

        size = out.stat().st_size
        if size < 200_000_000:
            sys.exit(f"patched image suspiciously small: {size}")
        shutil.move(out, qimg)
        print(f"OK: {qimg} ({size} bytes) now boots with: {FIX}")


if __name__ == "__main__":
    main()
