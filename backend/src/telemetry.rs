//! Telemetry + control link.
//!
//!   vehicle --UDP JSON / POST /api/telemetry (full or partial)--> [merge] --> state --WS @ hz--> consoles
//!   console --WS command / REST POST /api/control/*--> [control state] --UDP JSON--> vehicle
//!   backend --5 Hz heartbeat (operators, estop, speed limit)--> vehicle   (vehicle-side watchdog)
//!
//! No simulator: a value the vehicle has never sent is `null`, and the frame's `source` says
//! whether the data is live (`vehicle`), frozen (`stale`) or has never arrived (`none`).

use crate::config::TelemetryCfg;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::broadcast;
use tracing::{debug, info, warn};
use utoipa::ToSchema;

/// Vehicle state shown on the console. Every field is optional on the wire (send any subset);
/// `null` = never reported. Field names are the wire format (see `tools/kavach_vehicle_link.py`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Telemetry {
    // ---- satellite / navigation (GNSS + IMU)
    /// Latitude, degrees (WGS-84).
    pub lat: Option<f64>,
    /// Longitude, degrees (WGS-84).
    pub lon: Option<f64>,
    /// Altitude above mean sea level, m.
    pub alt_m: Option<f64>,
    /// Fix type text, e.g. "NAVIC + RTK FIX", "GPS 3D", "NO FIX".
    pub fix: Option<String>,
    /// Satellites used in the fix.
    pub sats: Option<u32>,
    /// Horizontal dilution of precision.
    pub hdop: Option<f64>,
    /// Ground speed, km/h.
    pub speed_kmh: Option<f64>,
    /// Heading / yaw, degrees 0-360 (0 = north).
    pub yaw: Option<f64>,
    /// Pitch, degrees (+ = nose up).
    pub pitch: Option<f64>,
    /// Roll, degrees (+ = right side down).
    pub roll: Option<f64>,
    // ---- signal (radio link)
    /// Received signal strength, dBm.
    pub rf_dbm: Option<f64>,
    /// Signal-to-noise ratio, dB.
    pub snr_db: Option<f64>,
    /// Link quality 0-100 %.
    pub link_quality: Option<f64>,
    /// Link throughput, Mbit/s.
    pub data_mbps: Option<f64>,
    /// Round-trip latency, ms.
    pub latency_ms: Option<f64>,
    /// Packet loss, %.
    pub packet_loss_pct: Option<f64>,
    // ---- power
    /// Main (traction) battery state of charge, %.
    pub batt_main: Option<f64>,
    /// Main battery voltage, V.
    pub batt_v: Option<f64>,
    /// Main battery current, A (+ = discharging).
    pub batt_a: Option<f64>,
    /// Total power draw, W.
    pub power_w: Option<f64>,
    /// Estimated runtime left, minutes.
    pub runtime_min: Option<f64>,
    /// Ground-control-station battery, %.
    pub batt_gcs: Option<f64>,
    // ---- thermal
    /// Vehicle computer / core temperature, °C.
    pub core_temp: Option<f64>,
    /// Drive electronics temperature, °C.
    pub drive_temp: Option<f64>,
    /// Left / right motor temperature, °C.
    pub motor_l_temp: Option<f64>,
    pub motor_r_temp: Option<f64>,
    /// Battery pack temperature, °C.
    pub batt_temp: Option<f64>,
    /// Outside air temperature, °C.
    pub ambient_temp: Option<f64>,
    // ---- mast / payload
    pub mast_az: Option<f64>,
    pub mast_el: Option<f64>,
    pub zoom: Option<f64>,
    /// Laser range finder distance, m.
    pub lrf_m: Option<f64>,
    // ---- mission / status
    /// Time since vehicle power-on, s.
    pub uptime_s: Option<u64>,
    /// Total operating time, s.
    pub total_s: Option<u64>,
    /// Emergency stop as reported by the vehicle.
    pub estop: Option<bool>,
    /// Mode as reported by the vehicle ("recon" | "patrol" | …).
    pub mode: Option<String>,
}

