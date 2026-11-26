# UGV-803 C2 backend (Rust)

Low-latency camera streaming (H.264 → WebRTC over **UDP**) + telemetry / command link for the
C2 console. One binary; runs on the vehicle computer or the ground-station laptop.

```
 V4L2 camera ──ffmpeg (x264 zerolatency)──RTP/UDP 127.0.0.1:5004..──┐
                                                                    ▼
                                    ugv_backend ── WebRTC: ICE + DTLS-SRTP, all UDP 50000-50200 ──▶ tablet / phone / browser
 vehicle ──UDP JSON :14560──▶ telemetry merge ── WebSocket /ws (10 Hz) ─────────────────────────▶ console
 vehicle ◀──UDP JSON (commands, 5× E-STOP, 5 Hz heartbeat)── commands ◀── WebSocket /ws ────────── console
 tablets ◀── http://<laptop-ip>:7600  APK download page
```

## Run

From the repository root:
```bash
./run.sh                         # builds the console and the backend if needed, then runs the backend
./run.sh --stop                  # stops a backend that runs in the background
```
or directly:
```bash
cd backend
cargo run --release              # reads ./config.toml, starts the 3 camera encoders itself
```
It prints the URLs to use, e.g. `C2 console: http://192.168.1.20:8088` and
`APK download portal: http://192.168.1.20:7600`.

Requires `ffmpeg` (with libx264) on the PATH. Encoders are supervised (restarted if they exit)
and are killed by the kernel if the backend dies (`PR_SET_PDEATHSIG`) - no orphan can keep a camera busy.

### Firewall (only if UFW is enabled)
```bash
sudo ufw allow 7600/tcp           # APK download page
sudo ufw allow 8088/tcp           # console + signalling + telemetry WebSocket
sudo ufw allow 50000:50200/udp    # WebRTC video
sudo ufw allow 14560/udp          # vehicle -> backend telemetry
```

## Cameras (`config.toml`)

| Channel | Camera | Mode | Bitrate |
|---|---|---|---|
| CAM 1 FRONT EO | Orbbec Femto Bolt `CL8F25300W8`, colour sensor | **1920×1080 @ 30** MJPEG | 4.5 Mb/s |
| CAM 2 MAST PTZ | Orbbec Femto Bolt `CL8F25300N3`, colour sensor | **1920×1080 @ 30** MJPEG | 4.5 Mb/s |
| CAM 3 REAR | not assigned yet (add `usb_serial`) | – | – |

Cameras are selected by **USB serial + interface** (`usb_serial`, `usb_interface`), resolved through
sysfs before every encoder start - robust against re-plugging, port changes and `/dev/videoN`
renumbering. Do **not** use `/dev/v4l/by-id` for the Femto Bolt: its colour and depth sensors share
one serial and the by-id link can land on the depth sensor (`Y16`) after a re-plug.

**Camera health** (per channel, pushed to every console once a second and in `/api/health`):

