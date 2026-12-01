//! Global UI state + the handler for events coming from the JS link layer.

use crate::hud::HudState;
use crate::telemetry::Telemetry;
use dioxus::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    ReconObs,
    AutoPatrol,
}
impl Mode {
    pub fn wire(self) -> &'static str {
        match self {
            Mode::ReconObs => "recon",
            Mode::AutoPatrol => "patrol",
        }
    }
    pub fn from_wire(s: &str) -> Option<Mode> {
        match s {
            "recon" => Some(Mode::ReconObs),
            "patrol" => Some(Mode::AutoPatrol),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Mosaic,
    Row,
    Single,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    EoDay,
    IrThermal,
    NvgGreen,
}

/// Which pane is visible on phone-width screens (console page).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Cams,
    Telem,
}

/// Pages of the side rail.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    /// Cameras + telemetry (the C2 console).
    Console,
    /// KAVACH operator HUD: drive with the controller through the USB board (EOD control link).
    Hud,
    /// UGV computer: CPU, memory, temperatures, disks, network.
    System,
    /// Backend logs.
    Logs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    Blue,
    White,
}
impl Theme {
    pub const ALL: [Theme; 4] = [Theme::Dark, Theme::Light, Theme::Blue, Theme::White];
    pub fn key(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::Blue => "blue",
            Theme::White => "white",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Theme::Dark => "Dark (OD green)",
            Theme::Light => "Light (desert)",
            Theme::Blue => "Blue (night navy)",
            Theme::White => "White (blue & white, high contrast)",
        }
    }
    pub fn from_key(k: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|t| t.key() == k)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum CamState {
    /// No stream open.
    #[default]
    Idle,
    Connecting,
    Live,
}

/// Camera hardware state as reported by the backend (USB present, encoder running, frames flowing).
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum HwState {
    /// No backend information.
    #[default]
    Unknown,
    Starting,
    Live,
    Disconnected,
    Error,
}

#[derive(Clone, PartialEq, Default)]
pub struct CamHw {
    pub state: HwState,
    pub detail: String,
    /// Backend name / role for the channel ("CAM 1", "FRONT ZED 2i").
    pub name: String,
    pub role: String,
    pub viewers: u32,
}

impl CamHw {
    /// Camera known to be unusable right now (backend says so).
    pub fn down(&self) -> bool {
        matches!(self.state, HwState::Disconnected | HwState::Error)
    }
}

#[derive(Clone, PartialEq, Default)]
pub struct CamStat {
    pub state: CamState,
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub kbps: u32,
    pub rtt_ms: Option<u32>,
    pub lost: u64,
    pub jb_ms: Option<u32>,
    /// Why there is no video (empty = no problem known).
    pub err: String,
}

/// What the console can honestly say about its link to the backend.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Conn {
    /// First backend discovery still running.
    Starting,
    /// No backend reachable: BACKEND NOT CONNECTED (nothing is ever simulated).
    NoLink,
    /// The backend was connected and dropped: last values are frozen and marked stale.
    Lost,
    Up,
}

/// Backend link as seen by the console.
#[derive(Clone, PartialEq, Default)]
pub struct Link {
    pub up: bool,
    pub base: String,
    /// "vehicle" | "stale" | "none" (what the backend says about the vehicle data)
    pub source: String,
    /// Backend address the operator configured (normalised), "" = auto-detect.
    pub want: String,
    /// Why the backend cannot be reached ("" = no known problem).
    pub err: String,
}

/// Pan / tilt / zoom of one camera, as commanded (backend control state).
#[derive(Clone, Copy, PartialEq, Debug, Deserialize)]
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

/// Operator control state shared by every console (backend `{"type":"control"}`).
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct Control {
    pub estop: bool,
    pub speed_limit: i32,
    pub mode: String,
    #[serde(default)]
    pub ptz: BTreeMap<String, Ptz>,
    #[serde(default)]
    pub updated_ms: u64,
    #[serde(default)]
    pub updated_by: String,
}
impl Default for Control {
    fn default() -> Self {
        Self { estop: false, speed_limit: 50, mode: "recon".into(), ptz: BTreeMap::new(), updated_ms: 0, updated_by: String::new() }
    }
}
impl Control {
    pub fn ptz(&self, cam: usize) -> Ptz {
        self.ptz.get(&cam.to_string()).copied().unwrap_or_default()
    }
}

