# Implementation status - Engine02 v0.1.0

Everything below is **implemented and compiled**, unit-tested in this repository, and
built on GitHub Actions for Windows and Linux.

## Verified in this session

| Check | Result |
|---|---|
| `cargo check --workspace` | 0 errors, 0 warnings |
| `cargo test --workspace` | 31 tests passed (core 9, bridge 11, keymap 5, image 3, settings 3) |
| `engine2-cli selftest` | 6/6 PASS |
| `engine2-cli doctor` | works, honest environment report |
| GUI under Xvfb | runs, renders; real screenshot: `docs/screenshot-main.png` |
| CI | Windows + Linux builds with rust-cache (see Actions tab) |

## Feature matrix (v0.1)

- Rust-only runtime: no Python, no shell wrappers, no Java tooling.
- QEMU VM backend with KVM/WHPX/HAX/TCG auto-selection and TCG fallback warning.
- Guest screen embedded in the UI via a pure-Rust RFB client; pointer + keyboard input
  forwarded; right-drag camera-look.
- Keymap engine: JSON profiles, two built-in starter templates (shooter/MOBA), in-UI
  editor, hold-to-repeat movement, anchor-based relative swipes.
- ADB bridge in pure Rust (server protocol + sync protocol): connect, shell, push/pull,
  install/uninstall, package list, boot detection, volume, vibration, screenshot.
- Image manager: Android-x86 8.1/9.0 sources with SHA-256 verification, Google
  platform-tools download/extract, qemu-img sparse disk creation.
- Game optimization: animation-scale tuning + conservative bloat disable list (GMS and
  Play Store untouched - games need them).
- Settings: RAM/CPU/resolution/GPU mode/audio/ADB port/port forwards/paths/extra args,
  persisted atomically; instance manager with per-instance ports.
- CLI for scripting and CI: doctor/selftest/start/stop/status/install/shell/screenshot/trim.

## What v0.1 does NOT do yet (roadmap v0.2)

1. Host-GL translation layer for guest OpenGL (LDPlayer "Graphics Engine" equivalent) -
   the biggest performance lever left; requires a per-vendor virgl/venus pipeline.
2. VM snapshots / pause-resume (needs QMP control channel).
3. Macro recorder; per-game template library downloads.
4. Multi-instance single-window management (model + ports are ready; UI drives one VM).
5. Gamepad (virtio-input) and FPS cap/overlay.

## Reproducing the verification

```bash
cargo test --workspace          # unit tests
cargo run -p engine2-cli -- selftest
cargo run -p engine2-cli -- doctor
cargo run -p engine2 --         # GUI (needs a display or Xvfb)
```
