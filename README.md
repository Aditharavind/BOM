# UGV-803 "VAJRA" C2 Console

Operator console for the UGV-803 unmanned ground vehicle: **three live camera feeds, telemetry and
commands** on a 12.1" tablet, a phone or any browser. A ground-station backend streams the cameras
at **1080p, 30 fps over WebRTC (UDP)** with low latency.

All of it is Rust:

* **Console** ([src/](src/)): [Dioxus](https://dioxuslabs.com) 0.7, one codebase for the browser,
  the Android app and desktop.
* **Backend** ([backend/](backend/)): camera encoding (ffmpeg, H.264), WebRTC
  ([webrtc-rs](https://github.com/webrtc-rs/webrtc)), the telemetry and command link, and it serves
  the console and the Android APK.

![Console on a 12.1-inch tablet (dark theme, local simulation)](docs/console-tablet.png)

## Quick start

On the laptop the cameras are plugged into:

```bash
./run.sh
```

`run.sh` builds whatever changed (the web console and the backend), then runs the backend in the
terminal. **Ctrl+C** stops it, and the camera encoders stop with it. On start it prints its addresses:

| Address | What |
|---|---|
| `http://<laptop-ip>:8088` | the console, in any browser on the network |
| `http://<laptop-ip>:7600` | APK download page for tablets and phones |

| Command | Does |
|---|---|
| `./run.sh` | build what changed, run the backend in this terminal |
| `./run.sh --stop` | stop a backend that is already running (for example one started with `nohup`) |
| `./run.sh other.toml` | run with another config file (default: [backend/config.toml](backend/config.toml)) |
| `RUST_LOG=debug ./run.sh` | more log output |

### On a tablet or phone

1. Open `http://<laptop-ip>:7600`, tap **DOWNLOAD APK** and install it (allow the browser to install
   unknown apps when Android asks).
2. Open **VAJRA C2** and tap the **DATA** chip in the header (on phones: ⚙ Settings).
3. Enter the laptop IP, for example `192.168.1.20` (`http://` and `:8088` are added for you), then
   **SAVE & CONNECT**. The status line turns **CONNECTED**, or says why it can't connect.

The tablet and the laptop must be on the same network. Without a backend, the console runs a local
simulation (header shows `DATA: LOCAL SIM`).

## Requirements

A Linux laptop or vehicle computer (cameras are V4L2 devices) with:

| Install | Needed for |
|---|---|
| Rust, stable ([rustup.rs](https://rustup.rs)) | everything |
| `rustup target add wasm32-unknown-unknown` and dioxus-cli 0.7: `cargo install dioxus-cli --version '^0.7' --locked` | the web console |
| ffmpeg with libx264: `sudo apt install ffmpeg` | camera encoding |
| Android SDK + NDK, JDK 17+, `rustup target add aarch64-linux-android` | building the APK only |

### Firewall

If UFW is enabled on the laptop, open these ports once:

```bash
sudo ufw allow 8088/tcp           # console, WebRTC signalling, telemetry WebSocket
sudo ufw allow 7600/tcp           # APK download page
sudo ufw allow 50000:50200/udp    # WebRTC video
sudo ufw allow 14560/udp          # vehicle -> backend telemetry
```

## Cameras

Cameras are set in [backend/config.toml](backend/config.toml) and picked by **USB serial number**, so
re-plugging or moving a camera to another port doesn't mix the channels up.

| Channel | Camera | Stream |
|---|---|---|
| CAM 1 FRONT EO | Orbbec Femto Bolt `CL8F25300W8`, colour sensor | 1920×1080, 30 fps, 4.5 Mb/s |
| CAM 2 MAST PTZ | Orbbec Femto Bolt `CL8F25300N3`, colour sensor | 1920×1080, 30 fps, 4.5 Mb/s |
| CAM 3 REAR | not assigned yet: add its `usb_serial` | |

A camera that is unplugged or not assigned shows **CAMERA DISCONNECTED** on its tile, in the footer
and on the phone tab bar within about a second. Its video comes back by itself when the camera is
plugged in again.

**Range.** Three 1080p cameras need about 13.5 Mb/s; pick a radio link that sustains at least twice
that at the required distance (500 m+), or lower the bitrate per camera in the config. Encoder
settings, the latency budget, and the telemetry and command formats for the vehicle side are in
[backend/README.md](backend/README.md).

## The console

| Screen | Layout |
|---|---|
| 12.1" tablet, landscape (≥ 1100 px) | main camera + 2 side cameras, telemetry column; MAIN+2 / 3-UP / SINGLE |
| Tablet, portrait (701–1099 px) | main camera, 2 cameras below, telemetry underneath |
| Phone, portrait (≤ 700 px) | one camera + key readouts; tab bar CAM 1 / CAM 2 / CAM 3 / TELEMETRY |
| Phone, landscape | camera next to the telemetry column |

<p align="center"><img src="docs/console-phone.png" alt="Phone layout, white theme, local simulation" width="260"></p>

* **Themes** (header swatches, or ⚙ Settings on phones; remembered per device): Dark (olive drab),
  Light (desert), Blue (night navy), White (high contrast for sunlight).
* **Camera tiles** show the measured stream: resolution, fps, bitrate, round-trip time and
  jitter-buffer delay. Only cameras on screen are streamed. DAY / MONO / NVG display modes and a
  HUD with heading, position, range and mast angles.
* **Telemetry:** attitude and heading instruments, navigation, RF link, power and thermal, mission.
* **Commands:** RECON / OBS or AUTO-PATROL mode, mast pan / tilt / zoom, snapshot, waypoint,
  mark target, and **E-STOP**.

> **Safety:** the console E-STOP is an operator command, not a replacement for a hardware E-STOP.
> The vehicle must stop by itself when the backend's 5 Hz heartbeat stops arriving. See
> [backend/README.md](backend/README.md).

## Android APK

```bash
android/build_apk.sh                       # -> dist/ugv-c2.apk (arm64 phones and tablets)
android/build_apk.sh x86_64-linux-android  # -> dist/ugv-c2-x86_64.apk (Android emulator)
```

A running backend offers the new APK on `:7600` straight away, with its version and build time.
Installing it over the old app keeps the app's settings. Settings shows the app version at the bottom.

The APK is signed with this computer's Android *debug* key: fine for testing, but an APK built on
another computer can't update it (uninstall the old app first), and fielded devices need a release
keystore. The Android-specific files are in [android/](android/):

* `AndroidManifest.xml`: the app handles every configuration change itself (rotation, dark mode,
  SIM/carrier change, font size), so Android never restarts it mid-mission; plain HTTP to the LAN
  backend is allowed.
* `MainActivity.kt`: lets the app reach the `http`/`ws` backend and keeps the screen on.

## Development

```bash
dx serve                                   # console with hot reload on http://127.0.0.1:8080
cargo test                                 # console tests
cd backend && cargo test --release         # backend tests
cd backend && cargo run --release --bin telemetry_sender   # fake vehicle sending telemetry
```

`dx serve` connects to a backend on `:8088` when one is running; otherwise it runs the local
simulation. To point a browser at another backend, add `?backend=<ip>` to the console URL.
Desktop build: `dx serve --platform desktop --no-default-features --features desktop` (needs
`libgtk-3-dev libwebkit2gtk-4.1-dev`).

## Repository layout

```
run.sh                      build + run the backend
src/                        console (Dioxus)
  main.rs                   app root, link-event loop, local simulation
  state.rs                  app state, themes, events from the link layer
  telemetry.rs              telemetry model (same wire format as the backend) + formatting
  components/               header, camera tiles, telemetry panel, instruments, footer, settings
assets/
  c2_link.js                browser side: backend discovery, WebSocket, WebRTC, stream stats
  main.css                  design tokens for the 4 themes + responsive layouts
  fonts/                    Barlow Condensed, IBM Plex Mono (SIL Open Font License 1.1)
android/                    manifest, MainActivity, build_apk.sh
backend/                    streaming + telemetry server, see backend/README.md
docs/                       screenshots
dist/                       built APK (not in git)
```
