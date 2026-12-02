# KAVACH C2 backend (Rust)

Low-latency camera streaming (H.264 → WebRTC over **UDP**, any number of viewers per camera),
vehicle telemetry, operator control, UGV computer health and logs, all behind one REST + WebSocket
API documented in **Swagger**. One binary; runs on the UGV computer or a ground-station laptop.

```
 V4L2 camera ──ffmpeg (x264 zerolatency)──RTP/UDP 127.0.0.1:5004..──┐
                                                                    ▼
                                     kavach backend ── WebRTC: ICE + DTLS-SRTP, UDP 50000-50200 ──▶ tablets / browsers (multi-viewer)
 vehicle ──UDP JSON :14560 / POST /api/telemetry──▶ telemetry ── WebSocket /ws (10 Hz) ──────────▶ consoles
 vehicle ◀──UDP JSON (commands, 5× E-STOP, 5 Hz heartbeat)── control ◀── WebSocket /ws or REST ─── consoles / scripts
                                 UGV computer CPU / RAM / temps ── /api/system, {"type":"system"} 1 Hz
                                 logs/kavach-backend.YYYY-MM-DD.log ── /api/logs, {"type":"log"}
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
cargo run --release              # reads ./config.toml, starts the camera encoders itself
```
It prints its addresses, e.g. `API docs (Swagger): http://192.168.0.130:8088/swagger-ui/`.

Requires `ffmpeg` (with libx264) on the PATH. Encoders are supervised (restarted if they exit) and
are killed by the kernel if the backend dies (`PR_SET_PDEATHSIG`), so no orphan can keep a camera busy.

### Firewall (only if UFW is enabled)
```bash
sudo ufw allow 8088/tcp           # console, API, WebSocket
sudo ufw allow 7600/tcp           # APK download page (laptop and UGV)
sudo ufw allow 50000:50200/udp    # WebRTC video
sudo ufw allow 14560/udp          # vehicle -> backend telemetry
```

## API

**Swagger UI: `http://<host>:8088/swagger-ui/`** (OpenAPI JSON: `/api-docs/openapi.json`, shortcut
`/docs`). Every endpoint, schema and the WebSocket message formats are listed there and can be tried
from the browser.

| | |
|---|---|
| `GET /api/health` | backend health, camera states, consoles and viewer sessions |
| `GET /api/cameras`, `/api/cameras/{id}` | camera state, encoder bitrate, viewers |
| `POST /api/cam/{id}/offer?client=<name>` | WebRTC offer → answer + `session_id` (a new independent viewer session every call) |
| `GET /api/sessions`, `GET/DELETE /api/sessions/{id}` | who is watching which camera; close a session |
| `POST /api/cameras/{id}/ptz/{action}` | `pan_left` `pan_right` `tilt_up` `tilt_down` `zoom_in` `zoom_out` `home` `stop` (`?step=` degrees) |
| `POST /api/cameras/{id}/zoom/{in\|out\|reset}` | zoom the camera 1–8× |
| `GET /api/telemetry`, `GET /api/telemetry/{group}` | all telemetry, or `navigation` `signal` `power` `thermal` `mast` `status` |
| `POST /api/telemetry` | vehicle → backend over HTTP (same JSON as the UDP datagram) |
| `GET /api/control` | E-STOP, speed limit, mode, pan/tilt/zoom per camera |
| `POST /api/command` | any WebSocket command as JSON (`{"cmd":"estop","estop":true}` …) |
| `POST /api/control/estop` `speed` `ptz` `zoom` `mode` | the same, one endpoint per command |
| `GET /api/system` | UGV computer: CPU (per core), load, memory, every temperature sensor, disks, network rates, GPU, backend process |
| `GET /api/logs?after=&limit=&level=&q=` | backend log lines from memory |
| `GET /api/logs/files`, `/api/logs/files/{name}?tail=N` | log files on disk (7 days kept) incl. `service-events.log`; whole file or last N lines |
| `GET /api/operators` | connected consoles |
| `GET /ws?client=<name>` | WebSocket, below |

### WebSocket `/ws`

Backend → console (JSON text frames):

