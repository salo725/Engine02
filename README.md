# Engine02

[![CI](https://github.com/salo725/Engine02/actions/workflows/ci.yml/badge.svg)](https://github.com/salo725/Engine02/actions/workflows/ci.yml)

A lightweight **Android emulator for low-end PCs, written in Rust** - targeting
Free Fire / PUBG-class games on machines with 2-3 GB RAM.

- Pure Rust runtime (engine, bridge, keymap, UI, CLI). No Python, no shell glue.
- QEMU VM backend (the same architectural decision as Google's Android Emulator) with
  KVM on Linux, WHPX/HAX on Windows, and automatic fallback detection.
- Prebuilt Android-x86 images with a guided in-window installer - **no AOSP compilation**.
- Hardware bridge in pure Rust: ADB (server + sync protocols), VNC screen, GPU vendor
  detection (Intel / AMD / NVIDIA), audio, NAT networking, performance tuning.

![Engine02 main window](docs/screenshot-main.png)

## Status

| Check | Result |
|---|---|
| Tests | 31 unit tests green (`cargo test --workspace`) |
| Selftest | `engine2-cli selftest` 6/6 PASS |
| CI | Windows + Linux release builds with caching |
| Docs | [Reverse engineering](docs/REVERSE_ENGINEERING.md) - [Architecture](docs/ARCHITECTURE.md) - [Status](docs/IMPLEMENTATION_STATUS.md) |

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

First run:
1. **Images tab** -> download `platform-tools` (adb) and an Android-x86 installer ISO
   (optional SHA-256 supported).
2. Press **Start** -> the guided Android installer runs inside the embedded guest screen.
3. After installation, tick "boot from disk (skip ISO)" in Settings, press Start again.
4. **Screen tab** -> Screenshot / volume / vibration / Optimize (tune + trim).
5. Install APKs in the **Apps** tab (path + Install; list + uninstall).
6. Map keys in the **Keymap** tab (WASD movement, right-drag camera look).

Headless control:

```bash
engine2-cli doctor                 # environment report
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
  engine2-core       instance config, QEMU argv builder, accel probes, VM lifecycle
  engine2-bridge     ADB + VNC + GPU + audio + net + perf bridges (the hardware layer)
  engine2-keymap     keyboard/mouse -> touch translation, JSON profiles
  engine2-image      image download/verify, zip, qemu-img, game trim
  engine2-settings   atomic JSON settings
  engine2-ui         the desktop GUI (egui/eframe), binary `engine2`
  engine2-cli        headless control, binary `engine2-cli`
.github/workflows/   ci.yml (Win+Linux, rust-cache, artifacts), release.yml (tags)
docs/                reverse engineering, architecture, implementation status
```

## License

MIT - see [LICENSE](LICENSE).
