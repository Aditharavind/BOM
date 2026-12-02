#!/usr/bin/env python3
"""
KAVACH vehicle link: send vehicle data to the KAVACH C2 console, receive operator commands.

    vehicle software --telemetry (UDP 14560 or HTTP POST /api/telemetry)--> KAVACH backend --> every console
    vehicle software <--commands + 5 Hz heartbeat (UDP, default port 14561)-- KAVACH backend

Python 3.8+, standard library only (nothing to install). Use it as a library:

    from kavach_vehicle_link import KavachLink

    link = KavachLink("192.168.0.130")                       # KAVACH backend address
    link.send_navigation(lat=12.9718, lon=77.5947, alt_m=920, fix="GPS 3D", sats=14, hdop=0.8,
                         speed_kmh=4.2, yaw=51.0, pitch=2.1, roll=-0.4)
    link.send_signal(rf_dbm=-71, snr_db=24, link_quality=93, data_mbps=8.4, latency_ms=38, packet_loss_pct=0.2)
    link.send_power(batt_main=82, batt_v=48.6, batt_a=12.5, power_w=607, runtime_min=95, batt_gcs=90)
    link.send_thermal(core_temp=44.5, drive_temp=47.0, motor_l_temp=52, motor_r_temp=51, batt_temp=31, ambient_temp=29)
    link.send(lrf_m=142, mode="recon")                       # any other field(s), any time

    link.on_estop = lambda on: print("E-STOP", on)           # operator commands
    link.on_speed = lambda limit: print("speed limit", limit, "%")
    link.on_ptz = lambda cam, action, pan, tilt, zoom: print("ptz", cam, action, pan, tilt, zoom)
    link.on_link_lost = lambda: print("NO OPERATOR HEARTBEAT: stop the vehicle")
    link.start_listening()                                   # background thread

or from the command line:

    python3 kavach_vehicle_link.py --host 192.168.0.130 send --set rf_dbm=-80 --set batt_main=60
    python3 kavach_vehicle_link.py --host 192.168.0.130 listen          # print commands from the console
    python3 kavach_vehicle_link.py --host 192.168.0.130 demo            # TEST ONLY: made-up moving values

Send any subset of fields whenever you have new values (e.g. GNSS at 5-10 Hz, power at 1 Hz).
Fields you never send are shown as "--" on the console. Units and all field names: FIELDS below and
docs/VEHICLE_INTEGRATION.md (also downloadable from http://192.168.0.130:7600).

Running ON the UGV computer: use --host 127.0.0.1; commands arrive on UDP 14561 (the UGV backend's
`vehicle_cmd_addr = "127.0.0.1:14561"`). On another board: --host 192.168.0.130, and set
`vehicle_cmd_addr = "<that-board-ip>:14561"` in ~/Adith/backend/config.toml on the UGV.
"""

import argparse
import json
import math
import socket
import threading
import time
import urllib.error
import urllib.request

# field -> (group, unit / meaning). Same names as the backend (GET /api/telemetry, Swagger).
FIELDS = {
    # satellite / navigation
    "lat": ("navigation", "latitude, degrees WGS-84"),
    "lon": ("navigation", "longitude, degrees WGS-84"),
    "alt_m": ("navigation", "altitude above mean sea level, m"),
    "fix": ("navigation", 'fix type text, e.g. "NAVIC + RTK FIX", "GPS 3D", "NO FIX"'),
    "sats": ("navigation", "satellites used (integer)"),
    "hdop": ("navigation", "horizontal dilution of precision"),
    "speed_kmh": ("navigation", "ground speed, km/h"),
    "yaw": ("navigation", "heading, degrees 0-360 (0 = north)"),
    "pitch": ("navigation", "pitch, degrees (+ = nose up)"),
    "roll": ("navigation", "roll, degrees (+ = right side down)"),
    # signal
    "rf_dbm": ("signal", "received signal strength, dBm"),
    "snr_db": ("signal", "signal-to-noise ratio, dB"),
    "link_quality": ("signal", "link quality, 0-100 %"),
    "data_mbps": ("signal", "link throughput, Mbit/s"),
    "latency_ms": ("signal", "round-trip latency, ms"),
    "packet_loss_pct": ("signal", "packet loss, %"),
    # power
    "batt_main": ("power", "main battery state of charge, %"),
    "batt_v": ("power", "main battery voltage, V"),
    "batt_a": ("power", "main battery current, A (+ = discharging)"),
    "power_w": ("power", "total power draw, W"),
    "runtime_min": ("power", "estimated runtime left, minutes"),
    "batt_gcs": ("power", "ground control station battery, %"),
    # thermal
    "core_temp": ("thermal", "vehicle computer / core temperature, degC"),
    "drive_temp": ("thermal", "drive electronics temperature, degC"),
    "motor_l_temp": ("thermal", "left motor temperature, degC"),
    "motor_r_temp": ("thermal", "right motor temperature, degC"),
    "batt_temp": ("thermal", "battery pack temperature, degC"),
    "ambient_temp": ("thermal", "outside air temperature, degC"),
    # mast / payload
    "mast_az": ("mast", "mast azimuth, degrees"),
    "mast_el": ("mast", "mast elevation, degrees"),
    "zoom": ("mast", "camera zoom, x"),
    "lrf_m": ("mast", "laser range finder distance, m"),
    # status
    "uptime_s": ("status", "seconds since vehicle power-on (integer)"),
    "total_s": ("status", "total operating seconds (integer)"),
    "estop": ("status", "vehicle E-stop state, true / false"),
    "mode": ("status", '"recon" or "patrol"'),
}