/// UGV computer health (backend `{"type":"system"}`), only the parts the console shows.
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct SysStatus {
    pub ts_ms: u64,
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub uptime_s: u64,
    pub cpu: SysCpu,
    pub memory: SysMem,
    pub temperatures: Vec<SysTemp>,
    pub max_temp_c: Option<f32>,
    pub disks: Vec<SysDisk>,
    pub network: Vec<SysNet>,
    pub gpu: Option<SysGpu>,
    pub backend: SysProc,
}
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct SysCpu {
    pub model: String,
    pub cores: usize,
    pub usage_pct: f32,
    pub per_core_pct: Vec<f32>,
    pub freq_mhz: u64,
    pub load_1m: f64,
    pub load_5m: f64,
    pub load_15m: f64,
}
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct SysMem {
    pub total_mb: u64,
    pub used_mb: u64,
    pub available_mb: u64,
    pub used_pct: f32,
    pub swap_total_mb: u64,
    pub swap_used_mb: u64,
}
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct SysTemp {
    pub label: String,
    pub temp_c: f32,
    pub critical_c: Option<f32>,
}
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct SysDisk {
    pub mount: String,
    pub fs: String,
    pub total_gb: f64,
    pub used_gb: f64,
    pub used_pct: f32,
}
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct SysNet {
    pub iface: String,
    pub rx_kbps: f64,
    pub tx_kbps: f64,
    pub rx_total_mb: f64,
    pub tx_total_mb: f64,
}
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct SysGpu {
    pub name: String,
    pub usage_pct: Option<f32>,
    pub temp_c: Option<f32>,
    pub mem_used_mb: Option<u64>,
    pub mem_total_mb: Option<u64>,
}
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct SysProc {
    pub pid: u32,
    pub cpu_pct: f32,
    pub memory_mb: u64,
}

/// One backend log line.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct LogLine {
    pub seq: u64,
    pub ts_ms: u64,
    pub level: String,
    pub target: String,
    pub message: String,
}

pub const LOG_KEEP: usize = 3000;
pub const NCAMS: usize = 3;