/// Field groups used by `GET /api/telemetry/{group}`.
pub const GROUPS: &[(&str, &[&str])] = &[
    ("navigation", &["lat", "lon", "alt_m", "fix", "sats", "hdop", "speed_kmh", "yaw", "pitch", "roll"]),
    ("signal", &["rf_dbm", "snr_db", "link_quality", "data_mbps", "latency_ms", "packet_loss_pct"]),
    ("power", &["batt_main", "batt_v", "batt_a", "power_w", "runtime_min", "batt_gcs"]),
    ("thermal", &["core_temp", "drive_temp", "motor_l_temp", "motor_r_temp", "batt_temp", "ambient_temp"]),
    ("mast", &["mast_az", "mast_el", "zoom", "lrf_m"]),
    ("status", &["uptime_s", "total_s", "estop", "mode"]),
];

/// Merge a (possibly partial) JSON object into the state. Unknown keys are ignored.
/// Returns the merged state and the number of known keys applied.
pub fn merge(state: &Telemetry, patch: &Value) -> Option<(Telemetry, usize)> {
    let mut v = serde_json::to_value(state).ok()?;
    let (vo, po) = (v.as_object_mut()?, patch.as_object()?);
    let mut n = 0;
    for (k, val) in po {
        if vo.contains_key(k) {
            vo.insert(k.clone(), val.clone());
            n += 1;
        }
    }
    serde_json::from_value(v).ok().map(|t| (t, n))
}

// ------------------------------------------------------------------------------------------------
// Control state (operator side) - shared by every console, survives reconnects.

/// Pan / tilt / zoom of one camera (mast gimbal + zoom). Pan/tilt in degrees, zoom = magnification.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct Ptz {
    pub pan: f64,
    pub tilt: f64,
    pub zoom: f64,
}
impl Default for Ptz {
    fn default() -> Self {
        Self { pan: 0.0, tilt: 0.0, zoom: 1.0 }
    }
}

pub const SPEED_MIN: i32 = 10;
pub const SPEED_MAX: i32 = 100;
pub const ZOOM_MIN: f64 = 1.0;
pub const ZOOM_MAX: f64 = 8.0;
const ZOOM_STEP: f64 = 1.25;

/// What the operators have commanded. `GET /api/control`, WebSocket `{"type":"control"}`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ControlState {
    /// Operator emergency stop latched.
    pub estop: bool,
    /// Speed limit, % of the vehicle maximum (10-100).
    pub speed_limit: i32,
    /// "recon" | "patrol"
    pub mode: String,
    /// Pan / tilt / zoom per camera id.
    pub ptz: BTreeMap<usize, Ptz>,
    /// Last change: unix ms and who made it (client address).
    pub updated_ms: u64,
    pub updated_by: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, ToSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PtzAction {
    PanLeft,
    PanRight,
    TiltUp,
    TiltDown,
    ZoomIn,
    ZoomOut,
    /// Pan 0, tilt 0, zoom 1x.
    Home,
    /// Stop a continuous move (forwarded to the vehicle; no state change).
    Stop,
}

/// Commands from a console. The same JSON is accepted on the WebSocket and by `POST /api/command`.
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Emergency stop. `{"cmd":"estop","estop":true}` latches it, `false` releases it.
    Estop {
        #[serde(alias = "latched")]
        estop: bool,
    },
    /// Speed limit: absolute `limit` (10-100 %) or relative `delta` (e.g. +10 / -10).
    Speed {
        #[serde(default)]
        limit: Option<i32>,
        #[serde(default)]
        delta: Option<i32>,
    },
    /// Pan / tilt / zoom a camera: a step `action`, and/or absolute `pan`/`tilt`/`zoom`.
    Ptz {
        #[serde(default)]
        cam: usize,
        #[serde(default)]
        action: Option<PtzAction>,
        /// Step for pan/tilt actions, degrees (default 5).
        #[serde(default)]
        step: Option<f64>,
        #[serde(default)]
        pan: Option<f64>,
        #[serde(default)]
        tilt: Option<f64>,
        #[serde(default)]
        zoom: Option<f64>,
    },
    /// Zoom the selected camera: absolute `zoom` (1-8x) or `action` "in" / "out" / "reset".
    Zoom {
        cam: usize,
        #[serde(default)]
        zoom: Option<f64>,
        #[serde(default)]
        action: Option<ZoomAction>,
    },
    /// Mission mode: "recon" or "patrol".
    Mode { mode: String },
    /// WebSocket only: start / stop receiving live backend log lines (`{"type":"log"}`).
    Logs { enabled: bool },
    /// Liveness check; answered with an ack.
    Ping,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, ToSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ZoomAction {
    In,
    Out,
    Reset,
}

impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Command::Estop { .. } => "estop",
            Command::Speed { .. } => "speed",
            Command::Ptz { .. } => "ptz",
            Command::Zoom { .. } => "zoom",
            Command::Mode { .. } => "mode",
            Command::Logs { .. } => "logs",
            Command::Ping => "ping",
        }
    }
}

/// Result of a command (WebSocket `{"type":"ack"}`, REST response body).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Ack {
    /// Always "ack".
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub cmd: String,
    pub ok: bool,
    /// What happened (e.g. "sent to 10.0.0.5:14561 x5", or why it was refused).
    pub detail: String,
    /// Control state after the command.
    pub control: ControlState,
}

pub struct TelemetryHub {
    cfg: TelemetryCfg,
    state: Mutex<Telemetry>,
    last_vehicle: Mutex<Option<Instant>>,
    control: Mutex<ControlState>,
    seq: AtomicU64,
    cmd_seq: AtomicU64,
    pub operators: AtomicUsize,
    pub tx: broadcast::Sender<Arc<str>>,
    out: Mutex<Option<Arc<UdpSocket>>>,
    pub datagrams_in: AtomicU64,
}

impl TelemetryHub {
    pub fn new(cfg: TelemetryCfg, cam_ids: &[usize]) -> Arc<Self> {
        let (tx, _) = broadcast::channel(256);
        let control = ControlState {
            estop: false,
            speed_limit: cfg.default_speed_limit.clamp(SPEED_MIN, SPEED_MAX),
            mode: "recon".into(),
            ptz: cam_ids.iter().map(|&i| (i, Ptz::default())).collect(),
            updated_ms: crate::video::now_ms(),
            updated_by: "backend start".into(),
        };
        Arc::new(Self {
            cfg,
            state: Mutex::new(Telemetry::default()),
            last_vehicle: Mutex::new(None),
            control: Mutex::new(control),
            seq: AtomicU64::new(0),
            cmd_seq: AtomicU64::new(0),
            operators: AtomicUsize::new(0),
            tx,
            out: Mutex::new(None),
            datagrams_in: AtomicU64::new(0),
        })
    }

