# Engine02 Architecture

```
                    ┌──────────────────────────────────────────────────────┐
                    │                    Engine02 (Rust)                    │
                    │                                                      │
 ┌────────────┐     │  ┌─────────────┐   ┌──────────────────────────────┐   │
 │ keyboard / │────▶│  │ keymap      │   │ UI (egui/eframe)             │   │
 │ mouse      │     │  │ engine      │──▶│  screen  apps  keymap        │   │
 └────────────┘     │  │ (touch gen) │   │  images  settings  logs      │   │
                    │  └──────┬──────┘   └───────┬──────────┬───────────┘   │
                    │         │                  │          │               │
                    │  ┌──────▼──────────────────▼──┐  ┌────▼────────────┐  │
                    │  │ BRIDGE (hardware layer)    │  │ core            │  │
                    │  │  adb   : ADB server proto  │  │  instance cfg   │  │
                    │  │  vnc   : RFB client        │  │  qemu argv      │  │
                    │  │  gpu   : vendor detect     │  │  accel detect   │  │
                    │  │  audio : backend select    │  │  pid lifecycle  │  │
                    │  │  net   : NAT + forwards    │  └────┬────────────┘  │
                    │  │  perf  : tunes + warnings  │       │               │
                    │  └──────┬───────────┬─────────┘       │               │
                    └─────────┼───────────┼─────────────────┼───────────────┘
                              │ TCP 5037  │ TCP 5901        │ spawn
                              ▼           ▼                 ▼
                    ┌──────────────┐  ┌─────────┐   ┌──────────────────────────┐
                    │ adb server   │  │ QEMU    │◀──│ qemu-system-x86_64       │
                    │ (platform-   │  │ VNC     │   │  -machine pc,accel=kvm/  │
                    │  tools)      │  │ server  │   │    whpx/tcg              │
                    └──────┬───────┘  └────┬────┘   │  -drive disk.img (virtio)│
                           │ hostfwd       │        │  -device virtio-gpu(-gl) │
                           ▼               ▼        │  -netdev user + hostfwd  │
                    ┌──────────────────────────┐    │  -audiodev pa/dsound     │
                    │  Android guest (x86_64)  │    │  -usb-tablet / -usb-kbd  │
                    │  adbd :5555 ◀────────────┼────│  -vnc 127.0.0.1:N        │
                    │  games (Free Fire/PUBG)  │    └──────────────────────────┘
                    └──────────────────────────┘
```

## Crate map

| Crate | Responsibility | Key types |
|---|---|---|
| `engine2-core` | instance config, QEMU launch plans, accel/device probes, VM lifecycle via pid files | `InstanceConfig`, `LaunchPlan`, `RunningVm` |
| `engine2-bridge` | guest<->host hardware layer | `AdbClient`, `VncSession`/`FrameBuf`, `GpuVendor`, `AccelInfo` |
| `engine2-keymap` | keyboard/mouse -> touch translation, JSON profiles | `Profile`, `Mapping`, `Action` |
| `engine2-image` | image download/verify, zip extract, disk creation, game trim | `Downloader`, `ImageSource`, `GAME_TRIM_PACKAGES` |
| `engine2-settings` | JSON settings with atomic writes | `AppSettings` |
| `engine2-ui` | eframe GUI binary (`engine2`) | `Engine2App` |
| `engine2-cli` | headless binary (`engine2-cli`) | doctor / selftest / start / stop / install / shell / screenshot / trim |

## The bridge (why it is designed this way)

- **ADB as a protocol, not a binary.** `engine2-bridge/src/adb.rs` implements the ADB
  *server* smart-socket protocol over TCP 5037 (transport switch, shell streams) and the
  sync protocol (SEND/DATA/DONE push, RECV pull). APK install therefore needs no adb
  binary at runtime - only once, to boot an ADB server (the platform-tools zip downloaded
  from the Images tab provides it, or any adb on PATH).
- **VNC as the screen channel.** QEMU runs headless (`-display none` or
  `egl-headless` when virgl is available) with `-vnc 127.0.0.1:N`. The Rust RFB client
  negotiates Raw encoding, BGRX 32bpp, and blits rects into a shared `FrameBuf`; the egui
  UI converts dirty frames into a texture. Input goes the other way: pointer + keysym
  events from egui are injected as RFB PointerEvent/KeyEvent. Right-drag is converted by
  the keymap engine into anchor-relative `input swipe` camera-look gestures.
- **GPU selection.** `gpu.rs` classifies the host adapter (Intel/AMD/NVIDIA). The launch
  plan picks `virtio-gpu-gl-pci` + `egl-headless` when the QEMU binary supports virgl
  (probed via `qemu -device help`), otherwise `virtio-gpu-pci` + guest software GL.
  This is honest, checkable behavior per host - and the v0.2 roadmap item replaces the
  fallback path with a dedicated translation layer.
- **Performance budget.** Defaults: 2048 MB RAM, min(4, host) cores, 720p, sparse raw
  disk. `perf.rs` refuses nothing but warns when the host cannot carry the guest
  comfortably, applies animation-scale zeroing and bloat-package trimming after boot.

## Data layout

```
<data_root>/
  settings.json            (config_dir on Windows/macOS; data_dir on Linux)
  cache/downloads/         ISOs, platform-tools zip
  tools/platform-tools/    adb binaries
  profiles/                user keymap JSONs
  instances/<name>/
    disk.img               sparse guest disk
    engine02.pid           pid of running QEMU (CLI/GUI interop)
    screenshots/           screencap PNGs
```

## Boot flow

1. `Start` -> ensure dirs -> `qemu-img create` sparse disk if missing.
2. Build argv (`build_launch`): accel picked from `qemu -accel help`, GPU from vendor +
   device probe, audio backend per OS, ADB hostfwd `tcp:127.0.0.1:<port>-:5555`.
3. Spawn QEMU, write pid file, pipe stderr into the log buffer.
4. Connect the VNC reader thread (screen appears immediately - GRUB/installer on first
   boot, Android afterwards).
5. ADB: ensure server -> `host:connect` -> poll `sys.boot_completed` (<= 300 s) ->
   set configured volume.
6. User presses `Optimize` (or CLI `trim`) -> performance tunes + bloat trim.