| Message | When |
|---|---|
| `{"type":"telemetry","source":"vehicle\|stale\|none","age_ms":…,"data":{…}}` | 10 Hz |
| `{"type":"control","data":{"estop":false,"speed_limit":50,"mode":"recon","ptz":{"0":{"pan":0,"tilt":0,"zoom":1}},…}}` | on change + 1 Hz |
| `{"type":"cams","cams":[{"id":0,"state":"live","viewers":2,…}]}` | 1 Hz |
| `{"type":"system","data":{…}}` | 1 Hz |
| `{"type":"ack","cmd":"…","ok":true,"detail":"…","control":{…}}` | reply to every command |
| `{"type":"log","entry":{"seq":…,"level":"INFO","target":"…","message":"…"}}` | after `{"cmd":"logs","enabled":true}` |

A new connection immediately gets the current control, camera, system and telemetry state.

Console → backend (same JSON as `POST /api/command`):
```json
{"cmd":"estop","estop":true}                         // latch;  false = release
{"cmd":"speed","limit":60}      {"cmd":"speed","delta":-10}
{"cmd":"ptz","cam":1,"action":"pan_left"}             // pan_right tilt_up tilt_down zoom_in zoom_out home stop, optional "step":5
{"cmd":"ptz","cam":1,"pan":30,"tilt":-10,"zoom":2}     // absolute
{"cmd":"zoom","cam":0,"action":"in"}  {"cmd":"zoom","cam":0,"zoom":2.5}
{"cmd":"mode","mode":"patrol"}                        // refused while E-STOP is latched
{"cmd":"logs","enabled":true}  {"cmd":"ping"}
```
The control state is shared by every console: an E-STOP or a speed change from one tablet shows up
on all of them.

### Multi-user video

Every `POST /api/cam/{id}/offer` opens its own WebRTC session (one UDP port from the 50000–50200
window). Any number of people can watch any camera at the same time; each viewer gets the cached
keyframe group immediately and never slows the others down (a slow viewer drops to the next
keyframe). `GET /api/sessions` lists them with the viewer name given in `?client=`, and
`DELETE /api/sessions/{id}` disconnects one. A browser-side client is in `../assets/c2_link.js`
(`connectCam`).

## Vehicle side

Telemetry in: one JSON object per UDP datagram to port 14560 (or `POST /api/telemetry`), any subset
of the fields. Commands out: UDP JSON to `vehicle_cmd_addr`, E-STOP sent 5× with the same `seq`,
plus a 5 Hz heartbeat `{"type":"heartbeat","operators":1,"estop":false,"speed_limit":50}`.
**Field list, commands, the required failsafe and a ready-made Python client:**
[../docs/VEHICLE_INTEGRATION.md](../docs/VEHICLE_INTEGRATION.md) and
[../tools/kavach_vehicle_link.py](../tools/kavach_vehicle_link.py).

Nothing is simulated: fields the vehicle has never sent are `null`, `source` is `none` until the
first packet and `stale` once the vehicle is silent for `stale_ms` (the values are then frozen).

## Cameras (`config.toml`)

Cameras are selected by **USB serial + interface** (`usb_serial`, `usb_interface`), or by model
(`usb_id = "8086:0b5c"`, also the fallback for a camera that hides its serial), resolved through
sysfs before every encoder start, so they survive re-plugging and `/dev/videoN` renumbering.
`v4l_index` picks the V4L2 node inside the interface (Intel RealSense D405 colour = 4, depth = 0,
infrared = 2). `filter` adds an ffmpeg filter before encoding, e.g. `filter = "crop=iw/2:ih:0:0"`
keeps the left eye of a ZED side-by-side frame. No camera: `test_pattern = true`.