    /// "vehicle" (fresh), "stale" (silent > stale_ms) or "none" (never received anything).
    pub fn source(&self) -> &'static str {
        match *self.last_vehicle.lock().unwrap() {
            Some(t) if t.elapsed() < Duration::from_millis(self.cfg.stale_ms) => "vehicle",
            Some(_) => "stale",
            None => "none",
        }
    }

    /// Age of the newest vehicle data, ms (None = never received).
    pub fn age_ms(&self) -> Option<u64> {
        self.last_vehicle.lock().unwrap().map(|t| t.elapsed().as_millis() as u64)
    }

    pub fn telemetry(&self) -> Telemetry {
        self.state.lock().unwrap().clone()
    }

    pub fn control(&self) -> ControlState {
        self.control.lock().unwrap().clone()
    }

    pub fn snapshot_json(&self) -> String {
        let data = self.telemetry();
        json!({
            "type": "telemetry",
            "source": self.source(),
            "age_ms": self.age_ms(),
            "seq": self.seq.fetch_add(1, Ordering::Relaxed),
            "ts_ms": crate::video::now_ms(),
            "data": data,
        })
        .to_string()
    }

    pub fn control_json(&self) -> String {
        json!({"type": "control", "data": self.control()}).to_string()
    }

    /// Apply a vehicle patch (UDP datagram or `POST /api/telemetry`). Returns the keys applied.
    pub fn ingest(&self, patch: &Value) -> Result<usize, String> {
        let mut st = self.state.lock().unwrap();
        match merge(&st, patch) {
            Some((next, n)) => {
                *st = next;
                if n > 0 {
                    *self.last_vehicle.lock().unwrap() = Some(Instant::now());
                    self.datagrams_in.fetch_add(1, Ordering::Relaxed);
                }
                Ok(n)
            }
            None => Err("not a JSON object, or a field has the wrong type".into()),
        }
    }

    /// Vehicle -> backend datagrams.
    pub async fn run_ingest(self: Arc<Self>) -> anyhow::Result<()> {
        let sock = UdpSocket::bind(&self.cfg.udp_bind).await?;
        info!("telemetry ingest on UDP {}", self.cfg.udp_bind);
        let mut buf = vec![0u8; 16384];
        let mut first = true;
        loop {
            let (n, from) = sock.recv_from(&mut buf).await?;
            match serde_json::from_slice::<Value>(&buf[..n]) {
                Ok(patch) => match self.ingest(&patch) {
                    Ok(_) if first => {
                        first = false;
                        info!(%from, "vehicle telemetry: first datagram");
                    }
                    Ok(_) => {}
                    Err(e) => debug!(%from, "telemetry patch rejected: {e}"),
                },
                Err(e) => warn!(%from, "bad telemetry datagram: {e}"),
            }
        }
    }

    /// Fixed-rate push to every console; control state once a second.
    pub async fn run_publisher(self: Arc<Self>) {
        let hz = self.cfg.hz.clamp(1, 60);
        let mut iv = tokio::time::interval(Duration::from_secs_f64(1.0 / hz as f64));
        let mut tick = 0u64;
        let mut was = "none";
        loop {
            iv.tick().await;
            tick += 1;
            let src = self.source();
            if src != was {
                match src {
                    "vehicle" => info!("vehicle telemetry: live"),
                    "stale" => warn!("vehicle telemetry: silent for > {} ms (data frozen)", self.cfg.stale_ms),
                    _ => {}
                }
                was = src;
            }
            let _ = self.tx.send(self.snapshot_json().into());
            if tick % hz as u64 == 0 {
                let _ = self.tx.send(self.control_json().into());
            }
        }
    }

    /// Heartbeat to the vehicle (vehicle-side watchdog): operators connected + current E-STOP / speed.
    pub async fn run_heartbeat(self: Arc<Self>) {
        let Some(addr) = self.cfg.vehicle_cmd_addr.clone() else { return };
        let hz = self.cfg.heartbeat_hz.clamp(1, 50) as f64;
        let mut iv = tokio::time::interval(Duration::from_secs_f64(1.0 / hz));
        loop {
            iv.tick().await;
            let ops = self.operators.load(Ordering::Relaxed);
            let c = self.control();
            let msg = json!({"v":1,"type":"heartbeat","seq":self.cmd_seq.fetch_add(1, Ordering::Relaxed),
                "operators":ops,"estop":c.estop,"speed_limit":c.speed_limit});
            self.send_vehicle(&addr, &msg).await;
        }
    }

    async fn send_vehicle(&self, addr: &str, msg: &Value) {
        let sock = {
            let mut g = self.out.lock().unwrap();
            if g.is_none() {
                if let Ok(s) = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| {
                    s.set_nonblocking(true)?;
                    Ok(s)
                }) {
                    *g = UdpSocket::from_std(s).ok().map(Arc::new);
                }
            }
            g.clone()
        };
        if let Some(s) = sock {
            let _ = s.send_to(msg.to_string().as_bytes(), addr).await;
        }
    }

    /// Apply a console command to the control state and forward it to the vehicle.
    /// `who` = client address, for the log and `updated_by`.
    pub async fn handle_command(&self, cmd: Command, who: &str) -> Ack {
        let name = cmd.name().to_string();
        let mut ok = true;
        let mut detail = String::new();
        // 1) control state
        let wire: Option<Value> = {
            let mut c = self.control.lock().unwrap();
            let before = c.clone();
            let w = match &cmd {
                Command::Estop { estop } => {
                    c.estop = *estop;
                    if *estop {
                        warn!(%who, "E-STOP LATCHED");
                    } else {
                        warn!(%who, "E-STOP released");
                    }
                    Some(json!({"cmd":"estop","estop":estop}))
                }
                Command::Speed { limit, delta } => {
                    let target = match (limit, delta) {
                        (Some(l), _) => Some(*l),
                        (None, Some(d)) => Some(c.speed_limit + d),
                        _ => None,
                    };
                    match target {
                        Some(t) => {
                            c.speed_limit = t.clamp(SPEED_MIN, SPEED_MAX);
                            info!(%who, limit = c.speed_limit, "speed limit");
                            Some(json!({"cmd":"speed","speed_limit":c.speed_limit}))
                        }
                        None => {
                            ok = false;
                            detail = "give \"limit\" (10-100) or \"delta\"".into();
                            None
                        }
                    }
                }
                Command::Ptz { cam, action, step, pan, tilt, zoom } => {
                    let p = c.ptz.entry(*cam).or_default();
                    let s = step.unwrap_or(5.0).abs().clamp(0.1, 90.0);
                    if let Some(a) = action {
                        match a {
                            PtzAction::PanLeft => p.pan -= s,
                            PtzAction::PanRight => p.pan += s,
                            PtzAction::TiltUp => p.tilt += s,
                            PtzAction::TiltDown => p.tilt -= s,
                            PtzAction::ZoomIn => p.zoom *= ZOOM_STEP,
                            PtzAction::ZoomOut => p.zoom /= ZOOM_STEP,
                            PtzAction::Home => *p = Ptz::default(),
                            PtzAction::Stop => {}
                        }
                    }
                    if let Some(v) = pan {
                        p.pan = *v;
                    }
                    if let Some(v) = tilt {
                        p.tilt = *v;
                    }
                    if let Some(v) = zoom {
                        p.zoom = *v;
                    }
                    clamp_ptz(p);
                    let p = *p;
                    Some(json!({"cmd":"ptz","cam":cam,"action":action,"pan":p.pan,"tilt":p.tilt,"zoom":p.zoom}))
                }
                Command::Zoom { cam, zoom, action } => {
                    let p = c.ptz.entry(*cam).or_default();
                    match (zoom, action) {
                        (Some(z), _) => p.zoom = *z,
                        (None, Some(ZoomAction::In)) => p.zoom *= ZOOM_STEP,
                        (None, Some(ZoomAction::Out)) => p.zoom /= ZOOM_STEP,
                        (None, Some(ZoomAction::Reset)) => p.zoom = 1.0,
                        (None, None) => {
                            ok = false;
                            detail = "give \"zoom\" (1-8) or \"action\" (in/out/reset)".into();
                        }
                    }
                    clamp_ptz(p);
                    let z = p.zoom;
                    ok.then(|| json!({"cmd":"zoom","cam":cam,"zoom":z}))
                }
                Command::Mode { mode } => {
                    if matches!(mode.as_str(), "recon" | "patrol") {
                        if c.estop {
                            ok = false;
                            detail = "E-STOP is latched: release it before changing mode".into();
                            None
                        } else {
                            c.mode = mode.clone();
                            info!(%who, mode, "mode");
                            Some(json!({"cmd":"mode","mode":mode}))
                        }
                    } else {
                        ok = false;
                        detail = format!("unknown mode {mode:?} (recon | patrol)");
                        None
                    }
                }
                Command::Logs { .. } | Command::Ping => None,
            };
            if c.estop != before.estop || c.speed_limit != before.speed_limit || c.mode != before.mode || c.ptz != before.ptz {
                c.updated_ms = crate::video::now_ms();
                c.updated_by = who.to_string();
            }
            w
        };
        let _ = self.tx.send(self.control_json().into());

        // 2) forward to the vehicle
        if let Some(mut w) = wire {
            let seq = self.cmd_seq.fetch_add(1, Ordering::Relaxed);
            w["v"] = json!(1);
            w["type"] = json!("command");
            w["seq"] = json!(seq);
            match self.cfg.vehicle_cmd_addr.clone() {
                Some(addr) => {
                    // E-STOP is repeated: UDP has no delivery guarantee and this one must not be lost.
                    let repeats = if matches!(cmd, Command::Estop { .. }) { 5 } else { 1 };
                    for i in 0..repeats {
                        self.send_vehicle(&addr, &w).await;
                        if i + 1 < repeats {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    }
                    detail = format!("sent to vehicle {addr} x{repeats}");
                }
                None => detail = "applied (no vehicle_cmd_addr configured: not forwarded)".into(),
            }
        } else if ok && detail.is_empty() {
            detail = "ok".into();
        }
        Ack { kind: "ack", cmd: name, ok, detail, control: self.control() }
    }
}

