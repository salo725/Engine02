#!/usr/bin/env python3
"""Engine02 image preparer: installs Android-x86 8.1-r6 onto a raw disk fully
unattended, by driving the QEMU monitor (screendump + sendkey).

Produces a compressed qcow2 system image that Engine02 bundles into its
all-in-one release package, so end users never install anything:
    open exe -> press Start -> Android boots.

Verified key sequence (android-x86_64-8.1-r6 GRUB menu):
  top menu:     down x3 -> Enter   (opens "Advanced options...")
  submenu:      down x3 -> Enter   (selects "Auto Installation")
"""
import os
import subprocess
import sys
import time

VM = os.environ.get("VM_DIR", os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "vm"))
ISO = os.environ.get("ISO", os.path.join(VM, "android-x86_64-8.1-r6.iso"))
DISK = os.environ.get("DISK", os.path.join(VM, "disk.raw"))
OUT = os.environ.get("SHOT_DIR", os.path.join(VM, "shots"))
MON = os.path.join(VM, "monitor.sock")
QEMU = os.environ.get("QEMU", "qemu-system-x86_64")
RAM = os.environ.get("VM_RAM", "2048")
ACCEL = "kvm:tcg" if os.path.exists("/dev/kvm") else "tcg"

os.makedirs(OUT, exist_ok=True)


def sh(cmd):
    print("+", " ".join(cmd), flush=True)
    return subprocess.run(cmd, capture_output=True, text=True)


class Mon:
    def __init__(self, path=MON):
        while not os.path.exists(path):
            time.sleep(0.5)
        for _ in range(40):
            try:
                import socket
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(path)
                self.s.settimeout(5)
                self._drain()
                return
            except OSError:
                time.sleep(0.5)
        raise RuntimeError("cannot connect to monitor")

    def _drain(self):
        try:
            while True:
                b = self.s.recv(65536)
                if not b:
                    break
        except Exception:
            pass

    def cmd(self, c):
        self.s.sendall((c + "\n").encode())
        time.sleep(0.25)
        self._drain()

    def shot(self, name):
        ppm = os.path.join(OUT, name + ".ppm")
        png = os.path.join(OUT, name + ".png")
        self.cmd("screendump " + ppm)
        for _ in range(20):
            if os.path.exists(ppm):
                break
            time.sleep(0.25)
        if not os.path.exists(ppm):
            return None
        try:
            from PIL import Image
            Image.open(ppm).save(png)
            os.remove(ppm)
            return png
        except Exception as e:
            print("convert fail", e)
            return ppm

    def key(self, k):
        self.cmd("sendkey " + k)


def screen_differs(a, b):
    """True when the two raw PPM files differ meaningfully (progress indicator)."""
    try:
        sa, sb = os.path.getsize(a), os.path.getsize(b)
        if sa != sb:
            return True
        with open(a, "rb") as fa, open(b, "rb") as fb:
            da, db = fa.read(), fb.read()
        diff = sum(1 for i in range(0, min(len(da), len(db)), 3)
                   if da[i:i + 3] != db[i:i + 3])
        return diff > 500
    except Exception:
        return True