| state | meaning | console shows |
|---|---|---|
| `live` | frames flowing | video |
| `starting` | camera found, encoder starting | CAMERA STARTING |
| `disconnected` | camera not on USB / unplugged / not assigned | **CAMERA DISCONNECTED** |
| `error` | camera present but the encoder fails (ffmpeg's message is shown) | CAMERA ERROR |

Other encoders: `encoder = "nvenc" | "vaapi" | "qsv"`, or a fully custom `cmd` (e.g. a GStreamer
pipeline on a Jetson) that sends H.264 RTP (PT 96) to `127.0.0.1:{rtp_port}`.

### Vehicle computer (ugv@192.168.0.130)
[config.ugv.toml](config.ugv.toml) is the vehicle's config (RealSense D455 + 2× D405), installed
there as `~/Adith/backend/config.toml`. It also serves the web console from `~/Adith/backend/web`,
so `http://192.168.0.130:8088` works in any browser, and the APK download page on
`http://192.168.0.130:7600` (APK copied to `~/Adith/backend/dist/` by `tools/deploy_ugv.sh`). The backend runs as the systemd service
`kavach-backend` (unit: [service/kavach-backend.service](service/kavach-backend.service); starts
on boot, restarts 2 s after a crash or kill):
```bash
sudo systemctl status kavach-backend          # state
sudo systemctl stop | start | restart kavach-backend
sudo systemctl kill -s KILL kavach-backend    # kill a hung backend (systemd starts it again)
journalctl -u kavach-backend -f               # live log (also ~/Adith/backend/logs/ and the LOGS page)
tail ~/Adith/backend/logs/service-events.log  # every start / stop: how it ended and who did it
```
Every start and stop is recorded in `logs/service-events.log` by
[service/kavach-service-event.sh](service/kavach-service-event.sh) (systemd `ExecStartPre` /
`ExecStopPost`). Logs are kept 7 days (`[logs] keep_days`), plus a nightly cron job
(`crontab -l`, line `kavach-logs`) that deletes log files older than 7 days.
Update from the laptop: `rsync -az --exclude target/ --exclude config.toml --exclude logs/ backend/ ugv@192.168.0.130:Adith/backend/`
and `rsync -az target/dx/ugv_c2/release/web/public/ ugv@192.168.0.130:Adith/backend/web/`,
then on the vehicle `cd ~/Adith/backend && cargo build --release && sudo systemctl restart kavach-backend`.

## Why it is low latency / robust on a long radio link

* **UDP end to end.** WebRTC media (ICE/DTLS/SRTP) only; no TCP on the video path. No STUN/TURN,
  so it works on an isolated network. Fixed UDP window (50000–50200) to open on radios/firewalls.
* **Encoder:** x264 `zerolatency`, no B-frames, no look-ahead, sliced threads, VBV ≈ 130 ms,
  SPS/PPS on every keyframe, 1 s GOP, 1200-byte packets (fits any radio MTU).
* **Fixed bitrate** sized to the link instead of probing, which is predictable on a shared radio channel.
* **No queues:** a viewer that falls behind drops packets and resumes at the next keyframe.
* **Instant start:** the last GOP is cached; a new viewer gets a keyframe immediately.
* **NACK retransmission** for isolated losses; ICE liveness 2 s / fail 6 s, keep-alive 400 ms.
* **Only visible cameras stream:** a phone showing one camera pulls one stream.

**500 m:** range is decided by the radio, not by software. Budget the sum of `bitrate_kbps` of all
cameras × the number of viewers, and choose a link that sustains ≥ 2× that at 500 m.

## Layout
```
src/main.rs        HTTP / WebSocket server, REST API + OpenAPI (Swagger), wiring
src/config.rs      config.toml model (all fields have defaults)
src/telemetry.rs   telemetry state, UDP / HTTP ingest, control state + commands, heartbeat
src/peer.rs        WebRTC viewer sessions (H.264 only, mDNS-candidate fix, session registry)
src/video.rs       RTP ingest, GOP cache, per-camera stats
src/pipeline.rs    ffmpeg command builder + supervisor
src/system.rs      UGV computer health (sysinfo + thermal zones + GPU)
src/logs.rs        log file (daily, 7 kept), in-memory ring, live log feed
service/           systemd unit + start/stop event logger (service-events.log)
src/portal.rs      APK download page on :7600
src/bin/telemetry_sender.rs   minimal Rust example of a vehicle-side sender
```
Tests: `cargo test --release`.
