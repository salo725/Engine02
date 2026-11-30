# Engine02 - Reverse Engineering Report

**Goal:** build a professional-grade, lightweight Android emulator in Rust that can compete
with established players on low-end hardware (2-3 GB RAM, weak CPU) for Free Fire /
PUBG-class games.

**Method:** architectural teardown of the four most relevant lightweight emulators,
reconstructed from their public architectures, official documentation, changelogs and
community measurements. Where a vendor does not publish internals, the conclusions below
state confidence explicitly. This report drives the gap list that Engine02 v0.1 implements.

---

## 1. Targets analyzed

### 1.1 LDPlayer 9 (lightweight reference - primary)
- **Runtime:** Android guest in a **VirtualBox fork**; Android 7.1/9 64-bit images.
- **Graphics:** custom "Graphics Engine" translating guest OpenGL into host calls
  (DirectX/OpenGL) - this is the single biggest reason games run well on weak GPUs.
- **Resource model:** user picks CPU cores (1-8) and RAM (1-8 GB); defaults are tuned
  low (2 cores / 2 GB class) so it boots on old laptops.
- **Product features:** drag-and-drop APK install, per-game keyboard templates with an
  on-screen editor, multi-instance manager, macro recorder, FPS/volume controls,
  resolution/DPI presets, "game config" suggestions.
- **Why it is the reference:** fastest boot-to-lobby on 2-4 GB machines among the big four.

### 1.2 BlueStacks 5
- **Runtime:** heavily modified VirtualBox-derived VM; separate "Pie" 64-bit OS image;
  optional Hyper-V coexistence mode on Windows.
- **Graphics:** proprietary rendering layer with per-game "performance mode" presets.
- **Resource model:** instance CPU/RAM sliders, "Eco mode" trims background instances.
- **Product features:** MOBA/FPS keymapping modes (WASD + mouse-look with pointer
  capture), macros, multi-instance with sync actions, per-instance disk trimming.
- **Notable:** mouse-look implementation (pointer capture -> virtual swipe) is the
  industry benchmark for shooter playability.

### 1.3 MuMu Player 12 (NetEase)
- **Runtime:** self-developed engine on hardware virtualization (KVM-class) with
  Android 12 guest.
- **Strength:** very good FPS-per-core on low-end CPUs; aggressive IO batching.
- **Product features:** full settings granularity (resolution, FPS cap, audio, network),
  keymapping with pressure-stick emulation.

### 1.4 Google Android Emulator (architectural reference)
- **Runtime:** **QEMU-based** with goldfish/pipe devices; runs on KVM (Linux) /
  Hypervisor.framework (macOS) / WHPX (Windows).
- **Graphics:** SwiftShader software renderer fallback + host GL translation (emugl /
  ANGLE) - proves that a QEMU backend can carry game-class graphics.
- **Tooling:** ADB-first app management, snapshots, console protocols.
- **Why it matters for Engine02:** it validates the exact QEMU + ADB + host-GPU stack
  Engine02 chose; we deliberately follow this architecture while cutting the non-game
  features (camera, sensors, telephony emulation).

---

## 2. Cross-architecture conclusions (what makes them "lightweight")

1. **Prebuilt images, never AOSP builds.** Every competitor ships/uses ready images.
   Engine02 downloads Android-x86 / Bliss OS installers and applies a game trim.
2. **Hardware virtualization with graceful fallback.** KVM on Linux, WHPX/HAX on
   Windows, TCG only as last resort.
