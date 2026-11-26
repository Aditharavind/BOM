//! Telemetry + command link.
//!
//!   vehicle --UDP JSON (full or partial)--> [ingest/merge] --> state --WS JSON @ hz--> UI
//!   UI --WS command--> [commands] --UDP JSON--> vehicle        (+ heartbeat while an operator is connected)
//!
//! If the vehicle is silent for `stale_ms` the built-in simulator drives the state
//! (clearly flagged `"source":"sim"` so nobody mistakes it for real data).

use crate::config::TelemetryCfg;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::broadcast;
use tracing::{debug, info, warn};

/// The vehicle state shown on the console. Field names are the wire format - keep them in sync
/// with the UI (`src/telemetry.rs` in the UI crate). Every field is optional on the wire.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Telemetry {
    pub lat: f64,
    pub lon: f64,
    pub fix: String,
    pub sats: u8,
    pub rf_dbm: f64,
    pub data_mbps: f64,
    pub pitch: f64,
    pub roll: f64,
    pub yaw: f64,
    pub core_temp: f64,
    pub drive_temp: f64,
    pub uptime_s: u64,
    pub total_s: u64,
    pub batt_main: f64,
    pub batt_gcs: f64,
    pub speed_kmh: f64,
    pub mast_az: f64,
    pub mast_el: f64,
    pub zoom: f64,
    pub lrf_m: f64,
    pub estop: bool,
    pub mode: String,
}

impl Default for Telemetry {
    fn default() -> Self {
        Self {
            lat: 12.9718,
            lon: 77.5947,
            fix: "NAVIC + RTK FIX".into(),
            sats: 14,
            rf_dbm: -72.0,
            data_mbps: 8.4,
            pitch: 2.3,
            roll: -0.9,
            yaw: 50.0,
            core_temp: 42.8,
            drive_temp: 46.1,
            uptime_s: 2 * 3600 + 15 * 60 + 41,
            total_s: 17 * 3600 + 26 * 60 + 8,
            batt_main: 87.0,
            batt_gcs: 92.0,
            speed_kmh: 4.2,
            mast_az: 14.0,
            mast_el: -6.0,
            zoom: 4.0,
            lrf_m: 142.0,
            estop: false,
            mode: "recon".into(),
        }
    }
}

fn noise(seed: u64) -> f64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    ((x % 20001) as f64 / 10000.0) - 1.0
}

impl Telemetry {
    /// Simulated vehicle (used only while the real one is silent).
    fn simulate(&mut self, tick: u64, dt_s: f64) {
        let t = tick as f64 * dt_s;
        let n = |k: u64| noise(tick.wrapping_mul(31).wrapping_add(k));
        self.lat = 12.9718 + 0.000_01 * n(1) + 0.000_000_2 * t;
        self.lon = 77.5947 + 0.000_01 * n(2) + 0.000_000_3 * t;
        self.rf_dbm = -72.0 + 4.0 * (t / 9.0).sin() + 1.5 * n(3);
        self.data_mbps = (8.4 + 1.1 * (t / 6.0).sin() + 0.3 * n(4)).max(0.1);
        self.pitch = 2.3 + 0.6 * (t / 3.0).sin() + 0.1 * n(5);
        self.roll = -0.9 + 0.5 * (t / 4.0).cos() + 0.1 * n(6);
        self.yaw = (50.0 + 2.0 * (t / 7.0).sin() + 0.2 * n(7)).rem_euclid(360.0);
        self.core_temp = 42.8 + 0.7 * (t / 20.0).sin();
        self.drive_temp = 46.1 + 0.9 * (t / 17.0).sin();
        self.speed_kmh = if self.estop { 0.0 } else { (4.2 + 0.5 * (t / 5.0).sin()).max(0.0) };
        self.lrf_m = (142.0 + 2.0 * (t / 5.0).sin()).round();
        self.batt_main = (self.batt_main - 0.0002).max(0.0);
        self.uptime_s += (tick % (1.0 / dt_s) as u64 == 0) as u64;
        self.total_s += (tick % (1.0 / dt_s) as u64 == 0) as u64;
    }
}

/// Merge a (possibly partial) JSON object into the state. Unknown keys are ignored.
fn merge(state: &Telemetry, patch: &Value) -> Option<Telemetry> {
    let mut v = serde_json::to_value(state).ok()?;
    let (vo, po) = (v.as_object_mut()?, patch.as_object()?);
    for (k, val) in po {
        if vo.contains_key(k) {
            vo.insert(k.clone(), val.clone());
        }
    }
    serde_json::from_value(v).ok()
}

/// Commands the UI may send. Kept deliberately small and explicit.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Latch / release emergency stop.
    Estop { latched: bool },
    /// Absolute mast targets (deg, deg, x).
    Ptz { az: f64, el: f64, zoom: f64 },
    Mode { mode: String },
    Snapshot,
    Waypoint,
    MarkTarget,
}

pub struct TelemetryHub {
    cfg: TelemetryCfg,
    state: Mutex<Telemetry>,
    last_vehicle: Mutex<Option<Instant>>,
    seq: AtomicU64,
    cmd_seq: AtomicU64,
    pub operators: AtomicUsize,
    pub tx: broadcast::Sender<Arc<str>>,
    out: Mutex<Option<Arc<UdpSocket>>>,
    pub datagrams_in: AtomicU64,
}