| state | meaning | console shows |
|---|---|---|
| `live` | frames flowing | video |
| `starting` | camera found, encoder starting | CAMERA STARTING |
| `disconnected` | camera not on USB / unplugged / no camera assigned | **CAMERA DISCONNECTED** (+ footer, red phone tab) |
| `error` | camera present but the encoder fails (ffmpeg's last message is shown) | CAMERA ERROR |

Unplug → the encoder is killed and the channel shows DISCONNECTED within ~1 s. Plug back in → the
encoder restarts and video resumes on its own (~2-3 s), no operator action.

Other encoders: `encoder = "nvenc" | "vaapi" | "qsv"`, or a fully custom `cmd` (e.g. a GStreamer
pipeline on a Jetson) that sends H.264 RTP (PT 96) to `127.0.0.1:{rtp_port}` (`{device}` is
replaced with the resolved V4L2 node). No camera: `test_pattern = true`.

## Why it is low latency / robust on a long radio link

* **UDP end to end.** WebRTC media (ICE/DTLS/SRTP) only; no TCP anywhere on the video path. No STUN/TURN
  - works on an isolated network. Fixed UDP window (50000-50200) to open on radios/firewalls.
* **Encoder:** x264 `zerolatency`, no B-frames, no look-ahead, sliced threads, VBV ≈ 130 ms,
  SPS/PPS on every keyframe, 1 s GOP, 1200-byte packets (fits any radio MTU).
* **Fixed bitrate** sized to the link instead of probing - predictable on a shared radio channel.
* **No queues:** a viewer that falls behind drops packets and resumes at the next keyframe (never builds delay).
* **Instant start:** the last GOP is cached; a new viewer gets a keyframe immediately.
* **NACK retransmission** for isolated losses; ICE liveness 2 s / fail 6 s, keep-alive 400 ms.
* **Only visible cameras stream** - a phone showing one camera pulls one stream.
* Measured on this laptop (browser on the same LAN): 1920×1080 @ 30 fps, ~4.3 Mb/s per camera,
  0 packets lost, 0 frames dropped, receiver jitter buffer ≈ 3-13 ms.
* Encoder restarts (camera re-plugged) are invisible to viewers: timestamps are re-based per viewer.

**500 m:** range is decided by the radio, not by software. Budget ~13.5 Mb/s for three 1080p
cameras (3 × 4.5) and choose a link that sustains ≥ 2× that at 500 m (outdoor 5 GHz point-to-point
or a MANET/mesh radio with line of sight). Lower `bitrate_kbps` / `size` if the link is weaker; raise
`gop` cost-free if loss is rare, lower it (e.g. 15) if loss is frequent (faster recovery).

## Interfaces

### HTTP / WebSocket (port 8088)
| | |
|---|---|
| `GET /api/health` | cameras (live, kbps, viewers), telemetry source, operators |
| `POST /api/cam/{id}/offer` | WebRTC SDP offer → answer (non-trickle) |
| `GET /ws` | telemetry frames out, commands in |
| `/` | the web console (if `static_dir` is set) |

Telemetry frame (10 Hz): `{"type":"telemetry","source":"vehicle|sim|stale","seq":N,"ts_ms":…,"data":{…}}`

Camera health (1 Hz): `{"type":"cams","cams":[{"id":0,"name":"CAM 1","state":"live|starting|disconnected|error","detail":"…","device":"/dev/video8","kbps":4300,…}]}`

Commands (console → backend):
```json
{"cmd":"estop","latched":true}
{"cmd":"ptz","az":14,"el":-6,"zoom":4.0}
{"cmd":"mode","mode":"recon"}            // or "patrol"
{"cmd":"snapshot"} {"cmd":"waypoint"} {"cmd":"mark_target"}
```
Each command is acknowledged: `{"type":"ack","cmd":…,"detail":…}`.

### Vehicle → backend telemetry (UDP 14560)
One datagram = one JSON object, **any subset** of fields (merged into the current state):
`lat lon fix sats rf_dbm data_mbps pitch roll yaw core_temp drive_temp uptime_s total_s
batt_main batt_gcs speed_kmh mast_az mast_el zoom lrf_m estop mode`

```bash
cargo run --release --bin telemetry_sender                       # demo vehicle, 10 Hz
cargo run --release --bin telemetry_sender -- --set rf_dbm=-91 --set batt_main=18
echo '{"rf_dbm":-80,"lat":12.97}' | nc -u -w0 <laptop-ip> 14560  # from anything
```
While the vehicle is silent (> `stale_ms`) the backend simulates (frames say `"source":"sim"`).

### Backend → vehicle (UDP, `vehicle_cmd_addr`)
```json
{"v":1,"type":"command","seq":22,"cmd":"estop","latched":true}   // sent 5× (same seq) - dedupe on seq
{"v":1,"type":"heartbeat","seq":160,"operators":1}               // 5 Hz, always
```
**Vehicle-side failsafe (required):** stop if heartbeats stop for > 1 s or `operators` is 0 for > N s.
The console E-STOP is an operator command, not a substitute for a hardware/firmware E-STOP.

## Layout
```
src/main.rs        HTTP/WS server, wiring, graceful shutdown
src/config.rs      config.toml model (all fields have defaults)
src/pipeline.rs    ffmpeg command builder + supervisor
src/video.rs       RTP ingest, GOP cache, per-camera stats
src/peer.rs        WebRTC viewers (H.264 only, mDNS-candidate fix, payload-type mapping)
src/telemetry.rs   telemetry state, UDP ingest, simulator, commands, heartbeat
src/portal.rs      APK download page on :7600
src/bin/telemetry_sender.rs   example vehicle-side sender
```
Tests: `cargo test --release`.