class KavachLink:
    """Telemetry sender + command receiver for the KAVACH backend."""

    def __init__(self, host, telemetry_port=14560, transport="udp", http_port=8088,
                 listen_port=14561, heartbeat_timeout_s=1.0):
        self.host = host
        self.telemetry_port = telemetry_port
        self.transport = transport          # "udp" (default, lowest latency) or "http"
        self.http_port = http_port
        self.listen_port = listen_port
        self.heartbeat_timeout_s = heartbeat_timeout_s
        self._sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self._warned = set()

        # Command callbacks (set the ones you need). They run on the listener thread.
        self.on_estop = None        # (estop: bool)
        self.on_speed = None        # (speed_limit: int, % 10-100)
        self.on_ptz = None          # (cam: int, action: str|None, pan: float, tilt: float, zoom: float)
        self.on_zoom = None         # (cam: int, zoom: float)
        self.on_mode = None         # (mode: str)
        self.on_heartbeat = None    # (msg: dict) {"operators":1,"estop":false,"speed_limit":50,...}
        self.on_link_lost = None    # () no heartbeat for heartbeat_timeout_s -> stop the vehicle!
        self.on_link_ok = None      # () heartbeats are back
        self.on_command = None      # (msg: dict) every command, raw

        self.estop = False          # last state commanded by the operators
        self.speed_limit = None
        self.operators = 0
        self._last_hb = None
        self._lost = True
        self._seen = {}             # cmd seq -> time (commands are repeated; act once)
        self._thread = None
        self._running = False

    # ------------------------------------------------------------------ sending
    def send(self, **fields):
        """Send any subset of telemetry fields. Returns True if it went out."""
        for k in fields:
            if k not in FIELDS and k not in self._warned:
                self._warned.add(k)
                print(f"[kavach] warning: unknown field {k!r} is ignored by the backend")
        data = {k: v for k, v in fields.items() if v is not None}
        if not data:
            return False
        if self.transport == "http":
            req = urllib.request.Request(
                f"http://{self.host}:{self.http_port}/api/telemetry",
                data=json.dumps(data).encode(), headers={"Content-Type": "application/json"}, method="POST")
            try:
                with urllib.request.urlopen(req, timeout=2) as r:
                    return r.status == 200
            except (urllib.error.URLError, OSError) as e:
                print(f"[kavach] HTTP send failed: {e}")
                return False
        self._sock.sendto(json.dumps(data).encode(), (self.host, self.telemetry_port))
        return True

    def send_navigation(self, lat=None, lon=None, alt_m=None, fix=None, sats=None, hdop=None,
                        speed_kmh=None, yaw=None, pitch=None, roll=None):
        """Satellite / GNSS position + attitude."""
        return self.send(lat=lat, lon=lon, alt_m=alt_m, fix=fix, sats=sats, hdop=hdop,
                         speed_kmh=speed_kmh, yaw=yaw, pitch=pitch, roll=roll)

    def send_signal(self, rf_dbm=None, snr_db=None, link_quality=None, data_mbps=None,
                    latency_ms=None, packet_loss_pct=None):
        """Radio link."""
        return self.send(rf_dbm=rf_dbm, snr_db=snr_db, link_quality=link_quality, data_mbps=data_mbps,
                         latency_ms=latency_ms, packet_loss_pct=packet_loss_pct)

    def send_power(self, batt_main=None, batt_v=None, batt_a=None, power_w=None, runtime_min=None, batt_gcs=None):
        """Batteries and power draw."""
        return self.send(batt_main=batt_main, batt_v=batt_v, batt_a=batt_a, power_w=power_w,
                         runtime_min=runtime_min, batt_gcs=batt_gcs)

    def send_thermal(self, core_temp=None, drive_temp=None, motor_l_temp=None, motor_r_temp=None,
                     batt_temp=None, ambient_temp=None):
        """Temperatures, degC."""
        return self.send(core_temp=core_temp, drive_temp=drive_temp, motor_l_temp=motor_l_temp,
                         motor_r_temp=motor_r_temp, batt_temp=batt_temp, ambient_temp=ambient_temp)

    # ------------------------------------------------------------------ receiving
    def start_listening(self):
        """Receive operator commands and heartbeats on UDP `listen_port` (background thread)."""
        if self._thread:
            return
        self._running = True
        self._thread = threading.Thread(target=self._listen, name="kavach-listen", daemon=True)
        self._thread.start()
        threading.Thread(target=self._watchdog, name="kavach-watchdog", daemon=True).start()

    def stop(self):
        self._running = False

    @property
    def link_ok(self):
        """True while operator heartbeats arrive (and at least one console is connected)."""
        return not self._lost

    def _listen(self):
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("0.0.0.0", self.listen_port))
        s.settimeout(0.5)
        print(f"[kavach] listening for commands on UDP {self.listen_port}")
        while self._running:
            try:
                raw, _ = s.recvfrom(65535)
                msg = json.loads(raw)
            except socket.timeout:
                continue
            except (ValueError, OSError):
                continue
            if msg.get("type") == "heartbeat":
                self._last_hb = time.monotonic()
                self.operators = msg.get("operators", 0)
                self.estop = bool(msg.get("estop", self.estop))
                self.speed_limit = msg.get("speed_limit", self.speed_limit)
                if self.on_heartbeat:
                    self.on_heartbeat(msg)
            elif msg.get("type") == "command":
                seq = msg.get("seq")
                now = time.monotonic()
                if seq in self._seen:          # E-STOP is sent 5x with the same seq: act once
                    continue
                self._seen[seq] = now
                if len(self._seen) > 512:
                    self._seen = {k: t for k, t in self._seen.items() if now - t < 10}
                self._dispatch(msg)

    def _dispatch(self, m):
        if self.on_command:
            self.on_command(m)
        c = m.get("cmd")
        if c == "estop":
            self.estop = bool(m.get("estop"))
            if self.on_estop:
                self.on_estop(self.estop)
        elif c == "speed":
            self.speed_limit = m.get("speed_limit")
            if self.on_speed:
                self.on_speed(self.speed_limit)
        elif c == "ptz" and self.on_ptz:
            self.on_ptz(m.get("cam"), m.get("action"), m.get("pan"), m.get("tilt"), m.get("zoom"))
        elif c == "zoom" and self.on_zoom:
            self.on_zoom(m.get("cam"), m.get("zoom"))
        elif c == "mode" and self.on_mode:
            self.on_mode(m.get("mode"))

    def _watchdog(self):
        while self._running:
            time.sleep(0.1)
            ok = (self._last_hb is not None and time.monotonic() - self._last_hb < self.heartbeat_timeout_s
                  and self.operators > 0)
            if not ok and not self._lost:
                self._lost = True
                if self.on_link_lost:
                    self.on_link_lost()
            elif ok and self._lost:
                self._lost = False
                if self.on_link_ok:
                    self.on_link_ok()


