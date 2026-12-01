# Engine02

[![CI](https://github.com/salo725/Engine02/actions/workflows/ci.yml/badge.svg)](https://github.com/salo725/Engine02/actions/workflows/ci.yml)

A lightweight **Android emulator for low-end PCs, written in Rust** - targeting
Free Fire / PUBG-class games on machines with 2-3 GB RAM.

- Pure Rust runtime (engine, bridge, keymap, UI, CLI). No Python, no shell glue.
- QEMU VM backend (the same architectural decision as Google's Android Emulator) with
  KVM on Linux, WHPX/HAX on Windows, and automatic fallback detection.
- **All-in-one bundle: one download contains the emulator AND the Android OS.**
  The preinstalled Android-x86 image ships inside the release folder next to a
  bundled QEMU runtime and adb - open it, press Start, Android boots. No installer,
  no first-run downloads, nothing else to install.
- Hardware bridge in pure Rust: ADB (server + sync protocols), VNC screen, GPU vendor
  detection (Intel / AMD / NVIDIA), audio, NAT networking, performance tuning.

![Engine02 main window with the right-side control panel](docs/screenshots/ui-main-bundle.png)

## The all-in-one release bundle

```text
Engine02/                       <- one ZIP download, unzip and run
  engine2(.exe)                 desktop app (Rust + egui)
  engine2-cli(.exe)             headless CLI
  image/android-x86-8.1-r6-preinstalled.qcow2   preinstalled Android OS
  runtime/qemu/                 qemu-system-x86_64 + qemu-img + BIOS + libs
  tools/platform-tools/         adb (Google platform-tools)
```

How the integrated system works:

- the Android OS is **preinstalled** in the image, built unattended in CI
  (`scripts/autoinstall.py`: GRUB -> Advanced options -> Auto Installation,
  with on-screen screenshot verification at every step);
- the app detects this layout next to the executable (`engine2-core::Bundle`)
  and prefers the bundled runtime automatically;
- first launch creates a per-instance **copy-on-write qcow2 overlay** on top of
  the read-only bundled image - every instance boots the pristine OS and keeps
  its own data (installed APKs, game saves) in the overlay;
- without the bundle, Engine02 still works the classic way: guided installer
  ISO + host QEMU + downloadable platform-tools.

## Interface

LDPlayer-style layout (see the [control-layout teardown](docs/REVERSE_ENGINEERING.md)
with captured competitor screenshots):

- **left panel** - navigation tabs: Screen / Apps / Keymap / Images / Settings / Logs;
- **center** - the embedded guest screen (pure-Rust VNC client -> egui texture);
- **right panel** - persistent quick controls: Back / Home / Recents, volume +10/-10,
  screenshot (Ctrl+Alt+S), vibrate, one-click APK install, keymap on/off, optimize,
  fullscreen toggle;
- **bottom rail** - QEMU path, acceleration (hw vs software), GPU, data root.

![Engine02 status bar detecting the bundled QEMU runtime](docs/screenshots/ui-main-bundle.png)

## Status

| Check | Result |
|---|---|
| Tests | unit tests green (`cargo test --workspace`) |
| Selftest | `engine2-cli selftest` 6/6 PASS |
| CI | Windows + Linux release builds with caching |
| Image CI | unattended Android-x86 auto-install in QEMU, screenshot-verified + boot-patched |
| Full-boot verification | real TCG boot reached the Android home screen (no KVM required) |
| Docs | [Reverse engineering](docs/REVERSE_ENGINEERING.md) - [Architecture](docs/ARCHITECTURE.md) - [Status](docs/IMPLEMENTATION_STATUS.md) |

### Boot reliability (v0.2.1)

The bundled image boots hands-off on ANY host, including those without
KVM/WHPX (pure software emulation). Fixes baked into the image by
`scripts/patch_image.py` and into the engine launch:

| Problem | Fix |
|---|---|
| Boot stalls at "found at /dev/vda1" under TCG (guest APIC/timer) | `noapic` on every GRUB kernel line |
| Kernel panic in `ttm_bo_vm_open` (bochs-drm TTM use-after-free) the moment SurfaceFlinger starts -> reboot loop | engine launches `-vga cirrus` (no DRM/KMS driver; built-in vesafb gives fb0) |
| Black guest screen with no framebuffer | `vga=791` -> VESA 1024x768 graphics mode |
| ext4 remounts read-only (dirty bitmaps) -> zygote aborts "dalvik-cache ownership" | `e2fsck -fy` in CI + after every image patch |
| ADB unreachable (adbd USB-only, DHCP starts late) | `persist.adb.tcp.port=5555`, `ro.adb.secure=0`, early static slirp IP 10.0.2.15 |
| zygote JNI aborts on feature-poor CPUs | engine launches `-cpu max` under TCG |

## Quick start (all-in-one bundle)

1. Download the `Engine02-*-all-in-one` archive for your OS from
   [Releases](https://github.com/salo725/Engine02/releases) (Windows and Linux).
2. Unzip anywhere, run `engine2` (GUI) or `engine2-cli` (headless).
3. Press **Start** - Android boots from the bundled image.

## Quick start (from source)

```bash
# Linux: install qemu + enable KVM
sudo apt install qemu-system-x86 libxkbcommon-x11-0
cargo run --release -p engine2-ui
```

```powershell
# Windows: enable "Windows Hypervisor Platform", install QEMU, then
cargo run --release -p engine2-ui
```

First run without the bundle:
1. **Images tab** -> download `platform-tools` (adb) and an Android-x86 installer ISO
   (optional SHA-256 supported).
2. Press **Start** -> the guided Android installer runs inside the embedded guest screen.
3. After installation, tick "boot from disk (skip ISO)" in Settings, press Start again.
4. **Screen tab** -> Screenshot / volume / vibration / Optimize (tune + trim).
5. Install APKs in the **Apps** tab (path + Install; list + uninstall).
6. Map keys in the **Keymap** tab (WASD movement, right-drag camera look).

Headless control:

```bash
engine2-cli doctor                 # environment report incl. bundle detection
engine2-cli selftest               # pure-logic checks (CI-safe)
engine2-cli start --wait           # boot and wait for sys.boot_completed
engine2-cli install game.apk
engine2-cli shell pm list packages -3
engine2-cli screenshot out.png
engine2-cli trim                   # performance tunes + bloat trim
engine2-cli stop
```

## The low-end playbook

- Guest defaults: **2048 MB RAM, up to 4 cores, 720p**, sparse 8 GiB disk.
- Hardware accel is probed (`qemu -accel help`); TCG-only hosts get a visible warning.
- After boot: animation scales zeroed, bloat packages disabled (GMS/Play untouched).
- Sparse disks keep installs small; the trim list and tuning are one click.

## Repository layout

```
crates/
  engine2-core       instance config, bundle detection, QEMU argv builder, VM lifecycle
  engine2-bridge     ADB + VNC + GPU + audio + net + perf bridges (the hardware layer)
  engine2-keymap     keyboard/mouse -> touch translation, JSON profiles
  engine2-image      image download/verify, overlays, zip, qemu-img, game trim
  engine2-settings   atomic JSON settings
  engine2-ui         the desktop GUI (egui/eframe), binary `engine2`
  engine2-cli        headless control, binary `engine2-cli`
scripts/
  autoinstall.py             unattended Android install driver (QEMU monitor)
  pack-runtime-linux.sh      self-contained QEMU runtime for the bundle
  pack-runtime-windows.ps1   MSYS2-based QEMU runtime for the bundle
.github/workflows/
  ci.yml                     build + test (Win+Linux, rust-cache, artifacts)
  prepare-image.yml          build the preinstalled Android image (qcow2)
  release.yml                assemble the all-in-one bundles + publish
docs/                reverse engineering (+ competitor screenshots), architecture, status
```

## License

MIT - see [LICENSE](LICENSE).