impl TelemetryHub {
    pub fn new(cfg: TelemetryCfg) -> Arc<Self> {
        let (tx, _) = broadcast::channel(64);
        Arc::new(Self {
            cfg,
            state: Mutex::new(Telemetry::default()),
            last_vehicle: Mutex::new(None),
            seq: AtomicU64::new(0),
            cmd_seq: AtomicU64::new(0),
            operators: AtomicUsize::new(0),
            tx,
            out: Mutex::new(None),
            datagrams_in: AtomicU64::new(0),
        })
    }

    pub fn source(&self) -> &'static str {
        let lv = *self.last_vehicle.lock().unwrap();
        match lv {
            Some(t) if t.elapsed() < Duration::from_millis(self.cfg.stale_ms) => "vehicle",
            _ if self.cfg.simulate => "sim",
            _ => "stale",
        }
    }

    pub fn snapshot_json(&self) -> String {
        let data = self.state.lock().unwrap().clone();
        json!({
            "type": "telemetry",
            "source": self.source(),
            "seq": self.seq.fetch_add(1, Ordering::Relaxed),
            "ts_ms": crate::video::now_ms(),
            "data": data,
        })
        .to_string()
    }

    /// Vehicle -> backend datagrams.
    pub async fn run_ingest(self: Arc<Self>) -> anyhow::Result<()> {
        let sock = UdpSocket::bind(&self.cfg.udp_bind).await?;
        info!("telemetry ingest on UDP {}", self.cfg.udp_bind);
        let mut buf = vec![0u8; 8192];
        loop {
            let (n, from) = sock.recv_from(&mut buf).await?;
            let patch: Value = match serde_json::from_slice(&buf[..n]) {
                Ok(v) => v,
                Err(e) => {
                    warn!(%from, "bad telemetry datagram: {e}");
                    continue;
                }
            };
            let mut st = self.state.lock().unwrap();
            if let Some(next) = merge(&st, &patch) {
                *st = next;
                *self.last_vehicle.lock().unwrap() = Some(Instant::now());
                self.datagrams_in.fetch_add(1, Ordering::Relaxed);
            } else {
                debug!(%from, "telemetry patch rejected");
            }
        }
    }

    /// Fixed-rate push to every UI + simulator when the vehicle is silent.
    pub async fn run_publisher(self: Arc<Self>) {
        let hz = self.cfg.hz.clamp(1, 60) as f64;
        let mut iv = tokio::time::interval(Duration::from_secs_f64(1.0 / hz));
        let mut tick = 0u64;
        loop {
            iv.tick().await;
            tick += 1;
            if self.cfg.simulate && self.source() != "vehicle" {
                self.state.lock().unwrap().simulate(tick, 1.0 / hz);
            }
            let _ = self.tx.send(self.snapshot_json().into());
        }
    }

    /// Heartbeat to the vehicle while any operator console is connected (vehicle-side watchdog).
    pub async fn run_heartbeat(self: Arc<Self>) {
        let Some(addr) = self.cfg.vehicle_cmd_addr.clone() else { return };
        let hz = self.cfg.heartbeat_hz.clamp(1, 50) as f64;
        let mut iv = tokio::time::interval(Duration::from_secs_f64(1.0 / hz));
        loop {
            iv.tick().await;
            let ops = self.operators.load(Ordering::Relaxed);
            let msg = json!({"v":1,"type":"heartbeat","seq":self.cmd_seq.fetch_add(1, Ordering::Relaxed),"operators":ops});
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

    /// Apply + forward a UI command. Returns a short human-readable result.
    pub async fn handle_command(&self, cmd: Command) -> String {
        let vehicle_live = self.source() == "vehicle";
        let seq = self.cmd_seq.fetch_add(1, Ordering::Relaxed);
        let mut wire = serde_json::to_value(match &cmd {
            Command::Estop { latched } => json!({"cmd":"estop","latched":latched}),
            Command::Ptz { az, el, zoom } => json!({"cmd":"ptz","az":az,"el":el,"zoom":zoom}),
            Command::Mode { mode } => json!({"cmd":"mode","mode":mode}),
            Command::Snapshot => json!({"cmd":"snapshot"}),
            Command::Waypoint => json!({"cmd":"waypoint"}),
            Command::MarkTarget => json!({"cmd":"mark_target"}),
        })
        .unwrap();
        wire["v"] = json!(1);
        wire["type"] = json!("command");
        wire["seq"] = json!(seq);

        // Local effect (the vehicle's own telemetry overrides this as soon as it reports back).
        {
            let mut st = self.state.lock().unwrap();
            match &cmd {
                Command::Estop { latched } => st.estop = *latched,
                Command::Ptz { az, el, zoom } if !vehicle_live => {
                    st.mast_az = *az;
                    st.mast_el = *el;
                    st.zoom = *zoom;
                }
                Command::Mode { mode } if !vehicle_live => st.mode = mode.clone(),
                _ => {}
            }
        }

        let Some(addr) = self.cfg.vehicle_cmd_addr.clone() else {
            return "no vehicle_cmd_addr configured (command applied to console state only)".into();
        };
        // E-STOP is repeated: UDP has no delivery guarantee and this one must not be lost.
        let repeats = if matches!(cmd, Command::Estop { .. }) { 5 } else { 1 };
        for i in 0..repeats {
            self.send_vehicle(&addr, &wire).await;
            if i + 1 < repeats {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        format!("sent to {addr} x{repeats}")
    }
}
