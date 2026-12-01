# Implementation status - Engine02 v0.2

Everything below is **implemented and compiled**, unit-tested in this repository, and
built on GitHub Actions for Windows and Linux.

## Verified in this session

| Check | Result |
|---|---|
| `cargo check --workspace` | 0 errors |
| `cargo test --workspace` | 36 tests passed (core 11, bridge 11, keymap 5, image 4, settings 3, ui/cli compile) |
| `engine2-cli selftest` | 6/6 PASS |
| `engine2-cli doctor` inside an assembled bundle | detects all-in-one layout: image + bundled qemu + qemu-img |
| GUI under Xvfb | runs, renders; screenshot: `docs/screenshots/ui-main-bundle.png` (right panel + bundled qemu in status bar) |
| Image CI | `prepare-image.yml`: unattended Android-x86 auto-install driven through the QEMU monitor, screendumps archived as artifacts |
| CI | Windows + Linux builds with rust-cache (see Actions tab) |
| Release v0.2.0 | all-in-one bundles published: Engine02-linux-x64-all-in-one.tar.gz (904 MB) + Engine02-windows-x64-all-in-one.zip (1124 MB) |
| Live boot on CI | bundled Android-x86 boots inside the real UI: `docs/screenshots/ui-android-booting.png` (GRUB -> /dev/vda1) |

## v0.2 additions (this release's focus: "one download, everything included")

1. **All-in-one bundle** (`engine2-core::Bundle`): detects `image/`, `runtime/qemu/`,
   `tools/platform-tools/` next to the executable. GUI, CLI and doctor all prefer the
   bundled runtime. Zero external installs or downloads.
2. **Preinstalled Android image built by CI**: `prepare-image.yml` boots the Android-x86
   8.1-r6 installer in QEMU on the runner (KVM), drives GRUB -> Advanced options ->
   Auto Installation through `sendkey`, confirms the erase dialog, watches disk growth
   to prove the copy phase ran, compresses to qcow2, then smoke-boots the image -
   every step screenshot-verified from artifact uploads.
3. **Copy-on-write instances**: first start creates a qcow2 overlay per instance over
   the read-only bundled image (`engine2-image::create_overlay`); shared base, private
   data, instant "reinstall" by deleting the overlay.
4. **Right-side control panel** (LDPlayer arrangement): Back/Home/Recents, volume,
   screenshot, vibrate, APK install, keymap toggle, optimize, fullscreen.
5. **Bundle-aware launch pipeline**: `build_launch` gains disk format (raw/qcow2),
   bundled QEMU data dirs (`-L`) and spawn env (LD_LIBRARY_PATH for the bundled
   runtime); `instance::start` applies it.
6. **Release pipeline** (`release.yml`): builds Win+Linux, fetches the latest verified
   image artifact, packs self-contained QEMU runtimes (deb-closure on Linux, MSYS2 +
   ntldd walk on Windows), downloads platform-tools, assembles `Engine02-*-all-in-one`
   archives and publishes them on tag releases.

## Feature matrix (carried over from v0.1)

- QEMU VM backend with KVM/WHPX/HAX/TCG auto-selection and TCG fallback warning.
- Guest screen embedded in the UI via a pure-Rust RFB client; pointer + keyboard input
  forwarded; right-drag camera-look.
- Keymap engine: JSON profiles, two built-in starter templates, in-UI editor,
  hold-to-repeat movement, anchor-based relative swipes.
- ADB bridge in pure Rust (server protocol + sync protocol): connect, shell, push/pull,
  install/uninstall, package list, boot detection, volume, vibration, screenshot.
- Image manager: Android-x86 sources with SHA-256 verification, platform-tools
  download/extract, sparse disk creation, overlay creation.
- Game optimization: animation-scale tuning + conservative bloat disable list.
- Settings: RAM/CPU/resolution/GPU mode/audio/ADB port/port forwards/paths/extra args,
  persisted atomically; instance manager with per-instance ports.
- CLI for scripting and CI: doctor/selftest/start/stop/status/install/shell/screenshot/trim.

## What v0.2 does NOT do yet (roadmap v0.3)

1. Host-GL translation layer for guest OpenGL (LDPlayer "Graphics Engine" equivalent) -
   the biggest performance lever left; requires a per-vendor virgl/venus pipeline.
2. VM snapshots / pause-resume (needs QMP control channel).
3. Macro recorder; per-game template library downloads.
4. Multi-instance single-window management (model + ports are ready; UI drives one VM).
5. Gamepad (virtio-input) and FPS cap/overlay.

## Reproducing the verification

```bash
cargo test --workspace                     # unit tests
cargo run -p engine2-cli -- selftest       # logic smoke test
cargo run -p engine2-cli -- doctor         # bundle-aware environment report
cargo run -p engine2 --                    # GUI (needs a display or Xvfb)
python3 scripts/autoinstall.py             # rebuild the preinstalled image (CI)
```
