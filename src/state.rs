//! Global UI state + the handler for events coming from the JS link layer.

use crate::telemetry::Telemetry;
use dioxus::prelude::*;
use serde_json::{json, Value};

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

/// Which pane is visible on phone-width screens.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Cams,
    Telem,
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
    /// No backend / no stream: placeholder scene.
    #[default]
    Sim,
    Connecting,
    Live,
}

/// Camera hardware state as reported by the backend (USB present, encoder running, frames flowing).
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum HwState {
    /// No backend information (no backend / old backend).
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

/// Backend link as seen by the console.
#[derive(Clone, PartialEq, Default)]
pub struct Link {
    pub up: bool,
    pub base: String,
    /// "vehicle" | "sim" | "stale" (what the backend says it is serving)
    pub source: String,
    /// Backend address the operator configured (normalised), "" = auto-detect.
    pub want: String,
    /// Why the configured backend cannot be reached ("" = no known problem).
    pub err: String,
}

#[derive(Clone, Copy)]
pub struct AppState {
    pub telem: Signal<Telemetry>,
    pub estop: Signal<bool>,
    pub mode: Signal<Mode>,
    pub layout: Signal<Layout>,
    pub filter: Signal<Filter>,
    pub hud: Signal<bool>,
    pub sel_cam: Signal<usize>,
    pub view: Signal<View>,
    pub toast: Signal<Option<String>>,
    pub theme: Signal<Theme>,
    pub link: Signal<Link>,
    pub cams: Signal<[CamStat; 3]>,
    pub hw: Signal<[CamHw; 3]>,
    pub rf_hist: Signal<Vec<f32>>,
    pub settings: Signal<bool>,
    pub backend_url: Signal<String>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            telem: Signal::new(Telemetry::default()),
            estop: Signal::new(false),
            mode: Signal::new(Mode::ReconObs),
            layout: Signal::new(Layout::Mosaic),
            filter: Signal::new(Filter::EoDay),
            hud: Signal::new(true),
            sel_cam: Signal::new(0),
            view: Signal::new(View::Cams),
            toast: Signal::new(None),
            theme: Signal::new(Theme::Dark),
            link: Signal::new(Link::default()),
            cams: Signal::new(Default::default()),
            hw: Signal::new(Default::default()),
            rf_hist: Signal::new(Vec::new()),
            settings: Signal::new(false),
            backend_url: Signal::new(String::new()),
        }
    }

    /// Send a command to the backend (ignored while no backend is connected).
    pub fn send_cmd(&self, v: Value) {
        let _ = document::eval(&format!("window.c2 && window.c2.cmd({v})"));
    }

    pub fn set_theme(&self, t: Theme) {
        let mut s = self.theme;
        s.set(t);
        let _ = document::eval(&format!(
            "document.documentElement.dataset.theme='{k}'; window.c2 && window.c2.pref('c2_theme','{k}')",
            k = t.key()
        ));
    }

    pub fn ptz(&self, f: fn(&mut Telemetry)) {
        if (self.estop)() {
            return;
        }
        let mut t = self.telem;
        f(&mut t.write());
        let x = t.read().clone();
        self.send_cmd(json!({"cmd":"ptz","az":x.mast_az,"el":x.mast_el,"zoom":x.zoom}));
    }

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
                match serde_json::from_value::<Telemetry>(v["data"].clone()) {
                    Ok(mut t) => {
                        let mut tel = self.telem;
                        let tick = tel.read().tick;
                        t.tick = tick + 1;
                        // A vehicle-side E-STOP can latch the console; only the operator releases it.
                        if t.estop && !(self.estop)() {
                            let mut e = self.estop;
                            e.set(true);
                        }
                        tel.set(t);
                    }
                    Err(e) => dioxus::logger::tracing::warn!("bad telemetry frame: {e}"),
                }
            }
            "cam" => {
                let id = v["id"].as_u64().unwrap_or(99) as usize;
                if id < 3 {
                    let mut c = self.cams;
                    let st = match v["state"].as_str().unwrap_or("") {
                        "live" => CamState::Live,
                        "connecting" => CamState::Connecting,
                        _ => CamState::Sim,
                    };
                    let prev = c.read()[id].clone();
                    let next = CamStat {
                        state: st,
                        w: v["w"].as_u64().map(|x| x as u32).unwrap_or(if st == CamState::Sim { 0 } else { prev.w }),
                        h: v["h"].as_u64().map(|x| x as u32).unwrap_or(if st == CamState::Sim { 0 } else { prev.h }),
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
                let mut next: [CamHw; 3] = std::array::from_fn(|_| CamHw {
                    state: HwState::Disconnected,
                    detail: "no camera configured on the backend".into(),
                });
                if let Some(list) = v["cams"].as_array() {
                    for cam in list {
                        let id = cam["id"].as_u64().unwrap_or(99) as usize;
                        if id < 3 {
                            next[id] = CamHw {
                                state: match cam["state"].as_str().unwrap_or("") {
                                    "live" => HwState::Live,
                                    "starting" => HwState::Starting,
                                    "disconnected" => HwState::Disconnected,
                                    "error" => HwState::Error,
                                    _ => HwState::Unknown,
                                },
                                detail: cam["detail"].as_str().unwrap_or("").to_string(),
                            };
                        }
                    }
                }
                let mut h = self.hw;
                if *h.read() != next {
                    h.set(next);
                }
            }
            "ack" => {
                // command acknowledged by the backend (detail says where it was forwarded)
                if let Some(d) = v["detail"].as_str() {
                    dioxus::logger::tracing::info!("ack {}: {d}", v["cmd"].as_str().unwrap_or("?"));
                }
            }
            _ => {}
        }
    }
}