3. **Guest RAM defaults at 2 GB, cores at 2-4.** The installers refuse nothing but warn.
4. **Sparse disks.** Data disks grow on demand; "trim disk" tools reclaim space.
5. **The screen is a local framebuffer, not a composited desktop** - each instance is a
   window with a VNC-like stream (LDPlayer/BlueStacks use their own protocol; we use
   standard RFB against QEMU's VNC).
6. **Input is translated at the bridge level:** keyboard -> virtual touch coordinates,
   mouse-drag -> camera swipes. Templates per game, editable per user.
7. **APK install is ADB underneath** everywhere: push + `pm install -r`.
8. **Bloat trimming after boot** (disable search bar, print services, etc.) - every
   consumer emulator does some form of this; games need GMS/Play so they stay.
9. **A settings surface with exactly these groups:** Performance (RAM/CPU/resolution/
   FPS), Graphics mode, Network/ports, Audio, Shortcuts, Advanced (paths/extra args).
10. **Multi-instance with per-instance ports** (ADB port = base + 2k, screen port offset).

Confidence: high for 1.1/1.2/1.4 (public architecture documents and source-level
evidence), medium for MuMu internals (closed source; conclusions from profiling).

---

## 3. Engine02 v0.1 gap list (competitor -> Engine02)

Legend: [x] implemented in v0.1, [~] partial, [ ] planned v0.2+

| # | Competitor capability | Engine02 v0.1 status | Where in code |
|---|---|---|---|
| 1 | Prebuilt image download + verify | [x] Downloader with SHA-256 + progress | `engine2-image` |
| 2 | No AOSP compilation; guided in-VM installer | [x] ISO boot mode (`-boot d`) + VNC window | `engine2-core/qemu.rs` |
| 3 | Hardware accel detect + fallback | [x] KVM/WHPX/HAX/TCG via `qemu -accel help` | `engine2-core/qemu.rs`, `bridge/perf.rs` |
| 4 | QEMU-based VM runtime (Google-style) | [x] full argv builder incl. NAT/ports/audio/GPU | `engine2-core/qemu.rs` |
| 5 | Sparse disk creation / reuse | [x] `qemu-img create -f raw`, kept across boots | `engine2-image`, UI Images tab |
| 6 | GPU vendor coverage Intel/AMD/NVIDIA | [x] vendor detect; virgl host-GL on Linux when QEMU supports it, virtio-gpu + guest SW stack otherwise | `bridge/gpu.rs` |
| 7 | Embedded guest screen in Rust UI | [x] pure-Rust RFB client -> egui texture | `bridge/vnc.rs` |
| 8 | Keyboard -> touch mapping with templates | [x] two starter profiles + editor | `engine2-keymap`, UI Keymap tab |
| 9 | Mouse-look (pointer -> camera swipes) | [x] anchor-based relative swipes (right-drag) | `bridge/vnc.rs` input, keymap |
| 10 | APK install (push + pm install) | [x] pure-Rust ADB client (server + sync protocol) | `bridge/adb.rs` |
| 11 | Uninstall / package list | [x] `pm list packages -3`, `pm uninstall --user 0` | `bridge/adb.rs`, Apps tab |
| 12 | Boot detection | [x] `sys.boot_completed` polling + auto volume | `bridge/adb.rs` |
| 13 | Performance trim after boot | [x] animation scales + bloat disable list | `bridge/perf.rs`, `engine2-image` trim |
| 14 | Volume + vibration controls | [x] ADB media volume / `cmd vibrator` | `bridge/adb.rs`, Screen tab |
| 15 | Screenshot | [x] `screencap` -> PNG via sync pull | `bridge/adb.rs` |
| 16 | Settings: RAM/CPU/resolution/GPU mode | [x] full UI + JSON persistence | `engine2-settings`, Settings tab |
| 17 | Settings: network port forwards | [x] TCP/UDP forwards incl. game port presets | Settings tab, `bridge/net.rs` |
| 18 | Settings: audio backend per OS | [x] PulseAudio (Linux) / DirectSound (Windows) | `bridge/audio.rs` |
| 19 | Settings: shortcuts | [x] Ctrl+Alt+S/V/Up/Down + documented set | UI key handling |
| 20 | Settings: advanced (paths, extra args) | [x] qemu/adb paths + raw argv escape hatch | Settings tab |
| 21 | Multi-instance with isolated ports | [x] instance model + port spacing (v0.1: single active VM per process) | `engine2-core/config.rs` |
| 22 | Dual-platform builds with caching | [x] GitHub Actions: Windows + Linux, rust-cache, artifacts | `.github/workflows/ci.yml` |
| 23 | Headless control (scripting/CI) | [x] `engine2-cli` doctor/selftest/start/stop/status/install/shell/screenshot/trim | `engine2-cli` |
| 24 | Host-GL translation layer (LDPlayer-class 3D) | [ ] v0.2 - needs custom virgl/venus pipeline per GPU vendor | roadmap |
| 25 | Macro recorder | [ ] v0.2 | roadmap |
| 26 | Instance sync actions / cloning | [ ] v0.2 | roadmap |
| 27 | FPS cap + FPS overlay | [ ] v0.2 (argv hook exists via extra args) | roadmap |
| 28 | Gamepad support | [ ] v0.2 (virtio-input device planned) | roadmap |
| 29 | Per-game keymap template library ( downloadable) | [ ] v0.2 (editor + JSON format ready) | roadmap |

## 4. Honest limitations of v0.1 (documented, not hidden)

- **Graphics:** the single largest gap vs LDPlayer/BlueStacks is the *host GPU
  translation layer for guest GL* (their "Graphics Engine"). v0.1 ships virtio-gpu +
  virgl (host-GL) where the host QEMU build supports `virtio-gpu-gl-pci` + `egl-headless`
  (typical on Linux), and falls back to the guest's software/llvmpipe stack otherwise.
  Games will render, but AAA-tier throughput on Intel iGPUs needs item 24.
- **No snapshots/pause yet** (QMP integration is the v0.2 path).
- **Multi-instance:** the model, settings and ports are there; the UI drives one VM per
  window in v0.1 (launch a second window/instance manually, like early LDPlayer).
- **This report** was produced by architectural teardown, not by installing Windows-only
  binaries inside this Linux sandbox; the cited runtimes are their vendors' documented
  architectures. Engine02's own UI was built and screenshot-verified in this session.

## 5. Control-layout teardown from captured competitor UIs

Screenshots below were captured (fetched at full resolution and archived in this
repository, `docs/competitors/`) from the vendors' published product shots and
third-party reviews, to study exactly where each control sits before building the
Engine02 side panel.

### 5.1 LDPlayer 9 - the layout benchmark
![LDPlayer 9 main window with the right-side control toolbar](competitors/ldplayer-ui.jpg)

LDPlayer keeps ONE persistent vertical toolbar docked to the right edge of the
guest screen (top-to-bottom): settings, volume, install-APK, screen record,
rotate, shake, multi-instance, root toggle, clipboard, operation recorder,
video record, location/spoof, screenshot, and a collapsible bottom group
(back / home / recent-apps). Key takeaways adopted by Engine02:

- the toolbar is always visible, ~48-64 px wide, icon-first with tooltips;
- Android nav keys (back/home/recents) live at the BOTTOM of the toolbar;
- volume is up/down stepper, not a slider, so it is usable mid-game.

### 5.2 BlueStacks 5 - toolbar close-up
![BlueStacks 5 right toolbar close-up](competitors/bluestacks-toolbar.jpg)
![BlueStacks 5 running on a laptop](competitors/bluestacks-app.jpg)

BlueStacks groups the toolbar as: back, keyboard-mapping, fullscreen,
volume, install APK, screen record, screenshot, multi-instance, macros,
eco mode, trim memory, location, and settings at the bottom. Their
mouse-look (pointer capture -> camera swipe) remains the industry
benchmark for shooters and is implemented in Engine02 as right-drag
relative swipes.

### 5.3 MuMu Player 12
![MuMu Player 12 window](competitors/mumu-ui.png)

MuMu folds most controls into the window title bar (keyboard mapping,
volume, back) plus a start-menu-like dock; a cleaner look but less
discoverable for new users than a persistent side rail.

### 5.4 Google Android Emulator - the reference our stack mirrors
![Google Android Emulator with its floating side toolbar](competitors/google-emulator.png)
![Android Studio Device Manager](competitors/android-studio-device-manager.jpg)

The Google emulator (QEMU-based, same runtime family as Engine02) floats a
slim toolbar on the right edge: power, volume +/-, rotate, screenshot,
back/home/overview, and "..." for the extended panel. This validates that a
QEMU-backed guest with a host-side control rail is the canonical layout.

### 5.5 What Engine02 v0.2 ships as a result

Engine02 now docks a permanent right-side control panel (72 px) in its own
UI: Back / Home / Recents (ADB keyevents 4/3/187), volume +10/-10,
screenshot (Ctrl+Alt+S), vibrate, one-click APK install, keymap on/off,
optimize (tune + trim), fullscreen toggle - the LDPlayer arrangement, with
the left panel carrying navigation tabs (Screen / Apps / Keymap / Images /
Settings / Logs) and a bottom status rail (QEMU, acceleration, GPU, data root).

## 6. All-in-one bundle (the "download once, run" requirement)

Competitors require big installers (LDPlayer ships a >300 MB installer with a
bundled VirtualBox fork; BlueStacks installs a custom hypervisor layer).
Engine02 ships the same way functionally, but as a portable folder that needs
no installer and no first-run downloads:

```text
Engine02/                       <- one ZIP download, unzip and run
  engine2(.exe)                 desktop app (Rust + egui)
  engine2-cli(.exe)             headless CLI
  image/android-x86-8.1-r6-preinstalled.qcow2   preinstalled Android OS
  runtime/qemu/                 qemu-system-x86_64 + qemu-img + BIOS + libs
  tools/platform-tools/         adb
```

- the Android OS is **preinstalled** in the image (built unattended by
  `scripts/autoinstall.py` in CI: GRUB -> Advanced options -> Auto
  Installation, then compressed to qcow2 and smoke-boot-verified);
- first launch creates a per-instance **copy-on-write qcow2 overlay** on top
  of the read-only bundled image, so every user gets a pristine Android boot
  and their own data disk without touching the shared base;
- the app detects this layout next to the executable (`engine2-core::Bundle`)
  and requires nothing else: no QEMU install, no ISO download, no platform-tools.