fn clamp_ptz(p: &mut Ptz) {
    // pan wraps around (continuous rotation), tilt and zoom are limited
    p.pan = (((p.pan + 180.0).rem_euclid(360.0) - 180.0) * 10.0).round() / 10.0;
    p.tilt = ((p.tilt.clamp(-90.0, 90.0)) * 10.0).round() / 10.0;
    p.zoom = ((p.zoom.clamp(ZOOM_MIN, ZOOM_MAX)) * 100.0).round() / 100.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> Arc<TelemetryHub> {
        TelemetryHub::new(TelemetryCfg::default(), &[0, 1, 2])
    }

    #[test]
    fn merge_partial_keeps_unknown_null() {
        let t = Telemetry::default();
        let (t, n) = merge(&t, &json!({"rf_dbm": -80.0, "batt_main": 55, "bogus": 1})).unwrap();
        assert_eq!(n, 2);
        assert_eq!(t.rf_dbm, Some(-80.0));
        assert_eq!(t.batt_main, Some(55.0));
        assert_eq!(t.lat, None);
    }

    #[tokio::test]
    async fn speed_and_estop_commands() {
        let h = hub();
        let a = h.handle_command(serde_json::from_str(r#"{"cmd":"speed","limit":250}"#).unwrap(), "t").await;
        assert_eq!(a.control.speed_limit, 100);
        let a = h.handle_command(serde_json::from_str(r#"{"cmd":"speed","delta":-30}"#).unwrap(), "t").await;
        assert_eq!(a.control.speed_limit, 70);
        let a = h.handle_command(serde_json::from_str(r#"{"cmd":"estop","estop":true}"#).unwrap(), "t").await;
        assert!(a.control.estop);
        // legacy field name still works
        let a = h.handle_command(serde_json::from_str(r#"{"cmd":"estop","latched":false}"#).unwrap(), "t").await;
        assert!(!a.control.estop);
    }

    #[tokio::test]
    async fn ptz_steps_and_zoom_limits() {
        let h = hub();
        for _ in 0..3 {
            h.handle_command(serde_json::from_str(r#"{"cmd":"ptz","cam":1,"action":"pan_right"}"#).unwrap(), "t").await;
        }
        let a = h.handle_command(serde_json::from_str(r#"{"cmd":"ptz","cam":1,"action":"tilt_down","step":2}"#).unwrap(), "t").await;
        assert_eq!(a.control.ptz[&1], Ptz { pan: 15.0, tilt: -2.0, zoom: 1.0 });
        let a = h.handle_command(serde_json::from_str(r#"{"cmd":"zoom","cam":0,"zoom":20}"#).unwrap(), "t").await;
        assert_eq!(a.control.ptz[&0].zoom, ZOOM_MAX);
        let a = h.handle_command(serde_json::from_str(r#"{"cmd":"zoom","cam":0,"action":"reset"}"#).unwrap(), "t").await;
        assert_eq!(a.control.ptz[&0].zoom, 1.0);
    }

    #[test]
    fn source_none_until_data() {
        let h = hub();
        assert_eq!(h.source(), "none");
        h.ingest(&json!({"lat": 12.9})).unwrap();
        assert_eq!(h.source(), "vehicle");
    }
}
