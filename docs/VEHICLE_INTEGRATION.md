# Sending vehicle data to the KAVACH console

This is for the team writing the vehicle-side software. It covers how to get your data (satellite
position, radio signal, power, thermal) onto the KAVACH operator console, and which operator
commands come back to you.

```
your software ──telemetry: UDP 14560  (or HTTP POST /api/telemetry)──▶ KAVACH backend ──▶ every console
your software ◀──commands + 5 Hz heartbeat: UDP 14561 (you choose the port)── KAVACH backend
```

The backend runs on the UGV computer (`192.168.0.130`, port 8088). The full API is documented in
Swagger at `http://192.168.0.130:8088/swagger-ui/`.

## Quick start (Python)

Copy [`tools/kavach_vehicle_link.py`](../tools/kavach_vehicle_link.py) into your project (also
downloadable from the UGV: `http://192.168.0.130:7600`). It needs Python 3.8+ and nothing else.
On the UGV computer itself use `KavachLink("127.0.0.1")`.

```python
from kavach_vehicle_link import KavachLink

link = KavachLink("192.168.0.130")

# send whenever you have new values, any subset of fields
link.send_navigation(lat=12.9718, lon=77.5947, alt_m=920, fix="GPS 3D", sats=14, hdop=0.8,
                     speed_kmh=4.2, yaw=51.0, pitch=2.1, roll=-0.4)
link.send_signal(rf_dbm=-71, snr_db=24, link_quality=93, data_mbps=8.4, latency_ms=38, packet_loss_pct=0.2)
link.send_power(batt_main=82, batt_v=48.6, batt_a=12.5, power_w=607, runtime_min=95)
link.send_thermal(core_temp=44.5, drive_temp=47, motor_l_temp=52, motor_r_temp=51, batt_temp=31, ambient_temp=29)

# operator commands (run on a background thread)
link.on_estop = lambda on: stop_motors() if on else None
link.on_speed = lambda limit_pct: set_speed_limit(limit_pct)
link.on_link_lost = lambda: stop_motors()     # no operator heartbeat for 1 s
link.start_listening()
```

From a shell, to check the link before writing any code:

```bash
python3 kavach_vehicle_link.py --host 192.168.0.130 fields      # every field with its unit
python3 kavach_vehicle_link.py --host 192.168.0.130 send --set rf_dbm=-80 --set batt_main=60
python3 kavach_vehicle_link.py --host 192.168.0.130 listen      # print commands from the console
python3 kavach_vehicle_link.py --host 192.168.0.130 demo        # TEST ONLY: made-up moving values
```

The console shows `VEHICLE: LIVE` as soon as the first packet arrives. A field you never send is
shown as `—`; nothing is ever made up. If nothing arrives for 2 s, the console marks the data
`VEHICLE: SILENT` and freezes the last values.

## Telemetry fields

Send one JSON object per UDP datagram (or per HTTP POST) with any subset of these keys. Unknown keys
are ignored. Send each group at whatever rate you have: position at 5–10 Hz, power and thermal at
1 Hz is plenty.

| Group | Field | Unit / meaning |
|---|---|---|
| satellite / navigation | `lat`, `lon` | degrees, WGS-84 |
| | `alt_m` | m above mean sea level |
| | `fix` | text, e.g. `"NAVIC + RTK FIX"`, `"GPS 3D"`, `"NO FIX"` |
| | `sats` | satellites used (integer) |
| | `hdop` | horizontal dilution of precision |
| | `speed_kmh` | ground speed |
| | `yaw`, `pitch`, `roll` | degrees: heading 0–360 (0 = north), + = nose up, + = right side down |
| signal | `rf_dbm` | received signal strength, dBm |
| | `snr_db` | signal-to-noise ratio |
| | `link_quality` | 0–100 % |
| | `data_mbps` | link throughput |
| | `latency_ms` | round-trip latency |
| | `packet_loss_pct` | % |
| power | `batt_main` | main battery state of charge, % |
| | `batt_v`, `batt_a` | main battery voltage, current (+ = discharging) |
| | `power_w` | total power draw |
| | `runtime_min` | estimated runtime left |
| | `batt_gcs` | ground station battery, % |
| thermal | `core_temp`, `drive_temp` | °C: vehicle computer, drive electronics |
| | `motor_l_temp`, `motor_r_temp`, `batt_temp`, `ambient_temp` | °C |
| mast | `mast_az`, `mast_el`, `zoom`, `lrf_m` | degrees, degrees, ×, laser range in m |
| status | `uptime_s`, `total_s` | seconds (integers) |
| | `estop` | your own E-stop state, `true` / `false` |
| | `mode` | `"recon"` or `"patrol"` |

Without Python, any language works:

```bash
echo '{"lat":12.9718,"lon":77.5947,"sats":14,"rf_dbm":-71}' | nc -u -w0 192.168.0.130 14560
curl -X POST http://192.168.0.130:8088/api/telemetry -H 'content-type: application/json' -d '{"batt_main":82}'
```

A vehicle-reported `"estop": true` latches the E-STOP on every console.

## Commands you receive

**Software running on the UGV computer itself** gets them already: the backend sends to
`127.0.0.1:14561`, so listen on UDP 14561 (and send telemetry to `127.0.0.1`).
**Software on another board:** set `vehicle_cmd_addr = "<your-ip>:14561"` in
`~/Adith/backend/config.toml` on the UGV, then run `sudo systemctl restart kavach-backend`.
Commands are UDP JSON datagrams:

```json
{"v":1,"type":"command","seq":22,"cmd":"estop","estop":true}
{"v":1,"type":"command","seq":23,"cmd":"speed","speed_limit":60}
{"v":1,"type":"command","seq":24,"cmd":"ptz","cam":1,"action":"pan_left","pan":-5.0,"tilt":0.0,"zoom":1.0}
{"v":1,"type":"command","seq":25,"cmd":"zoom","cam":0,"zoom":2.0}
{"v":1,"type":"command","seq":26,"cmd":"mode","mode":"patrol"}
{"v":1,"type":"heartbeat","seq":160,"operators":1,"estop":false,"speed_limit":60}
```

* **E-STOP** is sent 5 times with the same `seq`. Act on it once and ignore duplicate `seq` values;
  `KavachLink` does this for you.
* **speed_limit** is a percentage of the vehicle's maximum speed, from 10 to 100. Never exceed it.
* **ptz** and **zoom** carry the absolute target (`pan`, `tilt` in degrees, `zoom` 1–8×), so you
  don't have to integrate the steps.
* **heartbeat** arrives at 5 Hz and repeats the current `estop` and `speed_limit`.

### Required failsafe

Stop the vehicle if heartbeats stop for more than 1 s, or if `operators` stays 0. That means the
backend crashed, the radio dropped, or nobody is watching. `KavachLink.on_link_lost` implements this
check. The console's E-STOP is an operator command, not a replacement for a hardware E-stop.

## Checking it end to end

1. Run `python3 kavach_vehicle_link.py --host 192.168.0.130 demo` on your machine.
2. Open the console at `http://192.168.0.130:8088`. The header shows `VEHICLE: LIVE`, and the
   telemetry column fills in.
3. Press E-STOP or change the speed limit on the console. The demo terminal prints the `COMMAND`
   lines it receives, provided `vehicle_cmd_addr` points at your machine.