# ---------------------------------------------------------------------- command line
def _parse_value(v):
    if v.lower() in ("true", "false"):
        return v.lower() == "true"
    try:
        return int(v)
    except ValueError:
        pass
    try:
        return float(v)
    except ValueError:
        return v


def _demo(link, hz):
    """TEST ONLY: made-up moving values, to check the console end to end before real data exists."""
    print("[kavach] DEMO: sending made-up values (not real vehicle data). Ctrl+C to stop.")
    t0 = time.monotonic()
    n = 0
    while True:
        t = time.monotonic() - t0
        link.send_navigation(lat=12.9718 + 0.00001 * t, lon=77.5947 + 0.000015 * t, alt_m=920 + math.sin(t / 9),
                             fix="GPS 3D", sats=13 + int(t / 7) % 3, hdop=0.9, speed_kmh=max(0.0, 4 + math.sin(t / 5)),
                             yaw=(50 + 10 * math.sin(t / 20)) % 360, pitch=2 * math.sin(t / 3), roll=math.cos(t / 4))
        if n % max(1, hz // 2) == 0:
            link.send_signal(rf_dbm=-72 + 4 * math.sin(t / 9), snr_db=24 + 3 * math.sin(t / 7), link_quality=92,
                             data_mbps=8.4 + math.sin(t / 6), latency_ms=35 + 5 * math.sin(t / 4), packet_loss_pct=0.3)
        if n % hz == 0:
            link.send_power(batt_main=max(0.0, 85 - t / 120), batt_v=48.5 - t / 2000, batt_a=12 + math.sin(t / 5),
                            power_w=590 + 30 * math.sin(t / 5), runtime_min=max(0.0, 100 - t / 60), batt_gcs=91)
            link.send_thermal(core_temp=44 + math.sin(t / 20), drive_temp=46 + math.sin(t / 17), motor_l_temp=51,
                              motor_r_temp=50, batt_temp=31, ambient_temp=29)
            link.send(uptime_s=int(t), mode="recon", lrf_m=142)
        n += 1
        time.sleep(1.0 / hz)


def main():
    ap = argparse.ArgumentParser(description="KAVACH vehicle link: send telemetry, receive operator commands.")
    ap.add_argument("--host", required=True, help="KAVACH backend address, e.g. 192.168.0.130")
    ap.add_argument("--port", type=int, default=14560, help="backend telemetry UDP port (default 14560)")
    ap.add_argument("--http", action="store_true", help="send over HTTP POST /api/telemetry instead of UDP")
    ap.add_argument("--http-port", type=int, default=8088)
    ap.add_argument("--listen-port", type=int, default=14561, help="UDP port for commands (backend vehicle_cmd_addr)")
    sub = ap.add_subparsers(dest="action", required=True)
    s = sub.add_parser("send", help="send fields once: --set rf_dbm=-80 --set fix='GPS 3D'")
    s.add_argument("--set", action="append", default=[], metavar="FIELD=VALUE")
    sub.add_parser("listen", help="print operator commands and heartbeats")
    d = sub.add_parser("demo", help="TEST ONLY: stream made-up moving values")
    d.add_argument("--hz", type=int, default=10)
    sub.add_parser("fields", help="list every field with its unit")
    a = ap.parse_args()

    if a.action == "fields":
        for k, (g, u) in FIELDS.items():
            print(f"{g:11s} {k:16s} {u}")
        return
    link = KavachLink(a.host, a.port, "http" if a.http else "udp", a.http_port, a.listen_port)
    if a.action == "send":
        fields = {}
        for kv in a.set:
            k, _, v = kv.partition("=")
            fields[k.strip()] = _parse_value(v.strip())
        print("sent" if link.send(**fields) else "nothing sent", fields)
    elif a.action == "listen":
        link.on_command = lambda m: print("COMMAND", json.dumps(m))
        link.on_link_lost = lambda: print("!! no operator heartbeat (or no console connected): STOP the vehicle")
        link.on_link_ok = lambda: print("operator link OK")
        link.start_listening()
        try:
            while True:
                time.sleep(2)
                if link.link_ok:
                    print(f"heartbeat OK: consoles={link.operators} estop={link.estop} speed_limit={link.speed_limit}%", flush=True)
                else:
                    print("no heartbeat from the backend (or no console connected)", flush=True)
        except KeyboardInterrupt:
            pass
    elif a.action == "demo":
        link.on_command = lambda m: print("COMMAND", json.dumps(m))
        link.start_listening()
        try:
            _demo(link, max(1, a.hz))
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