def main():
    if os.path.exists(DISK):
        os.remove(DISK)
    r = sh(["qemu-img", "create", "-f", "raw", DISK, "8G"])
    if r.returncode != 0:
        print(r.stderr)
        sys.exit(1)

    qemu_cmd = [
        QEMU, "-machine", "pc,accel=" + ACCEL, "-cpu", "qemu64",
        "-smp", "2", "-m", RAM,
        "-drive", "file=" + DISK + ",format=raw,if=ide,index=0",
        "-drive", "file=" + ISO + ",media=cdrom,index=1",
        "-boot", "d", "-display", "none",
        "-monitor", "unix:" + MON + ",server,nowait",
        "-serial", "file:" + os.path.join(VM, "serial-install.log"),
        "-nic", "none",
    ]
    print("accel:", ACCEL, flush=True)
    proc = subprocess.Popen(qemu_cmd, stdout=open(os.path.join(VM, "qemu-install.out"), "wb"),
                            stderr=subprocess.STDOUT)
    mon = None
    try:
        time.sleep(10)
        mon = Mon()

        # --- GRUB top menu: open Advanced options ---
        for _ in range(3):
            mon.key("down")
            time.sleep(0.3)
        mon.key("ret")
        time.sleep(1.5)
        mon.shot("grub-submenu")

        # --- submenu: Auto Installation ---
        for _ in range(3):
            mon.key("down")
            time.sleep(0.3)
        mon.key("ret")
        print("auto-install selected", flush=True)

        # The installer shows a final confirmation dialog:
        #   "The installer will erase the whole /dev/sda ... Are you sure?"
        # with <No> pre-selected. Send (Left, Enter) pairs on a schedule so
        # the confirmation lands as soon as the dialog is up (stray keys sent
        # earlier are harmless). Verified against the captured screenshots.
        mon.shot("installer-before-confirm")
        for attempt in range(6):
            time.sleep(30)
            mon.key("left")
            time.sleep(0.4)
            mon.key("ret")
            mon.shot("confirm-%02d" % attempt)
            print("confirmation attempt", attempt, flush=True)
        mon.shot("after-confirm")

        # --- poll installer progress ---
        last_ppm = None
        stable = 0
        disk_base = os.path.getsize(DISK)
        deadline = time.time() + 30 * 60
        i = 0
        wrote_data = False
        while time.time() < deadline:
            time.sleep(25)
            i += 1
            ppm = os.path.join(OUT, "progress-%02d.ppm" % i)
            mon.cmd("screendump " + ppm)
            for _ in range(20):
                if os.path.exists(ppm):
                    break
                time.sleep(0.25)
            try:
                from PIL import Image
                Image.open(ppm).save(os.path.join(OUT, "progress-%02d.png" % i))
            except Exception:
                pass
            # The guest writes ~1.5-2 GB during a real install; growth past
            # 400 MB proves the format+copy phase really started.
            growth = os.path.getsize(DISK) - disk_base
            if growth > 400 * 1024 * 1024:
                wrote_data = True
            if last_ppm and os.path.exists(last_ppm) and os.path.exists(ppm):
                if not screen_differs(last_ppm, ppm):
                    stable += 1
                else:
                    stable = 0
            last_ppm = ppm
            print("poll %d: stable=%d growth=%.1f MB wrote_data=%s"
                  % (i, stable, growth / 1048576.0, wrote_data), flush=True)
            # Screen static for >=4 polls AND the disk actually received the
            # install => finished (typically the post-install reboot menu).
            if stable >= 4 and wrote_data and i >= 9:
                print("install complete (disk wrote + screen stable)", flush=True)
                break
        mon.shot("final-state")
        mon.cmd("quit")
        time.sleep(2)
        proc.terminate()
    finally:
        try:
            if mon:
                mon.s.close()
        except Exception:
            pass

    # --- compress to qcow2 ---
    out_img = os.environ.get("OUT_IMG", os.path.join(VM, "android-x86-8.1-r6-preinstalled.qcow2"))
    if os.path.exists(out_img):
        os.remove(out_img)
    r = sh(["qemu-img", "convert", "-c", "-O", "qcow2", DISK, out_img])
    if r.returncode != 0:
        print(r.stderr)
        sys.exit(1)
    size = os.path.getsize(out_img)
    print("image ready:", out_img, size, "bytes", flush=True)
    if size < 200 * 1024 * 1024:
        print("FATAL: qcow2 suspiciously small - the install did not complete", flush=True)
        sys.exit(2)

    # --- smoke boot from disk (no CD) to prove it boots ---
    smoke_png = os.path.join(VM, "smoke-boot.png")
    smoke_ppm = os.path.join(VM, "smoke-boot.ppm")
    smoke = subprocess.Popen([
        QEMU, "-machine", "pc,accel=" + ACCEL, "-cpu", "qemu64", "-smp", "2",
        "-m", RAM, "-drive", "file=" + out_img + ",format=qcow2,if=ide,index=0",
        "-boot", "c", "-display", "none",
        "-monitor", "unix:" + MON + ",server,nowait",
        "-vga", "std",
    ], stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT)
    try:
        time.sleep(10)
        mon2 = Mon()
        time.sleep(100)
        mon2.cmd("screendump " + smoke_ppm)
        time.sleep(1)
        try:
            from PIL import Image
            Image.open(smoke_ppm).save(smoke_png)
            os.remove(smoke_ppm)
        except Exception:
            pass
        mon2.cmd("quit")
    finally:
        time.sleep(2)
        smoke.terminate()
    print("smoke boot captured:", smoke_png, os.path.exists(smoke_png), flush=True)
    print("ALL DONE", flush=True)


if __name__ == "__main__":
    main()