#[derive(Clone, Copy)]
pub struct AppState {
    pub telem: Signal<Telemetry>,
    /// Ticks at 4 Hz (clock / ages re-render).
    pub tick: Signal<u64>,
    /// Operator E-STOP latch on this console.
    pub estop: Signal<bool>,
    /// Backend control state (`updated_ms` seen when this console latched).
    pub control: Signal<Control>,
    pub estop_seen_ms: Signal<u64>,
    pub mode: Signal<Mode>,
    pub layout: Signal<Layout>,
    pub filter: Signal<Filter>,
    pub hud: Signal<bool>,
    /// Selected camera (pan/tilt/zoom target, phone view).
    pub sel_cam: Signal<usize>,
    /// Camera in the big tile of MAIN+2 (drag a side camera onto it to swap).
    pub main_cam: Signal<usize>,
    pub view: Signal<View>,
    pub page: Signal<Page>,
    pub toast: Signal<Option<String>>,
    pub theme: Signal<Theme>,
    pub link: Signal<Link>,
    pub cams: Signal<[CamStat; NCAMS]>,
    pub hw: Signal<[CamHw; NCAMS]>,
    pub rf_hist: Signal<Vec<f32>>,
    pub system: Signal<Option<SysStatus>>,
    pub logs: Signal<VecDeque<LogLine>>,
    pub settings: Signal<bool>,
    pub backend_url: Signal<String>,
    /// At least one discovery round finished (before that the console is "starting").
    pub probed: Signal<bool>,
    /// A backend delivered data since the last address change.
    pub ever_up: Signal<bool>,
    /// Unix time (s) when the link was lost.
    pub lost_at: Signal<i64>,
    /// Operator HUD (KAVACH control link through the USB board), pushed by the Android app.
    pub kv: Signal<HudState>,
    /// Serial console of the operator HUD is open.
    pub kv_console: Signal<bool>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            telem: Signal::new(Telemetry::default()),
            tick: Signal::new(0),
            estop: Signal::new(false),
            control: Signal::new(Control::default()),
            estop_seen_ms: Signal::new(0),
            mode: Signal::new(Mode::ReconObs),
            layout: Signal::new(Layout::Mosaic),
            filter: Signal::new(Filter::EoDay),
            hud: Signal::new(true),
            sel_cam: Signal::new(0),
            main_cam: Signal::new(0),
            view: Signal::new(View::Cams),
            page: Signal::new(Page::Console),
            toast: Signal::new(None),
            theme: Signal::new(Theme::Dark),
            link: Signal::new(Link::default()),
            cams: Signal::new(Default::default()),
            hw: Signal::new(Default::default()),
            rf_hist: Signal::new(Vec::new()),
            system: Signal::new(None),
            logs: Signal::new(VecDeque::new()),
            settings: Signal::new(false),
            backend_url: Signal::new(String::new()),
            probed: Signal::new(false),
            ever_up: Signal::new(false),
            lost_at: Signal::new(0),
            kv: Signal::new(HudState::default()),
            kv_console: Signal::new(false),
        }
    }

    pub fn conn(&self) -> Conn {
        let link = self.link.read();
        if link.up {
            Conn::Up
        } else if (self.ever_up)() {
            Conn::Lost
        } else if !(self.probed)() {
            Conn::Starting
        } else {
            Conn::NoLink
        }
    }

    /// Commands can reach the backend right now.
    pub fn can_send(&self) -> bool {
        self.conn() == Conn::Up
    }

    /// Seconds since the link was lost (only meaningful in `Conn::Lost`).
    pub fn lost_for(&self) -> i64 {
        (crate::platform::utc_now().timestamp() - (self.lost_at)()).max(0)
    }

    /// A new backend address was chosen: forget the old backend's data.
    pub fn reset_link(&self, want: String) {
        let (mut e, mut l) = (self.ever_up, self.link);
        e.set(false);
        l.set(Link { want, ..Default::default() });
    }

    /// Send a command to the backend over the WebSocket (dropped while no backend is connected).
    pub fn send_cmd(&self, v: Value) {
        let _ = document::eval(&format!("window.c2 && window.c2.cmd({v})"));
    }

    pub fn flash(&self, msg: impl Into<String>) {
        let mut toast = self.toast;
        let msg = msg.into();
        toast.set(Some(msg.clone()));
        spawn(async move {
            crate::platform::sleep_ms(2200).await;
            if toast.peek().as_deref() == Some(msg.as_str()) {
                toast.set(None);
            }
        });
    }

    pub fn set_theme(&self, t: Theme) {
        let mut s = self.theme;
        s.set(t);
        let _ = document::eval(&format!(
            "document.documentElement.dataset.theme='{k}'; window.c2 && window.c2.pref('c2_theme','{k}')",
            k = t.key()
        ));
    }

    // ------------------------------------------------------------------ operator actions

    /// Latch the E-STOP: backend (WebSocket `{"cmd":"estop","estop":true}`) and the HUD control link.
    pub fn engage_estop(&self) {
        let mut e = self.estop;
        if !e() {
            e.set(true);
            let mut seen = self.estop_seen_ms;
            seen.set(self.control.peek().updated_ms);
        }
        self.send_cmd(json!({"cmd":"estop","estop":true}));
        crate::hud::bridge_call("engage()");
    }

    /// Release after the hold-to-release gesture (backend + HUD control link).
    pub fn release_estop(&self) {
        let mut e = self.estop;
        e.set(false);
        self.send_cmd(json!({"cmd":"estop","estop":false}));
        crate::hud::bridge_call("forceRelease()");
    }

    /// Speed limit: absolute (`Some(limit)`) or relative (`None`, `delta`).
    pub fn set_speed(&self, limit: Option<i32>, delta: i32) {
        let cur = self.control.peek().speed_limit;
        let next = limit.unwrap_or(cur + delta).clamp(10, 100);
        let mut c = self.control;
        c.write().speed_limit = next; // optimistic; the backend confirms with a control frame
        self.send_cmd(json!({"cmd":"speed","limit":next}));
        crate::hud::bridge_call(&format!("setLimit({next})"));
    }

    /// Pan / tilt / zoom step on the selected camera.
    pub fn ptz_action(&self, action: &str) {
        let cam = (self.sel_cam)();
        self.send_cmd(json!({"cmd":"ptz","cam":cam,"action":action}));
    }

    // ------------------------------------------------------------------ link-layer events

    /// One message from the JS link layer.
    pub fn on_link_event(&self, v: Value) {
        match v["t"].as_str().unwrap_or("") {
            "prefs" => {
                if let Some(t) = v["theme"].as_str().and_then(Theme::from_key) {
                    let mut s = self.theme;
                    s.set(t);
                    let _ = document::eval(&format!("document.documentElement.dataset.theme='{}'", t.key()));
                }
                if let Some(b) = v["backend"].as_str() {
                    let mut s = self.backend_url;
                    s.set(b.to_string());
                }
            }
            "link" => {
                // NB: never hold a `.read()` guard across a write to the same signal (BorrowMutError).
                let cur = (self.link)();
                let up = v["up"].as_bool().unwrap_or(false);
                let next = Link {
                    up,
                    base: v["base"].as_str().unwrap_or("").to_string(),
                    source: if up { cur.source } else { String::new() },
                    want: v["want"].as_str().unwrap_or("").to_string(),
                    err: v["err"].as_str().unwrap_or("").to_string(),
                };
                let mut l = self.link;
                l.set(next);
                let mut p = self.probed;
                if !p() {
                    p.set(true);
                }
                if up {
                    let mut e = self.ever_up;
                    e.set(true);
                    // a stop latched while the link was down has not reached the vehicle yet
                    if (self.estop)() {
                        self.send_cmd(json!({"cmd":"estop","estop":true}));
                    }
                    if (self.page)() == Page::Logs {
                        self.send_cmd(json!({"cmd":"logs","enabled":true}));
                    }
                } else if cur.up {
                    let mut t = self.lost_at;
                    t.set(crate::platform::utc_now().timestamp());
                }
                if !up {
                    let mut c = self.cams;
                    for s in c.write().iter_mut() {
                        *s = CamStat::default();
                    }
                    let mut h = self.hw;
                    h.set(Default::default());
                }
            }
            "telemetry" => {
                let src = v["source"].as_str().unwrap_or("").to_string();
                let cur = (self.link)();
                if cur.source != src || !cur.up {
                    let mut l = self.link;
                    l.set(Link { up: true, source: src, err: String::new(), ..cur });
                }
                if !(self.ever_up)() {
                    let mut e = self.ever_up;
                    e.set(true);
                }
                match serde_json::from_value::<Telemetry>(v["data"].clone()) {
                    Ok(t) => {
                        // A vehicle-side E-STOP latches the console; only an operator releases it.
                        if t.estop == Some(true) && !(self.estop)() {
                            self.engage_estop();
                        }
                        let mut tel = self.telem;
                        if *tel.peek() != t {
                            tel.set(t);
                        }
                    }
                    Err(e) => dioxus::logger::tracing::warn!("bad telemetry frame: {e}"),
                }
            }
            "control" => match serde_json::from_value::<Control>(v["data"].clone()) {
                Ok(c) => self.apply_control(c),
                Err(e) => dioxus::logger::tracing::warn!("bad control frame: {e}"),
            },
            "system" => {
                if let Ok(st) = serde_json::from_value::<SysStatus>(v["data"].clone()) {
                    let mut s = self.system;
                    s.set(Some(st));
                }
            }
            "log" => {
                if let Ok(l) = serde_json::from_value::<LogLine>(v["entry"].clone()) {
                    self.push_logs(vec![l]);
                }
            }
            "logs_backlog" => {
                if let Ok(ls) = serde_json::from_value::<Vec<LogLine>>(v["entries"].clone()) {
                    self.push_logs(ls);
                }
            }
            "cam" => {
                let id = v["id"].as_u64().unwrap_or(99) as usize;
                if id < NCAMS {
                    let mut c = self.cams;
                    let st = match v["state"].as_str().unwrap_or("") {
                        "live" => CamState::Live,
                        "connecting" => CamState::Connecting,
                        _ => CamState::Idle,
                    };
                    let prev = c.read()[id].clone();
                    let next = CamStat {
                        state: st,
                        w: v["w"].as_u64().map(|x| x as u32).unwrap_or(if st == CamState::Idle { 0 } else { prev.w }),
                        h: v["h"].as_u64().map(|x| x as u32).unwrap_or(if st == CamState::Idle { 0 } else { prev.h }),
                        fps: v["fps"].as_f64().unwrap_or(0.0),
                        kbps: v["kbps"].as_u64().unwrap_or(0) as u32,
                        rtt_ms: v["rtt"].as_u64().map(|x| x as u32),
                        lost: v["lost"].as_u64().unwrap_or(0),
                        jb_ms: v["jb"].as_u64().map(|x| x as u32),
                        err: v["err"].as_str().unwrap_or("").to_string(),
                    };
                    if prev != next {
                        c.write()[id] = next;
                    }
                }
            }
            "cams" => {
                // Every channel not listed by the backend has no camera configured at all.
                let mut next: [CamHw; NCAMS] = std::array::from_fn(|i| CamHw {
                    state: HwState::Disconnected,
                    detail: "no camera configured on the backend".into(),
                    name: format!("CAM {}", i + 1),
                    ..Default::default()
                });
                if let Some(list) = v["cams"].as_array() {
                    for cam in list {
                        let id = cam["id"].as_u64().unwrap_or(99) as usize;
                        if id < NCAMS {
                            next[id] = CamHw {
                                state: match cam["state"].as_str().unwrap_or("") {
                                    "live" => HwState::Live,
                                    "starting" => HwState::Starting,
                                    "disconnected" => HwState::Disconnected,
                                    "error" => HwState::Error,
                                    _ => HwState::Unknown,
                                },
                                detail: cam["detail"].as_str().unwrap_or("").to_string(),
                                name: cam["name"].as_str().unwrap_or("").to_string(),
                                role: cam["role"].as_str().unwrap_or("").to_string(),
                                viewers: cam["viewers"].as_u64().unwrap_or(0) as u32,
                            };
                        }
                    }
                }
                let mut h = self.hw;
                if *h.peek() != next {
                    h.set(next);
                }
            }
            "ack" => {
                if v["ok"].as_bool() == Some(false) {
                    self.flash(v["detail"].as_str().unwrap_or("command refused").to_uppercase());
                }
                if let Ok(c) = serde_json::from_value::<Control>(v["control"].clone()) {
                    self.apply_control(c);
                }
            }
            "hud" => crate::hud::on_push(*self, v),
            _ => {}
        }
    }

    fn apply_control(&self, c: Control) {
        // E-STOP: a latch is never dropped by a stale frame. It is released here only when another
        // operator released it after this console latched (and not by a backend restart).
        let local = (self.estop)();
        if c.estop && !local {
            let mut e = self.estop;
            e.set(true);
            let mut seen = self.estop_seen_ms;
            seen.set(c.updated_ms);
            crate::hud::bridge_call("engage()");
        } else if !c.estop && local && c.updated_ms > (self.estop_seen_ms)() && c.updated_by != "backend start" {
            let mut e = self.estop;
            e.set(false);
            crate::hud::bridge_call("forceRelease()");
            self.flash(format!("E-STOP RELEASED BY {}", c.updated_by.to_uppercase()));
        }
        if let Some(m) = Mode::from_wire(&c.mode) {
            if (self.mode)() != m {
                let mut s = self.mode;
                s.set(m);
            }
        }
        // keep the HUD control link's speed limit in step with the backend
        let hud_limit = self.kv.peek().ctl.speed_limit;
        if self.kv.peek().available && hud_limit != c.speed_limit {
            crate::hud::bridge_call(&format!("setLimit({})", c.speed_limit));
        }
        let mut s = self.control;
        if *s.peek() != c {
            s.set(c);
        }
    }

    fn push_logs(&self, ls: Vec<LogLine>) {
        let mut logs = self.logs;
        let mut w = logs.write();
        let last = w.back().map(|l| l.seq).unwrap_or(0);
        if ls.iter().all(|l| l.seq > last) {
            w.extend(ls); // live lines: in order, newer than everything held
        } else {
            // backlog overlapping what is held: merge by sequence number
            let mut all: Vec<LogLine> = w.drain(..).chain(ls).collect();
            all.sort_by_key(|l| l.seq);
            all.dedup_by_key(|l| l.seq);
            w.extend(all);
        }
        while w.len() > LOG_KEEP {
            w.pop_front();
        }
    }
}
