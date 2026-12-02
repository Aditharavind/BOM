# KAVACH: UGV-803 C2 Console

Operator console for the UGV-803 unmanned ground vehicle, on a 12.1" tablet, a phone or any browser.
It brings together:

* **Live cameras:** WebRTC over UDP, low latency, any number of viewers.
* **Telemetry:** satellite position, signal, power and thermal data.
* **Operator control:** E-STOP, speed limit, pan/tilt/zoom and mode.
* **UGV computer health and backend logs.**
* **The KAVACH operator HUD:** drives the robot with a DualSense controller through the radio
  control board. It is integrated from [EOD_v1](https://github.com/TheIshanJain/EOD_v1).

All of it is Rust, except the Android hardware layer:

* **Console** ([src/](src/)): [Dioxus](https://dioxuslabs.com) 0.7, one codebase for the browser,
  the Android app and desktop.
* **Backend** ([backend/](backend/)): camera encoding (ffmpeg, H.264), WebRTC
  ([webrtc-rs](https://github.com/webrtc-rs/webrtc)), telemetry, control and the REST + WebSocket
  API with **Swagger** at `/swagger-ui/`.
* **Android app** ([android/MainActivity.kt](android/MainActivity.kt)): runs the operator HUD
  engine. It drives the USB serial link to the transmitter / receiver board and the Bluetooth
  controller.

![Console on a 12.1-inch tablet (test-pattern cameras, test telemetry)](docs/screenshots/console.png)

Every page is shown in [Screenshots](#screenshots); every API endpoint is listed in [API endpoints](#api-endpoints).

## Where things run

| Machine | What | Address |
|---|---|---|
| UGV computer `ugv@192.168.0.130` | backend + cameras (systemd `kavach-backend`), serves the web console and the APK download page | `http://192.168.0.130:8088` · API docs `http://192.168.0.130:8088/swagger-ui/` · APK `http://192.168.0.130:7600` |
| Laptop | only to **build and deploy** (console, APK, `tools/deploy_ugv.sh`); nothing needs to run on it. `./run.sh` still runs a local backend for bench tests | — |
| Tablet / phone | the **KAVACH C2** app (or a browser) | backend address `192.168.0.130` |

Deploy or update the UGV from the laptop with `tools/deploy_ugv.sh`. It copies and builds the
backend, copies the web console, installs and restarts the service and installs the log clean-up
cron job. ssh asks for the password.

## Backend service on the UGV

The backend runs as the systemd service **`kavach-backend`**. It starts on boot and restarts itself
2 s after a crash or kill. Log in with `ssh ugv@192.168.0.130`, then:

| Task | Command |
|---|---|
| Is it running? | `sudo systemctl status kavach-backend` |
| **Stop** (stays stopped until started) | `sudo systemctl stop kavach-backend` |
| **Start** | `sudo systemctl start kavach-backend` |
| **Restart** (e.g. after a config change) | `sudo systemctl restart kavach-backend` |
| Don't start on boot / start on boot again | `sudo systemctl disable kavach-backend` / `sudo systemctl enable kavach-backend` |
| **Kill** a hung backend (SIGKILL; systemd starts it again) | `sudo systemctl kill -s KILL kavach-backend` |
| Kill it and keep it down | `sudo systemctl kill -s KILL kavach-backend && sudo systemctl stop kavach-backend` |
| Live backend log | `journalctl -u kavach-backend -f` |
| Log files | `ls ~/Adith/backend/logs/` and `tail -f ~/Adith/backend/logs/kavach-backend.$(date +%F).log` |
| **Who stopped / killed it, and how** | `tail -n 30 ~/Adith/backend/logs/service-events.log` |
| Log clean-up job | `crontab -l` (shows the `kavach-logs` line) |

**Service events.** Every start and stop is written to `logs/service-events.log`: how it ended
(clean stop, killed with SIGKILL, crashed, out of memory, error exit) and who did it (the
`sudo` command and user, a plain `kill`, a system shutdown, or an automatic restart):

```
2026-12-02 10:57:12 IST  STOP   stopped cleanly (exit 0) - by: user "ugv" ran: /usr/bin/systemctl stop kavach-backend - stays stopped until: sudo systemctl start kavach-backend
2026-12-02 10:59:38 IST  STOP   KILLED with SIGKILL (kill -9, or it did not stop within the timeout) - by: user "ugv" ran: /usr/bin/kill -9 8984 - systemd will restart it automatically
2026-12-02 10:59:40 IST  START  started - automatic restart #2 by systemd
```

The backend itself also logs the signal it received (`STOP: SIGTERM received …`) and any crash.

**Logs on the phone / tablet.** Open **LOGS** in the app:
* **LIVE** shows the backend log as it happens, with level and text filters.
* **FILES & SERVICE EVENTS** shows the last lines of any log file, including SERVICE EVENTS.

The same files are available through the API: `GET /api/logs/files`,
`GET /api/logs/files/service-events.log?tail=100`.

**Log retention: one week.** The backend keeps 7 daily log files (`keep_days = 7` in
`config.toml`). A cron job also runs every night at 03:30 and deletes any log file older than 7 days:
`30 3 * * * find ~/Adith/backend/logs -type f -name "*.log" -mtime +7 -delete`.

## On a tablet or phone

1. Open `http://192.168.0.130:7600` (served by the UGV), tap **DOWNLOAD APK** and install **KAVACH C2**. It installs as a
   new app; uninstall the old VAJRA C2 app.
2. Open it and tap **BACKEND** in the header (or **SETTINGS** in the side rail). Enter
   `192.168.0.130`, then **SAVE & CONNECT**.
3. For the operator HUD, plug the transmitter (or receiver) board into the tablet with a USB-C OTG
   cable, allow USB access, and pair the DualSense in Android Bluetooth settings.

If no backend can be reached, the console says **BACKEND NOT CONNECTED** everywhere. Nothing is
ever simulated: a value the vehicle has not reported is shown as `—`.

## The console

| Screen | Layout |
|---|---|
| 12.1" tablet, landscape (≥ 1100 px) | side rail · cameras (main + 2) · telemetry column |
| Tablet, portrait (701–1099 px) | side rail · main camera, 2 cameras below, telemetry underneath |
| Phone, portrait (≤ 700 px) | page strip · one camera + key readouts; tabs CAM 1 / CAM 2 / CAM 3 / TELEMETRY |


* **Side rail:** CONSOLE · OPERATOR HUD · UGV SYSTEM · LOGS · SETTINGS.
* **Cameras:**
  * MAIN+2 / 3-UP / SINGLE layouts. In MAIN+2, **drag a camera's title bar onto the large tile** to
    make it the main camera (touch works too), or double-tap a tile.
  * Each tile shows the measured stream: resolution, fps, bitrate, round-trip time and jitter buffer.
  * Only cameras on screen are streamed.
* **Pan / tilt / zoom of the selected camera:** sent over the WebSocket as
  `{"cmd":"ptz","cam":1,"action":"pan_left"}` and so on. Zoom (1–8×) also zooms the picture digitally.
* **Speed limit** (10–100 %): in the DRIVE section, sent as `{"cmd":"speed","limit":60}`. It is
  shared with the operator HUD and every other console.
* **E-STOP latches only.** It sends `{"cmd":"estop","estop":true}` over the WebSocket and also stops
  through the HUD's radio link. Releasing it means holding **HOLD TO RELEASE** for 1.5 s.
* **Telemetry column:**
  * drive (speed limit), attitude and heading;
  * navigation (satellite: position, satellites, altitude, HDOP);
  * signal (RSSI trend, SNR, quality, data rate, latency, loss);
  * power (battery, voltage, current, draw, runtime);
  * thermal (core, drive, motors, battery, ambient);
  * a UGV computer summary and mission time.
* **UGV SYSTEM:** the UGV computer's CPU (per core), load, memory, every temperature sensor,
  GPU, disks and network rates, refreshed every second.
* **LOGS:** live backend log with level and text filters, plus the daily log files.
* **Honest status:**
  * If the backend drops, the last values stay on screen, struck through, with their age.
  * If the vehicle stops sending, the data is marked `VEHICLE: SILENT`.
* **Themes** (Settings): Dark (olive drab), Light (desert), Blue (night navy), White (high contrast).

> **Safety:** the console E-STOP is an operator command, not a replacement for a hardware E-STOP.
> The vehicle must stop by itself when the backend's 5 Hz heartbeat stops arriving.

## Operator HUD (from EOD_v1)

The OPERATOR HUD page is the KAVACH Control v4 HUD from [EOD_v1](https://github.com/TheIshanJain/EOD_v1),
with the same layout, controls and safety chain:

```
DualSense ──BT──► tablet (KAVACH C2 app) ──USB serial $CTL 20 Hz──► Board A (transmitter) ──LoRa──► Board B (receiver)
                                        └──USB serial (direct)──────────────────────────────────► Board B (receiver)
```

| DualSense | Action |
|---|---|
| **R2** / **L2** | Throttle / brake (hold L2 at a standstill to reverse) |
| **Left stick** | Direction, diagonals included; sideways = pivot |
| **Right stick** | Camera pan / tilt (sent to the receiver) |
| **R1 / L1** | Speed limit +/−; hold to keep changing (synced with the console) |
| **△** | **E-STOP**: press = engage, hold 2 s = release |
| **D-pad** | Headlights / Strobe / AUX 1 / AUX 2 |
| ○ / Create | Command slot 1 / serial console |

The HUD has:

* **Drive panel:** stick, speed, gear, throttle and brake bars, wheel speeds, speed limit.
* **Receiver battery ring.**
* **E-STOP panel:** transmitter and receiver state.
* **Light and AUX tiles:** long-press a tile to assign a controller button.
* **Command buttons.**
* **Bottom bar:** LoRa air rate, latency, RSSI, CRC.
* **Standby overlay:** unlock with both sticks.
* **Serial console.**
* **Settings:** button mapping, deadzones, relay names, commands, LoRa air rate and power, safety.

The engine runs natively in the app, so the board and controller work on the tablet only. In a
browser the page shows the HUD without a link. Drive is enabled only while the app has focus and the
controller is connected. If no control arrives for 700 ms, the receiver stops.

Protocol: [docs/KAVACH_PROTOCOL.md](docs/KAVACH_PROTOCOL.md). Flash both boards with the v4
firmware from EOD_v1.

## API and vehicle integration

* **Swagger UI:** `http://192.168.0.130:8088/swagger-ui/` lists every endpoint: cameras and
  multi-user viewer sessions, PTZ, telemetry by group, control, system, logs, operators. It also
  documents the WebSocket message formats. Details: [backend/README.md](backend/README.md).
* **Vehicle team:** send satellite, signal, power and thermal data with
  [tools/kavach_vehicle_link.py](tools/kavach_vehicle_link.py) (Python standard library only). The
  guide is [docs/VEHICLE_INTEGRATION.md](docs/VEHICLE_INTEGRATION.md).

## Screenshots

All screenshots use the backend's test-pattern cameras and the test telemetry of
`tools/kavach_vehicle_link.py demo`, not real camera footage or vehicle data.

### Console: MAIN+2
Main camera plus two side cameras. Drag a camera's title bar onto the big tile to swap it in.
Below the cameras are pan / tilt / zoom for the selected camera; on the right, the telemetry column
with the speed limit.
![Console, MAIN+2](docs/screenshots/console.png)

### Console: 3-UP
![Console, 3-UP layout](docs/screenshots/console-3up.png)

### Operator HUD
KAVACH Control v4 HUD (EOD_v1): drive, receiver battery, E-STOP, lights / AUX / commands, LoRa link
status. Here the tablet is on the transmitter with the controller connected. The state was fed in
for the screenshot; on the tablet it comes from the board and the DualSense.
![Operator HUD](docs/screenshots/operator-hud.png)

### Operator HUD: settings
A live PS5 DualSense guide (pressed buttons, trigger levels and stick positions light up; each
control is labelled with what it does under the current mapping), standby unlock practice, button
mapping, drive, lights and commands, LoRa radio, safety.
![Operator HUD settings](docs/screenshots/hud-settings.png)

### UGV SYSTEM
The UGV computer's CPU (per core), load, memory, every temperature sensor, GPU, disks and network,
updated every second (this screenshot was taken on a development laptop).
![UGV SYSTEM](docs/screenshots/ugv-system.png)

### LOGS
Live backend log with level and text filters (here filtered on "session"), the daily log files and
a link to the API docs.
![LOGS](docs/screenshots/logs.png)

### Settings
Theme, backend address, connection status and the Swagger link.
![Settings](docs/screenshots/settings.png)

### Phone
<p>
<img src="docs/screenshots/phone-console.png" alt="Phone: camera" width="260">
<img src="docs/screenshots/phone-telemetry.png" alt="Phone: telemetry" width="260">
</p>

### API docs (Swagger)
`http://<backend>:8088/swagger-ui/`: every endpoint with its schema, and a "Try it out" button for each.
![Swagger UI](docs/screenshots/swagger.png)

## API endpoints

Base URL: `http://192.168.0.130:8088` (UGV) or `http://<laptop-ip>:8088`. Interactive documentation
is at `/swagger-ui/`, the OpenAPI JSON at `/api-docs/openapi.json`, and `/docs` redirects to Swagger.
Errors come back as `{"error":"…"}` with a 4xx/5xx status.

### Status

| Method | Path | What it does |
|---|---|---|
| GET | `/api/health` | Backend version, uptime, vehicle-data source (`vehicle` / `stale` / `none`), number of consoles and viewer sessions, every camera's state |
| GET | `/api/operators` | Consoles connected over the WebSocket: address, name (`?client=`), since when, commands sent, live logs on/off |

### Cameras and video sessions

| Method | Path | What it does |
|---|---|---|
| GET | `/api/cameras` | Every camera: name, role, `live` / `starting` / `disconnected` / `error`, reason, device, encoder kbit/s, viewers, size, fps |
| GET | `/api/cameras/{id}` | One camera |
| POST | `/api/cam/{id}/offer?client=<name>` | Start watching: body = WebRTC SDP offer `{"type":"offer","sdp":"…"}`, answer = `{"type":"answer","sdp":"…","session_id":7}`. Each call is a new, independent viewer session, so any number of people can watch any camera. |
| GET | `/api/sessions` | Every open viewer session: id, camera, viewer address and name, age, WebRTC state |
| GET | `/api/sessions/{id}` | One session |
| DELETE | `/api/sessions/{id}` | Disconnect that viewer |
| POST | `/api/cameras/{id}/ptz/{action}?step=5` | Pan / tilt / zoom step: `pan_left` `pan_right` `tilt_up` `tilt_down` `zoom_in` `zoom_out` `home` `stop` |
| POST | `/api/cameras/{id}/zoom/{action}` | Zoom `in` / `out` / `reset` (1–8×) |

### Telemetry

| Method | Path | What it does |
|---|---|---|
| GET | `/api/telemetry` | Everything: `{"source":"vehicle","age_ms":80,"data":{"lat":…,"rf_dbm":…}}`. A field the vehicle never sent is `null`. |
| GET | `/api/telemetry/navigation` | Satellite / GNSS + attitude: `lat lon alt_m fix sats hdop speed_kmh yaw pitch roll` |
| GET | `/api/telemetry/signal` | `rf_dbm snr_db link_quality data_mbps latency_ms packet_loss_pct` |
| GET | `/api/telemetry/power` | `batt_main batt_v batt_a power_w runtime_min batt_gcs` |
| GET | `/api/telemetry/thermal` | `core_temp drive_temp motor_l_temp motor_r_temp batt_temp ambient_temp` |
| GET | `/api/telemetry/mast` | `mast_az mast_el zoom lrf_m` |
| GET | `/api/telemetry/status` | `uptime_s total_s estop mode` |
| POST | `/api/telemetry` | Vehicle → backend over HTTP: any subset of the fields above (same as the UDP datagram to port 14560) |

### Control

| Method | Path | Body | What it does |
|---|---|---|---|
| GET | `/api/control` | | Current E-STOP, speed limit, mode, pan/tilt/zoom of every camera, who changed it last |
| POST | `/api/command` | any WebSocket command | Same JSON as on the WebSocket, e.g. `{"cmd":"estop","estop":true}` |
| POST | `/api/control/estop` | `{"estop":true}` | Latch (`true`) / release (`false`) the E-STOP; sent to the vehicle 5× |
| POST | `/api/control/speed` | `{"limit":60}` or `{"delta":-10}` | Speed limit, 10–100 % |
| POST | `/api/control/ptz` | `{"cam":1,"action":"pan_left","step":5}` or `{"cam":1,"pan":30,"tilt":-10,"zoom":2}` | Pan / tilt / zoom, step or absolute |
| POST | `/api/control/zoom` | `{"cam":0,"action":"in"}` or `{"cam":0,"zoom":2.5}` | Zoom the selected camera |
| POST | `/api/control/mode` | `{"mode":"patrol"}` | `recon` / `patrol` (refused while the E-STOP is latched) |

Every control call answers with `{"type":"ack","cmd":"speed","ok":true,"detail":"sent to vehicle …","control":{…}}`.

### UGV computer and logs

| Method | Path | What it does |
|---|---|---|
| GET | `/api/system` | CPU (total, per core, load, clock, model), memory and swap, every temperature sensor and the hottest, GPU, disks, network rates per interface, the backend process |
| GET | `/api/logs?after=&limit=&level=&q=` | Backend log lines from memory, newest last (`level` = minimum: error / warn / info / debug; `after` = only newer than this sequence number) |
| GET | `/api/logs/files` | Log files on disk: daily backend logs (7 days kept) and `service-events.log` (every service start / stop: how and by whom) |
| GET | `/api/logs/files/{name}?tail=N` | One log file as text: whole file (download), or only the last N lines |

### WebSocket `GET /ws?client=<name>`

Live data out, commands in. The current state is sent as soon as a client connects.

| Backend → client | Rate |
|---|---|
| `{"type":"telemetry","source":"vehicle","age_ms":…,"data":{…}}` | 10 Hz |
| `{"type":"control","data":{"estop":false,"speed_limit":50,"mode":"recon","ptz":{"0":{"pan":0,"tilt":0,"zoom":1}}}}` | on change + 1 Hz |
| `{"type":"cams","cams":[…]}` | 1 Hz |
| `{"type":"system","data":{…}}` | 1 Hz |
| `{"type":"ack","cmd":"…","ok":true,"detail":"…","control":{…}}` | reply to each command |
| `{"type":"log","entry":{…}}` | live, after `{"cmd":"logs","enabled":true}` |

| Client → backend | |
|---|---|
| `{"cmd":"estop","estop":true}` / `false` | E-STOP latch / release |
| `{"cmd":"speed","limit":60}` / `{"cmd":"speed","delta":10}` | speed limit |
| `{"cmd":"ptz","cam":1,"action":"pan_left"}` (`pan_right` `tilt_up` `tilt_down` `zoom_in` `zoom_out` `home` `stop`) | pan / tilt / zoom |
| `{"cmd":"zoom","cam":0,"action":"in"}` / `{"cmd":"zoom","cam":0,"zoom":2.5}` | zoom |
| `{"cmd":"mode","mode":"patrol"}` | mode |
| `{"cmd":"logs","enabled":true}` | live backend logs on / off |
| `{"cmd":"ping"}` | liveness |

### Vehicle side (UDP)

| Direction | Port | Content |
|---|---|---|
| vehicle → backend | UDP 14560 | one JSON object per datagram, any subset of the telemetry fields |
| backend → vehicle | UDP `vehicle_cmd_addr` (e.g. 14561) | commands (`estop`, `speed`, `ptz`, `zoom`, `mode`) + 5 Hz heartbeat `{"type":"heartbeat","operators":1,"estop":false,"speed_limit":50}` |
| video | UDP 50000–50200 | WebRTC media to each viewer |

Python client for the vehicle team: [tools/kavach_vehicle_link.py](tools/kavach_vehicle_link.py)
(also downloadable from `http://192.168.0.130:7600`, with the integration guide);
guide: [docs/VEHICLE_INTEGRATION.md](docs/VEHICLE_INTEGRATION.md).

## Cameras

Configured per machine and picked by **USB serial number** or **USB model id** (`usb_id`, e.g.
`8086:0b5c`), plus interface and V4L2 node, so re-plugging doesn't mix the channels up. The vehicle's config is
[backend/config.ugv.toml](backend/config.ugv.toml):

| Channel | Camera | Stream |
|---|---|---|
| CAM 1 | Intel RealSense D455 (`usb_id 8086:0b5c`), colour | 1280×720, 30 fps |
| CAM 2 | Intel RealSense D405 `260323071693`, colour | 1280×720, 30 fps |
| CAM 3 | Intel RealSense D405 `260323070282`, colour | 1280×720, 30 fps |

A camera that is unplugged or not assigned shows **CAMERA DISCONNECTED** within about a second, and
its video returns by itself when it is plugged in again.

**RealSense cameras need a USB 3 port (blue) and a USB 3 cable.** On a USB 2.0 link they show up
but send no video and hide their serial number; the console then shows *CAMERA ERROR: camera is on
a USB 2.0 link*. Check with `lsusb -t` on the UGV: the camera must show `5000M`, not `480M`.

## Requirements

| Install | Needed for |
|---|---|
| Rust, stable ([rustup.rs](https://rustup.rs)) | everything |
| `rustup target add wasm32-unknown-unknown` and dioxus-cli 0.7: `cargo install dioxus-cli --version '^0.7' --locked` | the web console |
| ffmpeg with libx264: `sudo apt install ffmpeg` | camera encoding |
| Android SDK + NDK, JDK 17+, `rustup target add aarch64-linux-android` | building the APK only |

## Laptop quick start

```bash
./run.sh            # build what changed, run the backend (APK page on :7600)
./run.sh --stop     # stop a backend running in the background
```

## Android APK

```bash
android/build_apk.sh                       # -> dist/kavach-c2.apk (arm64 phones and tablets)
android/build_apk.sh x86_64-linux-android  # -> dist/kavach-c2-x86_64.apk (Android emulator)
```

A running laptop backend offers the new APK on `:7600` with its version and build time. The APK is
signed with this computer's debug key: an APK built on another computer can't update it (uninstall
first), and fielded devices need a release keystore.

## Development

```bash
dx serve                                   # console with hot reload on http://127.0.0.1:8080
cargo test                                 # console tests
cd backend && cargo test --release         # backend tests
python3 tools/kavach_vehicle_link.py --host 127.0.0.1 demo   # TEST ONLY: made-up vehicle data
```

Add `?backend=<ip>` to the console URL to point a browser at another backend.

## Repository layout

```
run.sh                      build + run the backend (laptop)
src/                        console (Dioxus)
  main.rs                   app root, pages, link-event loop
  state.rs                  app state, control / system / log events from the backend
  hud.rs                    operator HUD (EOD_v1) page, widgets, settings, serial console
  telemetry.rs              telemetry model (same wire format as the backend)
  components/               header, side rail, cameras, telemetry, UGV system, logs, settings
assets/
  c2_link.js                browser side: backend discovery, WebSocket, WebRTC, HUD bridge
  main.css, hud.css         design tokens for the 4 themes + layouts
android/                    manifest, MainActivity (HUD engine: USB serial, controller, $CTL), build_apk.sh
backend/                    streaming / telemetry / control / API server, see backend/README.md
tools/
  kavach_vehicle_link.py    vehicle-side Python client (telemetry out, commands in)
  deploy_ugv.sh             install / update the backend on the UGV computer
docs/                       vehicle integration guide, HUD protocol, screenshots
```
