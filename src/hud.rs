//! KAVACH operator HUD (integrated from github.com/TheIshanJain/EOD_v1, "KAVACH Control v4").
//!
//!   DualSense --BT--> tablet (KAVACH app) --USB serial `$CTL` 20 Hz--> Board A (transmitter) --LoRa--> Board B (receiver)
//!                                        └--USB serial (direct)-------------------------------------> Board B (receiver)
//!
//! The control engine (USB serial link, controller input, `$CTL` / `$TLM` protocol, E-stop hold,
//! speed limit, lights/AUX relays, commands, standby) runs natively in the Android app
//! (android/MainActivity.kt, same logic as EOD_v1's ControlEngine). It pushes its state here
//! ~10x a second (`window.__kvPush` -> `{"t":"hud",…}`) and this module draws the HUD and calls
//! the engine back through `window.KavachHud`.
//!
//! The E-STOP and the speed limit are shared with the C2 console: engaging either one stops the
//! robot through BOTH paths (backend WebSocket and the radio control link).

use crate::platform::{ist_now, sleep_ms};
use crate::AppState;
use dioxus::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

// ================================================================================================
// state pushed by the Android engine

#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct HudState {
    /// The KAVACH Android app (engine + USB + controller) is present.
    pub available: bool,
    pub link: HudLink,
    /// "UNKNOWN" | "TX" | "RX"
    pub role: String,
    pub tlm: Option<HudTlm>,
    pub ctl: HudCtl,
    pub pad: HudPad,
    pub settings: HudSettings,
    pub tablet_battery: Option<i32>,
    pub foreground: bool,
    /// Bumped when the controller's "open console" button is pressed.
    pub open_console: u64,
    #[serde(skip)]
    pub toasts: Vec<HudToast>,
}

#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct HudLink {
    /// NO_DEVICE | NEED_PERMISSION | CONNECTING | CONNECTED | ERROR
    pub status: String,
    pub label: String,
    pub device: String,
    pub detail: String,
}
impl HudLink {
    pub fn connected(&self) -> bool {
        self.status == "CONNECTED"
    }
}

/// One `$TLM` line, normalised for both roles (EOD `Telemetry`).
#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct HudTlm {
    /// Younger than 1.5 s.
    pub fresh: bool,
    /// Fresh and the receiver part is valid.
    pub rx_fresh: bool,
    pub age_ms: u64,
    pub link: bool,
    pub rssi: Option<i32>,
    pub remote_rssi: Option<i32>,
    pub ab_ms: Option<f32>,
    pub ba_ms: Option<f32>,
    pub air_idx: Option<i32>,
    pub pwr_dbm: Option<i32>,
    pub loss_pct: Option<i32>,
    pub crc_err: Option<i64>,
    pub host_ok: bool,
    pub tx_estop: bool,
    pub cfg_state: i32,
    pub rx_valid: bool,
    pub soc: Option<i32>,
    pub batt_mv: Option<i32>,
    pub temp_c: Option<f32>,
    pub rx_estop: bool,
    pub rx_emergency: bool,
    pub rx_override: bool,
    pub rx_comm: bool,
    pub rx_recenter: bool,
    pub relay_bits: i32,
    pub wheel_l: i32,
    pub wheel_r: i32,
    pub drive_speed: i32,
    pub usb_source: bool,
    pub standby: bool,
    pub unlock_pct: i32,
    pub standby_in_s: Option<i32>,
}
impl HudTlm {
    pub fn relay_on(&self, i: usize) -> bool {
        (self.relay_bits >> i) & 1 == 1
    }
}

#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct HudCtl {
    pub operator_estop: bool,
    /// OPERATOR (controller / HUD screen) | CONSOLE | AUTO (start-up / board connect)
    pub estop_reason: String,
    pub release_progress: f32,
    pub relays: Vec<bool>,
    pub speed_limit: i32,
    pub stick_x: i32,
    pub stick_y: i32,
    pub throttle: i32,
    pub brake: i32,
    pub cam_pan: i32,
    pub cam_tilt: i32,
    pub drive_enabled: bool,
    pub capture: Option<Action>,
    pub capture_label: String,
    pub identity: String,
}

#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct HudPad {
    pub connected: bool,
    pub name: String,
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    pub l2: f32,
    pub r2: f32,
    pub pressed: Vec<String>,
    pub battery_pct: Option<i32>,
}

/// A controller action (EOD `ButtonAction`).
#[derive(Clone, PartialEq, Eq, Debug, Deserialize, Default, PartialOrd, Ord)]
#[serde(default)]
pub struct Action {
    #[serde(rename = "type")]
    pub kind: String,
    pub index: i32,
}
impl Action {
    pub fn new(kind: &str, index: i32) -> Self {
        Self { kind: kind.into(), index }
    }
}

#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HudSettings {
    pub mapping: BTreeMap<String, Action>,
    pub relay_names: Vec<String>,
    pub commands: Vec<CommandSlot>,
    pub deadzone: f32,
    pub trigger_deadzone: f32,
    pub default_speed_limit: i32,
    pub speed_step: i32,
    pub start_engaged: bool,
    pub release_hold_ms: i32,
    pub rumble_on_estop: bool,
    pub haptic_buttons: bool,
    pub baud_rate: i32,
}
impl Default for HudSettings {
    fn default() -> Self {
        Self {
            mapping: BTreeMap::new(),
            relay_names: vec!["Headlights".into(), "Strobe".into(), "AUX 1".into(), "AUX 2".into()],
            commands: vec![],
            deadzone: 0.15,
            trigger_deadzone: 0.05,
            default_speed_limit: 50,
            speed_step: 10,
            start_engaged: true,
            release_hold_ms: 2000,
            rumble_on_estop: true,
            haptic_buttons: true,
            baud_rate: 115200,
        }
    }
}
impl HudSettings {
    /// Controller buttons assigned to an action, in button order.
    pub fn buttons_for(&self, a: &Action) -> Vec<&'static Btn> {
        BUTTONS.iter().filter(|b| self.mapping.get(b.id) == Some(a)).collect()
    }
    pub fn relay_name(&self, i: usize) -> String {
        self.relay_names.get(i).cloned().unwrap_or_else(|| format!("Relay {}", i + 1))
    }
}

#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct CommandSlot {
    pub label: String,
    pub text: String,
}
impl CommandSlot {
    pub fn usable(&self) -> bool {
        !self.label.trim().is_empty() && !self.text.is_empty()
    }
}

#[derive(Clone, PartialEq, Debug, Deserialize, Default)]
#[serde(default)]
pub struct HudToast {
    pub id: u64,
    pub text: String,
    /// INFO | OK | WARN | ERROR
    pub level: String,
}

/// DualSense buttons (EOD `ControllerButton`): id, label, glyph, assignable.
pub struct Btn {
    pub id: &'static str,
    pub label: &'static str,
    pub glyph: &'static str,
    pub assignable: bool,
}
pub const BUTTONS: &[Btn] = &[
    Btn { id: "CROSS", label: "Cross", glyph: "\u{2715}", assignable: true },
    Btn { id: "CIRCLE", label: "Circle", glyph: "\u{25CB}", assignable: true },
    Btn { id: "SQUARE", label: "Square", glyph: "\u{25A1}", assignable: true },
    Btn { id: "TRIANGLE", label: "Triangle", glyph: "\u{25B3}", assignable: true },
    Btn { id: "L1", label: "L1", glyph: "L1", assignable: true },
    Btn { id: "R1", label: "R1", glyph: "R1", assignable: true },
    Btn { id: "L2", label: "L2 (brake / reverse)", glyph: "L2", assignable: false },
    Btn { id: "R2", label: "R2 (throttle)", glyph: "R2", assignable: false },
    Btn { id: "L3", label: "L3 (stick click)", glyph: "L3", assignable: true },
    Btn { id: "R3", label: "R3 (stick click)", glyph: "R3", assignable: true },
    Btn { id: "DPAD_UP", label: "D-pad up", glyph: "\u{25B2}", assignable: true },
    Btn { id: "DPAD_DOWN", label: "D-pad down", glyph: "\u{25BC}", assignable: true },
    Btn { id: "DPAD_LEFT", label: "D-pad left", glyph: "\u{25C0}", assignable: true },
    Btn { id: "DPAD_RIGHT", label: "D-pad right", glyph: "\u{25B6}", assignable: true },
    Btn { id: "CREATE", label: "Create", glyph: "\u{29C9}", assignable: true },
    Btn { id: "OPTIONS", label: "Options", glyph: "\u{2630}", assignable: true },
    Btn { id: "PS", label: "PS button", glyph: "PS", assignable: true },
];

pub const RELAYS: usize = 4;
pub const AIR_LABELS: [&str; 8] = ["0.3", "1.2", "2.4", "4.8", "9.6", "19.2", "38.4", "62.5"];
pub const POWER_DBM: [i32; 4] = [33, 30, 27, 24];

pub fn air_label(idx: Option<i32>) -> String {
    idx.and_then(|i| AIR_LABELS.get(i as usize)).map(|l| format!("{l} kbps")).unwrap_or_else(|| "\u{2014}".into())
}

fn rssi_level(r: Option<i32>) -> usize {
    match r {
        None => 0,
        Some(r) if r > -80 => 4,
        Some(r) if r > -95 => 3,
        Some(r) if r > -105 => 2,
        Some(r) if r > -115 => 1,
        _ => 0,
    }
}

fn gear_name(s: i32) -> &'static str {
    match s {
        s if s > 0 => "FORWARD",
        s if s < 0 => "REVERSE",
        _ => "STOPPED",
    }
}

pub fn action_label(a: Option<&Action>, s: &HudSettings) -> String {
    let Some(a) = a else { return "Not assigned".into() };
    match a.kind.as_str() {
        "ESTOP" => "E-STOP (press = engage, hold = release)".into(),
        "RELAY_TOGGLE" => format!("Toggle {}", s.relay_name(a.index as usize)),
        "RELAY_MOMENTARY" => format!("{} while held", s.relay_name(a.index as usize)),
        "COMMAND" => match s.commands.get(a.index as usize) {
            Some(c) if c.usable() => format!("Command: {}", c.label),
            _ => format!("Command slot {} (empty)", a.index + 1),
        },
        "SPEED_UP" => "Speed limit +".into(),
        "SPEED_DOWN" => "Speed limit \u{2212}".into(),
        "ALL_RELAYS_OFF" => "All relays off".into(),
        "OPEN_CONSOLE" => "Open debug console".into(),
        _ => "Not assigned".into(),
    }
}

fn all_actions(s: &HudSettings) -> Vec<(Option<Action>, String)> {
    let mut v: Vec<(Option<Action>, String)> = vec![(None, "Not assigned".into())];
    let mut push = |a: Action| {
        let l = action_label(Some(&a), s);
        v.push((Some(a), l));
    };
    push(Action::new("ESTOP", 0));
    for i in 0..RELAYS as i32 {
        push(Action::new("RELAY_TOGGLE", i));
    }
    for i in 0..RELAYS as i32 {
        push(Action::new("RELAY_MOMENTARY", i));
    }
    for i in 0..s.commands.len().max(6) as i32 {
        push(Action::new("COMMAND", i));
    }
    push(Action::new("SPEED_UP", 0));
    push(Action::new("SPEED_DOWN", 0));
    push(Action::new("ALL_RELAYS_OFF", 0));
    push(Action::new("OPEN_CONSOLE", 0));
    v
}

// ================================================================================================
// bridge to the Android engine

/// Call `window.KavachHud.<call>` (no-op outside the KAVACH Android app).
pub fn bridge_call(call: &str) {
    let _ = document::eval(&format!("try {{ window.KavachHud && window.KavachHud.{call}; }} catch (e) {{ console.warn(e); }}"));
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// State pushed by the engine (`{"t":"hud",…}` from the link layer).
pub fn on_push(app: AppState, v: Value) {
    let Ok(mut next) = serde_json::from_value::<HudState>(v.clone()) else {
        dioxus::logger::tracing::warn!("bad HUD frame");
        return;
    };
    let mut kv = app.kv;
    let prev = kv.peek().clone();
    next.toasts = prev.toasts.clone();
    // new toasts: show ~2.6 s, at most 3
    if let Some(list) = v["toasts"].as_array() {
        for t in list {
            if let Ok(t) = serde_json::from_value::<HudToast>(t.clone()) {
                let id = t.id;
                next.toasts.push(t);
                spawn(async move {
                    sleep_ms(2800).await;
                    kv.write().toasts.retain(|x| x.id != id);
                });
            }
        }
        while next.toasts.len() > 3 {
            next.toasts.remove(0);
        }
    }

    // ---- shared E-STOP + speed limit with the console / backend ----
    if next.available {
        let hud_on = next.ctl.operator_estop;
        if hud_on && !prev.ctl.operator_estop && next.ctl.estop_reason == "OPERATOR" && !(app.estop)() {
            // engaged by the operator on the controller / HUD screen: stop through the backend too.
            // (The HUD's own start-up / board-connect E-stop stays on the radio link: otherwise every
            // app start would stop the vehicle for every operator.)
            app.engage_estop();
        } else if !hud_on && prev.ctl.operator_estop && (app.estop)() {
            // released on the HUD with the hold gesture
            app.release_estop();
        }
        let lim = next.ctl.speed_limit;
        if lim != prev.ctl.speed_limit && prev.available && lim != app.control.peek().speed_limit && (10..=100).contains(&lim) {
            app.send_cmd(json!({"cmd":"speed","limit":lim}));
        }
    }
    // controller "open console" button: show the HUD page with the serial console
    if next.open_console != prev.open_console && prev.available {
        let mut p = app.page;
        p.set(crate::Page::Hud);
        let mut c = app.kv_console;
        c.set(true);
    }
    if *kv.peek() != next {
        kv.set(next);
    }
}

// ================================================================================================
// page

#[derive(Clone, Copy, PartialEq)]
enum Sub {
    Hud,
    Settings,
}

#[component]
pub fn HudPage() -> Element {
    let s = use_context::<AppState>();
    let mut sub = use_signal(|| Sub::Hud);
    let console_open = s.kv_console;
    let mut d = s.kv.read().clone();
    if !d.available {
        // no engine (browser): mirror the shared state so the HUD never contradicts the console
        d.ctl.speed_limit = s.control.read().speed_limit;
        d.ctl.operator_estop = (s.estop)();
    }

    rsx! {
        section { class: "kv-page",
            match sub() {
                Sub::Settings => rsx! { HudSettingsView { on_back: move |_| sub.set(Sub::Hud) } },
                Sub::Hud => rsx! {
                    TopBar { d: d.clone(), on_settings: move |_| sub.set(Sub::Settings), console_open }
                    div { class: "kv-body",
                        Banners { d: d.clone() }
                        div { class: "kv-grid",
                            DrivePanel { d: d.clone() }
                            div { class: "kv-mid",
                                BatteryPanel { d: d.clone() }
                                EstopPanel { d: d.clone() }
                            }
                            ControlsPanel { d: d.clone() }
                        }
                        BottomBar { d: d.clone() }
                        StandbyOverlay { d: d.clone() }
                        HudEstopOverlay { d: d.clone() }
                    }
                },
            }
            CaptureDialog { d: d.clone() }
            if console_open() {
                SerialConsole { open: console_open }
            }
            div { class: "kv-toasts",
                for t in d.toasts.iter() {
                    div { key: "{t.id}", class: "kv-toast {t.level.to_lowercase()}", "{t.text}" }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ top bar

#[component]
fn TopBar(d: HudState, on_settings: EventHandler<()>, console_open: Signal<bool>) -> Element {
    let mut console_open = console_open;
    let tl = d.tlm.clone();
    let lora = d.link.connected() && d.role == "TX" && tl.is_some();
    let up = d.role == "RX" || tl.as_ref().map(|t| t.fresh && t.link).unwrap_or(false);
    let (badge, badge_cls) = match () {
        _ if !d.available => ("NO APP", "dim"),
        _ if !d.link.connected() => ("NOT CONNECTED", "dim"),
        _ if d.role == "TX" => ("TRANSMITTER", "ok"),
        _ if d.role == "RX" => ("RECEIVER", "acc"),
        _ => ("IDENTIFYING\u{2026}", "warn"),
    };
    rsx! {
        div { class: "kv-top",
            div { class: "kv-brand",
                b { "KAVACH" }
                span { "UGV OPERATOR HUD" }
            }
            if lora {
                if let Some(t) = tl {
                    div { class: "kv-radio",
                        HudChip { text: if up { "LORA LINK" } else { "LORA DOWN" }, tone: if up { "ok" } else { "crit" } }
                        RssiBars { level: if up { rssi_level(t.rssi) } else { 0 }, tone: if up { "ok" } else { "crit" } }
                        span { class: "mono", {t.rssi.map(|r| format!("{r} dBm")).unwrap_or("-- dBm".into())} }
                        span { class: "mono", {t.ab_ms.map(|a| format!("\u{2197} {a:.0} ms")).unwrap_or("\u{2197} -- ms".into())} }
                        span { class: if t.loss_pct.unwrap_or(0) > 20 { "mono warn" } else { "mono dim" }, "loss {t.loss_pct.unwrap_or(0)}%" }
                    }
                }
            }
            div { class: "kv-top-r",
                button { class: "kv-act", disabled: !d.available, onclick: move |_| console_open.set(true), "CONSOLE" }
                button { class: "kv-act", onclick: move |_| on_settings.call(()), "SETTINGS" }
                button {
                    class: "kv-role {badge_cls}",
                    title: "Tap to ask the board to identify itself",
                    disabled: !d.available,
                    onclick: move |_| bridge_call("identify()"),
                    span { class: "k", "CONNECTED TO" }
                    b { "{badge}" }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ banners

#[component]
fn Banners(d: HudState) -> Element {
    let mut items: Vec<(String, &'static str, bool)> = vec![];
    if !d.available {
        items.push((
            "Operator HUD runs in the KAVACH Android app: plug the transmitter or receiver board into the tablet (USB-C OTG) and pair the DualSense".into(),
            "crit",
            false,
        ));
    } else {
        match () {
            _ if d.link.status == "NEED_PERMISSION" => items.push((format!("Allow USB access for {} (tap to ask again)", d.link.device), "warn", true)),
            _ if !d.link.connected() => items.push(("No board connected \u{2014} plug the Nucleo into the tablet (USB-C OTG)".into(), "crit", true)),
            _ if d.role == "UNKNOWN" => items.push(("Board connected, waiting for it to identify (needs KAVACH firmware v4)".into(), "warn", false)),
            _ => {}
        }
        let tl = d.tlm.clone().unwrap_or_default();
        let has_tl = d.tlm.is_some();
        if d.link.connected() && d.role == "TX" {
            let lora_up = has_tl && tl.fresh && tl.link;
            if !lora_up {
                items.push(("LoRa link down: the receiver is not answering".into(), "crit", false));
            } else if !tl.rx_fresh {
                items.push(("No telemetry from the receiver".into(), "warn", false));
            }
        }
        if !d.pad.connected {
            items.push(("Controller disconnected: brakes applied, driving disabled. Pair the DualSense in Bluetooth settings".into(), "crit", false));
        }
        if d.role == "RX" && d.link.connected() {
            items.push(("Tablet on the RECEIVER: direct USB control (takes priority over the transmitter)".into(), "acc", false));
        }
        if has_tl && tl.rx_fresh && tl.rx_recenter && !d.ctl.operator_estop {
            items.push(("Release R2 to re-arm drive".into(), "warn", false));
        }
        if has_tl && tl.rx_fresh && !tl.standby {
            if let Some(left) = tl.standby_in_s.filter(|l| (1..=60).contains(l)) {
                items.push((format!("Standby in {left} s: move any control to keep the robot ready"), "warn", false));
            }
        }
        if has_tl && tl.fresh && d.role == "TX" && tl.cfg_state != 0 {
            items.push(("Radio switching air rate\u{2026}".into(), "acc", false));
        }
    }
    rsx! {
        div { class: "kv-banners",
            for (text , tone , actionable) in items {
                div {
                    class: "kv-banner {tone}",
                    role: if actionable { "button" } else { "status" },
                    onclick: move |_| if actionable { bridge_call("retryUsb()") },
                    i { class: "kv-warn-ico" }
                    span { "{text}" }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ panels

#[component]
fn Panel(title: String, #[props(default = "")] accent: &'static str, trailing: Option<Element>, children: Element) -> Element {
    rsx! {
        div { class: "kv-panel {accent}",
            div { class: "kv-panel-h",
                i {}
                span { class: "t", "{title}" }
                if let Some(t) = trailing { {t} }
            }
            div { class: "kv-panel-b", {children} }
        }
    }
}

#[component]
fn HudChip(#[props(into)] text: String, #[props(into)] tone: String, #[props(default)] filled: bool) -> Element {
    rsx! { span { class: if filled { "kv-chip {tone} filled" } else { "kv-chip {tone}" }, "{text}" } }
}

#[component]
fn Glyph(g: &'static str, #[props(into, default = "acc".to_string())] tone: String) -> Element {
    rsx! { span { class: "kv-glyph {tone}", "{g}" } }
}

#[component]
fn RssiBars(level: usize, #[props(into)] tone: String) -> Element {
    rsx! {
        span { class: "kv-rssi {tone}",
            for i in 0..4usize {
                i { class: if i < level { "on" } else { "" }, style: "height:{(i + 1) * 4}px" }
            }
        }
    }
}

#[component]
fn DrivePanel(d: HudState) -> Element {
    let c = d.ctl.clone();
    let tl = d.tlm.clone().filter(|t| t.rx_fresh);
    let spd = tl.as_ref().map(|t| t.drive_speed);
    let down_g = d.settings.buttons_for(&Action::new("SPEED_DOWN", 0)).first().map(|b| b.glyph);
    let up_g = d.settings.buttons_for(&Action::new("SPEED_UP", 0)).first().map(|b| b.glyph);
    rsx! {
        Panel {
            title: "Drive",
            trailing: rsx! { HudChip { text: if c.drive_enabled { "ARMED" } else { "SAFE" }, tone: if c.drive_enabled { "ok" } else { "dim" }, filled: c.drive_enabled } },
            div { class: "kv-drive",
                StickPad { x: c.stick_x, y: c.stick_y, enabled: c.drive_enabled, tone: "pri", label: "DIRECTION \u{00B7} L-STICK" }
                div { class: "kv-speed",
                    span { class: "k", "SPEED" }
                    b { class: "big", {spd.map(|s| format!("{}%", s.abs())).unwrap_or("--".into())} }
                    span { class: match spd { None => "g dim", Some(s) if s < 0 => "g warn", _ => "g" }, {spd.map(gear_name).unwrap_or("NO DATA")} }
                    div { class: "kv-campad",
                        StickPad { x: c.cam_pan, y: c.cam_tilt, enabled: c.drive_enabled, tone: "acc" }
                    }
                    span { class: "k sm", "CAMERA \u{00B7} R-STICK" }
                }
            }
            LevelBar { label: "R2 THR", value: c.throttle, tone: "ok" }
            LevelBar { label: "L2 BRK", value: if c.drive_enabled { c.brake } else { 0 }, tone: "crit" }
            if let Some(t) = tl.clone() {
                SignedBar { label: "WHEEL L", value: t.wheel_l }
                SignedBar { label: "WHEEL R", value: t.wheel_r }
            }
            div { class: "kv-limit",
                SmallKey { text: "\u{2212}", glyph: down_g, action: Action::new("SPEED_DOWN", 0), enabled: d.available }
                div { class: "kv-limit-m",
                    div { class: "kv-limit-h", span { "SPEED LIMIT" } b { "{c.speed_limit}%" } }
                    SpeedBar { value: tl.as_ref().map(|t| t.drive_speed.abs()).unwrap_or(0), limit: c.speed_limit }
                }
                SmallKey { text: "+", glyph: up_g, action: Action::new("SPEED_UP", 0), enabled: d.available }
            }
        }
    }
}

/// Press = one step, hold = keeps stepping until released (same as R1 / L1).
#[component]
fn SmallKey(text: &'static str, glyph: Option<&'static str>, action: Action, enabled: bool) -> Element {
    let a1 = action.clone();
    let a2 = action.clone();
    let a3 = action.clone();
    rsx! {
        button {
            class: "kv-key",
            disabled: !enabled,
            onpointerdown: move |_| bridge_call(&format!("perform({},{},true)", js_str(&a1.kind), a1.index)),
            onpointerup: move |_| bridge_call(&format!("perform({},{},false)", js_str(&a2.kind), a2.index)),
            onpointerleave: move |_| bridge_call(&format!("perform({},{},false)", js_str(&a3.kind), a3.index)),
            oncontextmenu: move |e| e.prevent_default(),
            b { "{text}" }
            if let Some(g) = glyph { Glyph { g } }
        }
    }
}

#[component]
fn BatteryPanel(d: HudState) -> Element {
    let tl = d.tlm.clone();
    let fresh = tl.as_ref().map(|t| t.fresh).unwrap_or(false);
    let soc = tl.as_ref().filter(|_| fresh).and_then(|t| t.soc);
    let mv = tl.as_ref().filter(|_| fresh).and_then(|t| t.batt_mv);
    let temp = tl.as_ref().filter(|_| fresh).and_then(|t| t.temp_c);
    let stale = tl.as_ref().map(|t| !t.rx_fresh).unwrap_or(false);
    rsx! {
        Panel { title: "Receiver battery", accent: "acc",
            BatteryRing { soc, mv, temp, stale }
        }
    }
}

#[component]
fn EstopPanel(d: HudState) -> Element {
    let tl = d.tlm.clone();
    let tx_engaged = d.ctl.operator_estop || (d.role == "TX" && tl.as_ref().map(|t| t.fresh && t.tx_estop).unwrap_or(false));
    let rx_state = tl.as_ref().filter(|t| t.rx_fresh).map(|t| t.rx_estop || t.rx_emergency);
    let glyph = d.settings.buttons_for(&Action::new("ESTOP", 0)).first().map(|b| b.glyph);
    rsx! {
        Panel {
            title: "Emergency stop",
            accent: "crit",
            trailing: rsx! { if let Some(g) = glyph { Glyph { g, tone: "crit" } } },
            EstopRow { name: "TRANSMITTER / OPERATOR", engaged: Some(tx_engaged) }
            EstopRow { name: "RECEIVER", engaged: rx_state }
            EstopButton { d: d.clone(), tall: false }
        }
    }
}

#[component]
fn EstopRow(name: &'static str, engaged: Option<bool>) -> Element {
    rsx! {
        div { class: "kv-erow",
            span { "{name}" }
            match engaged {
                None => rsx! { HudChip { text: "UNKNOWN", tone: "dim" } },
                Some(true) => rsx! { HudChip { text: "ENGAGED", tone: "crit", filled: true } },
                Some(false) => rsx! { HudChip { text: "CLEAR", tone: "ok" } },
            }
        }
    }
}

/// Press-to-engage / hold-to-release (hold progress comes from the engine).
#[component]
fn EstopButton(d: HudState, tall: bool) -> Element {
    let s = use_context::<AppState>();
    let engaged = d.ctl.operator_estop || (s.estop)();
    let hold_s = d.settings.release_hold_ms as f32 / 1000.0;
    let p = (d.ctl.release_progress.clamp(0.0, 1.0) * 100.0) as i32;
    let hold_ms = d.settings.release_hold_ms;
    rsx! {
        button {
            class: format!("kv-estop{}{}", if engaged { " engaged" } else { "" }, if tall { " tall" } else { "" }),
            style: "--kv-hold:{hold_ms}ms",
            // Engage here. The hold-to-release touch is handled in c2_link.js (no round trip through
            // this UI): it starts the engine's hold at once and animates the fill locally.
            onpointerdown: move |_| {
                if !engaged {
                    s.engage_estop();
                }
            },
            oncontextmenu: move |e| e.prevent_default(),
            if engaged {
                // width = the engine's progress (controller hold); a touch hold animates it in CSS
                i { class: "kv-estop-fill", style: "width:{p}%" }
            }
            b { if engaged { "HOLD TO RELEASE" } else { "E-STOP" } }
            span {
                if engaged {
                    if d.available { "keep pressed {hold_s:.1} s" } else { "release on the HUD needs the KAVACH app; use the banner above" }
                } else {
                    "tap to stop the robot"
                }
            }
        }
    }
}

#[component]
fn ControlsPanel(d: HudState) -> Element {
    let tl = d.tlm.clone().filter(|t| t.rx_fresh);
    let mut long_target = use_signal(|| None::<(Action, String)>);
    let slots: Vec<(usize, CommandSlot)> = d.settings.commands.iter().cloned().enumerate().filter(|(_, c)| c.usable()).collect();
    let off_g: Vec<&'static str> = d.settings.buttons_for(&Action::new("ALL_RELAYS_OFF", 0)).iter().map(|b| b.glyph).collect();
    let _ = &mut long_target;
    rsx! {
        Panel {
            title: "Lights, AUX & commands",
            trailing: rsx! { span { class: "kv-hint", "long-press = assign button" } },
            div { class: "kv-tiles",
                for i in 0..RELAYS {
                    {
                        let toggle = Action::new("RELAY_TOGGLE", i as i32);
                        let momentary = Action::new("RELAY_MOMENTARY", i as i32);
                        let mut glyphs: Vec<&'static str> = d.settings.buttons_for(&toggle).iter().map(|b| b.glyph).collect();
                        glyphs.extend(d.settings.buttons_for(&momentary).iter().map(|b| b.glyph));
                        let commanded = d.ctl.relays.get(i).copied().unwrap_or(false);
                        let actual = tl.as_ref().map(|t| t.relay_on(i));
                        let on = actual.unwrap_or(commanded);
                        let mut sub = (if on { "ON" } else { "OFF" }).to_string();
                        match actual {
                            Some(a) if a != commanded => sub.push_str(" \u{00B7} robot override"),
                            None => sub.push_str(" \u{00B7} robot ?"),
                            _ => {}
                        }
                        let name = d.settings.relay_name(i);
                        let label = format!("Toggle {name}");
                        rsx! {
                            ActionTile {
                                key: "r{i}",
                                title: name,
                                subtitle: sub,
                                on,
                                glyphs,
                                tone: if i == 1 { "warn" } else { "pri" },
                                enabled: d.available,
                                tap: toggle.clone(),
                                tap_down_up: true,
                                assign: (toggle, label),
                            }
                        }
                    }
                }
            }
            span { class: "kv-sub", "COMMANDS" }
            if slots.is_empty() {
                span { class: "kv-hint", "No commands yet: add them in Settings \u{2192} Lights & commands" }
            }
            div { class: "kv-tiles",
                for (idx , slot) in slots {
                    {
                        let a = Action::new("COMMAND", idx as i32);
                        let glyphs: Vec<&'static str> = d.settings.buttons_for(&a).iter().map(|b| b.glyph).collect();
                        let label = format!("Command \u{201C}{}\u{201D}", slot.label);
                        rsx! {
                            ActionTile {
                                key: "c{idx}",
                                title: slot.label.clone(),
                                subtitle: format!("\u{203A} {}", slot.text),
                                on: false,
                                glyphs,
                                tone: "acc",
                                enabled: d.available,
                                tap: a.clone(),
                                tap_down_up: false,
                                assign: (a, label),
                            }
                        }
                    }
                }
            }
            ActionTile {
                title: "All off".to_string(),
                subtitle: "lights and AUX OFF".to_string(),
                on: false,
                glyphs: off_g,
                tone: "warn",
                enabled: d.available,
                tap: Action::new("ALL_RELAYS_OFF", 0),
                tap_down_up: false,
                assign: (Action::new("ALL_RELAYS_OFF", 0), "All relays off".to_string()),
            }
        }
    }
}

/// Tap = trigger, long-press (0.55 s) = assign a controller button.
#[component]
fn ActionTile(
    title: String,
    subtitle: String,
    on: bool,
    glyphs: Vec<&'static str>,
    #[props(into)] tone: String,
    enabled: bool,
    tap: Action,
    /// Send press + release (toggles) instead of a press only (commands).
    tap_down_up: bool,
    assign: (Action, String),
) -> Element {
    let mut gen = use_signal(|| 0u32);
    let mut long_fired = use_signal(|| false);
    let (assign_a, assign_l) = assign.clone();
    let tap2 = tap.clone();
    rsx! {
        button {
            class: format!("kv-tile {tone}{}", if on { " on" } else { "" }),
            disabled: !enabled,
            onpointerdown: move |_| {
                let g = gen() + 1;
                gen.set(g);
                long_fired.set(false);
                let (a, l) = (assign_a.clone(), assign_l.clone());
                spawn(async move {
                    sleep_ms(550).await;
                    if gen() == g {
                        long_fired.set(true);
                        bridge_call(&format!("beginCapture({},{},{})", js_str(&a.kind), a.index, js_str(&l)));
                    }
                });
            },
            onpointerup: move |_| {
                gen.set(gen() + 1);
                if !long_fired() {
                    let a = tap2.clone();
                    bridge_call(&format!("perform({},{},true)", js_str(&a.kind), a.index));
                    if tap_down_up {
                        bridge_call(&format!("perform({},{},false)", js_str(&a.kind), a.index));
                    }
                }
            },
            onpointerleave: move |_| gen.set(gen() + 1),
            oncontextmenu: move |e| e.prevent_default(),
            div { class: "kv-tile-h",
                i { class: "led" }
                b { "{title}" }
                for g in glyphs.iter().take(2) {
                    Glyph { g: *g }
                }
            }
            span { class: "kv-tile-s", "{subtitle}" }
        }
    }
}

// ------------------------------------------------------------------ widgets

#[component]
fn StickPad(x: i32, y: i32, enabled: bool, #[props(into)] tone: String, #[props(default)] label: Option<&'static str>) -> Element {
    let (vx, vy) = (x as f64 / 100.0, -(y as f64) / 100.0);
    let r = 40.0;
    let (dx, dy) = (vx * r, vy * r);
    let arrow = if enabled && (x != 0 || y != 0) {
        let len = (vx * vx + vy * vy).sqrt().max(1e-6);
        let (ux, uy) = (vx / len, vy / len);
        let tip = (ux * (r + 7.0), uy * (r + 7.0));
        let base = (ux * (r - 3.0), uy * (r - 3.0));
        let perp = (-uy * 5.0, ux * 5.0);
        Some(format!("M{:.1} {:.1} L{:.1} {:.1} L{:.1} {:.1} Z", tip.0, tip.1, base.0 + perp.0, base.1 + perp.1, base.0 - perp.0, base.1 - perp.1))
    } else {
        None
    };
    rsx! {
        div { class: "kv-stick {tone}", "data-on": "{enabled}",
            svg { "viewBox": "-52 -52 104 104",
                circle { r: "{r}", class: "ring" }
                circle { r: "{r / 2.0}", class: "ring2" }
                path { d: "M-40 0H40M0 -40V40", class: "axis" }
                path { d: "M-28.3 -28.3L28.3 28.3M-28.3 28.3L28.3 -28.3", class: "diag" }
                if let Some(a) = arrow { path { d: "{a}", class: "arrow" } }
                line { x1: "0", y1: "0", x2: "{dx:.1}", y2: "{dy:.1}", class: "vec" }
                circle { cx: "{dx:.1}", cy: "{dy:.1}", r: "9", class: "halo" }
                circle { cx: "{dx:.1}", cy: "{dy:.1}", r: "4.5", class: "dot" }
            }
            if let Some(l) = label { span { class: "kv-stick-l", "{l}" } }
        }
    }
}

#[component]
fn LevelBar(label: &'static str, value: i32, #[props(into)] tone: String) -> Element {
    let v = value.clamp(0, 100);
    rsx! {
        div { class: "kv-bar",
            span { class: "l", "{label}" }
            div { class: "track", i { class: "fill {tone}", style: "width:{v}%" } }
            span { class: "n", "{v:>3}%" }
        }
    }
}

#[component]
fn SignedBar(label: &'static str, value: i32) -> Element {
    let v = value.clamp(-100, 100);
    let w = v.abs() as f32 / 2.0;
    let style = if v >= 0 { format!("left:50%;width:{w}%") } else { format!("left:{}%;width:{w}%", 50.0 - w) };
    rsx! {
        div { class: "kv-bar",
            span { class: "l", "{label}" }
            div { class: "track signed", i { class: if v >= 0 { "fill pri" } else { "fill warn" }, style: "{style}" } b { class: "mid" } }
            span { class: "n", "{v:+}%" }
        }
    }
}

#[component]
fn SpeedBar(value: i32, limit: i32) -> Element {
    rsx! {
        div { class: "kv-segs",
            for i in 1..=10i32 {
                {
                    let pct = i * 10;
                    let cls = if value >= pct - 5 && value > 0 {
                        if pct > 80 { "seg hot" } else { "seg fill" }
                    } else if pct <= limit {
                        "seg lim"
                    } else {
                        "seg"
                    };
                    rsx! { i { key: "{i}", class: "{cls}" } }
                }
            }
        }
    }
}

#[component]
fn BatteryRing(soc: Option<i32>, mv: Option<i32>, temp: Option<f32>, stale: bool) -> Element {
    // 270° arc from 135° (bottom-left) clockwise
    let r = 40.0f64;
    let arc = |frac: f64| -> String {
        let a0 = 135f64.to_radians();
        let a1 = (135.0 + 270.0 * frac.clamp(0.0, 1.0)).to_radians();
        let (x0, y0) = (r * a0.cos(), r * a0.sin());
        let (x1, y1) = (r * a1.cos(), r * a1.sin());
        let large = if 270.0 * frac > 180.0 { 1 } else { 0 };
        format!("M{x0:.2} {y0:.2} A{r} {r} 0 {large} 1 {x1:.2} {y1:.2}")
    };
    let tone = match soc {
        None => "dim",
        _ if stale => "dim",
        Some(s) if s > 50 => "ok",
        Some(s) if s > 20 => "warn",
        _ => "crit",
    };
    let ticks: Vec<String> = (0..=10)
        .map(|i| {
            let a = (135.0 + 27.0 * i as f64).to_radians();
            format!("M{:.1} {:.1}L{:.1} {:.1}", (r + 4.0) * a.cos(), (r + 4.0) * a.sin(), (r + 9.0) * a.cos(), (r + 9.0) * a.sin())
        })
        .collect();
    rsx! {
        div { class: "kv-ring {tone}",
            svg { "viewBox": "-54 -54 108 108",
                path { d: "{arc(1.0)}", class: "bg" }
                if let Some(s) = soc { path { d: "{arc(s as f64 / 100.0)}", class: "fg" } }
                for t in ticks { path { d: "{t}", class: "tick" } }
            }
            div { class: "kv-ring-t",
                b { {soc.map(|s| format!("{s}%")).unwrap_or("--".into())} }
                span { {mv.map(|m| format!("{:.1} V", m as f32 / 1000.0)).unwrap_or("-- V".into())} }
                if let Some(t) = temp { span { class: "dim", "{t:.1} \u{00B0}C" } }
                if stale { span { class: "stale", "STALE" } }
            }
        }
    }
}

// ------------------------------------------------------------------ bottom bar

#[component]
fn BottomBar(d: HudState) -> Element {
    let clock = ist_now().format("%H:%M:%S").to_string();
    let tl = d.tlm.clone().filter(|t| t.fresh);
    let usb = if d.link.connected() { d.link.device.chars().take(22).collect::<String>() } else if d.available { d.link.label.clone() } else { "\u{2014}".into() };
    rsx! {
        div { class: "kv-bottom",
            Stat { k: "USB", v: usb, tone: if d.link.connected() { "" } else { "warn" } }
            if let Some(t) = tl {
                Stat { k: "AIR", v: format!("{} \u{00B7} {} dBm", air_label(t.air_idx), t.pwr_dbm.map(|p| p.to_string()).unwrap_or("--".into())) }
                if d.role == "TX" {
                    Stat { k: "A\u{2192}B", v: t.ab_ms.map(|a| format!("{a:.1} ms")).unwrap_or("--".into()) }
                    Stat { k: "B\u{2192}A", v: t.ba_ms.map(|a| format!("{a:.1} ms")).unwrap_or("--".into()) }
                    Stat { k: "RSSI B", v: t.remote_rssi.map(|a| format!("{a} dBm")).unwrap_or("--".into()) }
                }
                Stat { k: "CRC", v: t.crc_err.unwrap_or(0).to_string() }
            }
            span { class: "sp" }
            span { class: if d.pad.connected { "pad ok" } else { "pad crit" },
                if d.pad.connected {
                    {format!("{}{}", d.pad.name.chars().take(24).collect::<String>(), d.pad.battery_pct.map(|b| format!("  {b}%")).unwrap_or_default())}
                } else {
                    "no controller"
                }
            }
            Stat { k: "TABLET", v: d.tablet_battery.map(|b| format!("{b}%")).unwrap_or("--".into()) }
            b { class: "clk", "{clock}" }
        }
    }
}

#[component]
fn Stat(k: &'static str, v: String, #[props(into, default)] tone: String) -> Element {
    rsx! { span { class: "kv-stat", span { "{k}" } b { class: "{tone}", "{v}" } } }
}

// ------------------------------------------------------------------ overlays

#[component]
fn HudEstopOverlay(d: HudState) -> Element {
    let tl = d.tlm.clone();
    let mut sources: Vec<(&'static str, &'static str)> = vec![];
    if d.ctl.operator_estop {
        sources.push(match d.ctl.estop_reason.as_str() {
            "AUTO" => ("TRANSMITTER", "Start-up E-stop: engaged when the app starts or a board connects (Settings \u{2192} Safety)"),
            "CONSOLE" => ("TRANSMITTER", "E-STOP from the C2 console"),
            _ => ("TRANSMITTER", "Operator E-stop (controller or screen)"),
        });
    }
    if let Some(t) = &tl {
        if t.fresh && d.role == "TX" && t.tx_estop {
            sources.push(("TRANSMITTER", "Hardware E-stop input on Board A"));
        }
        if t.rx_fresh {
            if t.rx_estop {
                sources.push(("RECEIVER", "On-board E-stop button is pressed"));
            } else if t.rx_emergency && t.rx_override {
                sources.push(("RECEIVER", "Serial override on the receiver (E command)"));
            } else if t.rx_emergency && !d.ctl.operator_estop && !t.usb_source {
                sources.push(("TRANSMITTER", "Emergency flag from the radio transmitter"));
            }
        }
    }
    if sources.is_empty() {
        return rsx! {};
    }
    let rx_held = sources.iter().any(|s| s.0 == "RECEIVER");
    let glyph = d.settings.buttons_for(&Action::new("ESTOP", 0)).first().map(|b| b.label);
    let hold = d.settings.release_hold_ms as f32 / 1000.0;
    rsx! {
        div { class: "kv-overlay",
            div { class: "kv-ov-card crit",
                i { class: "hazard" }
                div { class: "kv-ov-b",
                    i { class: "kv-ov-ico" }
                    b { class: "kv-ov-t crit", "EMERGENCY STOP" }
                    span { class: "kv-ov-s", "ENGAGED \u{00B7} MOTORS DISABLED" }
                    for (w , what) in sources {
                        div { class: "kv-ov-src", HudChip { text: w, tone: "crit", filled: true } span { "{what}" } }
                    }
                    if d.ctl.operator_estop {
                        p { class: "kv-ov-h",
                            {format!("To release: hold {}the button below for {hold:.1} s.", glyph.map(|g| format!("the {g} button or ")).unwrap_or_default())}
                        }
                        EstopButton { d: d.clone(), tall: true }
                    }
                    if rx_held {
                        p { class: "kv-ov-h warn", "Receiver E-stop: release it on the robot. Drive re-arms once R2 is released." }
                    }
                }
                i { class: "hazard" }
            }
        }
    }
}

const UNLOCK_MIN: f64 = 70.0;
const UNLOCK_A0: f64 = 10.0;
const UNLOCK_A1: f64 = 50.0;

fn in_zone(x: i32, y: i32, toward_right: bool) -> bool {
    if y >= 0 {
        return false;
    }
    let mag = ((x * x + y * y) as f64).sqrt();
    if mag < UNLOCK_MIN {
        return false;
    }
    let mut ang = (x as f64).atan2(-(y as f64)).to_degrees();
    if !toward_right {
        ang = -ang;
    }
    (UNLOCK_A0..=UNLOCK_A1).contains(&ang)
}

/// Unlock target: shaded zone (down, tilted 10..50° to one side, ≥70 % deflection) + live stick.
#[component]
fn UnlockTarget(x: i32, y: i32, toward_right: bool, live: bool) -> Element {
    let r = 44.0f64;
    let ok = live && in_zone(x, y, toward_right);
    // zone: angles measured from straight down; screen angle = 90° ∓ a (y down)
    let ring = (r * UNLOCK_MIN / 100.0 + r) / 2.0;
    let w = r - r * UNLOCK_MIN / 100.0;
    let pt = |a: f64| {
        let screen = if toward_right { 90.0 - a } else { 90.0 + a }.to_radians();
        (ring * screen.cos(), ring * screen.sin())
    };
    let (p0, p1) = (pt(UNLOCK_A0), pt(UNLOCK_A1));
    let sweep = if toward_right { 0 } else { 1 };
    let zone = format!("M{:.1} {:.1} A{ring:.1} {ring:.1} 0 0 {sweep} {:.1} {:.1}", p0.0, p0.1, p1.0, p1.1);
    let (dx, dy) = (x as f64 / 100.0 * r, -(y as f64) / 100.0 * r);
    rsx! {
        svg { class: if ok { "kv-unlock ok" } else if live { "kv-unlock" } else { "kv-unlock off" }, "viewBox": "-50 -50 100 100",
            circle { r: "{r}", class: "ring" }
            path { d: "M-44 0H44M0 -44V44", class: "axis" }
            path { d: "{zone}", class: "zone", "stroke-width": "{w:.1}" }
            line { x1: "0", y1: "0", x2: "{dx:.1}", y2: "{dy:.1}", class: "vec" }
            circle { cx: "{dx:.1}", cy: "{dy:.1}", r: "5", class: "dot" }
        }
    }
}

#[component]
fn StandbyOverlay(d: HudState) -> Element {
    let Some(t) = d.tlm.clone().filter(|t| t.rx_fresh && t.standby) else { return rsx! {} };
    let live = d.ctl.drive_enabled;
    let p = t.unlock_pct.clamp(0, 100);
    rsx! {
        div { class: "kv-overlay",
            div { class: "kv-ov-card warn",
                i { class: "hazard warn" }
                div { class: "kv-ov-b",
                    b { class: "kv-ov-t warn", "STANDBY" }
                    span { class: "kv-ov-s", "DRIVE LOCKED AFTER INACTIVITY" }
                    p { class: "kv-ov-h", "To unlock, release R2 / L2 and push BOTH sticks down at the same time, tilted towards each other, and hold for 1 second:" }
                    div { class: "kv-unlock-row",
                        div { UnlockTarget { x: d.ctl.stick_x, y: d.ctl.stick_y, toward_right: true, live } b { "LEFT STICK" } span { "down + slightly right" } }
                        div { UnlockTarget { x: d.ctl.cam_pan, y: d.ctl.cam_tilt, toward_right: false, live } b { "RIGHT STICK" } span { "down + slightly left" } }
                    }
                    div { class: "kv-prog", i { style: "width:{p}%" } }
                    span { class: if live { "mono" } else { "mono crit" },
                        if !live { "Controller not active: connect it and keep this screen in front" } else if p > 0 { "Hold\u{2026} {p} %" } else { "Waiting for both sticks" }
                    }
                }
                i { class: "hazard warn" }
            }
        }
    }
}

/// "Press a controller button" prompt (drawn in the page so controller events keep arriving).
#[component]
fn CaptureDialog(d: HudState) -> Element {
    let Some(target) = d.ctl.capture.clone() else { return rsx! {} };
    let current = d.settings.buttons_for(&target);
    let has = !current.is_empty();
    let t2 = target.clone();
    rsx! {
        div { class: "modal", onclick: move |_| bridge_call("cancelCapture()"),
            div { class: "dialog kv-capture", onclick: move |e| e.stop_propagation(),
                div { class: "dlg-h", span { "ASSIGN A CONTROLLER BUTTON" } }
                div { class: "dlg-b",
                    b { class: "kv-cap-l", "{d.ctl.capture_label}" }
                    p { "Press any button on the controller now\u{2026}" }
                    if has {
                        div { class: "kv-cap-cur", "Currently on: " for b in current { Glyph { g: b.glyph } } }
                    }
                    p { class: "hint", "The pressed button's old action is replaced. The E-STOP button keeps working and can't be captured here." }
                }
                div { class: "dlg-f",
                    if has {
                        button {
                            class: "danger",
                            onclick: move |_| {
                                bridge_call(&format!("clearAssignment({},{})", js_str(&t2.kind), t2.index));
                                bridge_call("cancelCapture()");
                            },
                            "REMOVE ASSIGNMENT"
                        }
                    }
                    button { onclick: move |_| bridge_call("cancelCapture()"), "CANCEL" }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ serial console

#[derive(Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct ConLine {
    id: u64,
    time: String,
    dir: String,
    text: String,
}

#[component]
fn SerialConsole(open: Signal<bool>) -> Element {
    let mut open = open;
    let mut lines = use_signal(Vec::<ConLine>::new);
    let mut hb = use_signal(|| false);
    let mut input = use_signal(String::new);
    let mut paused = use_signal(|| false);
    use_future(move || async move {
        loop {
            if !paused() {
                let js = format!("return window.KavachHud ? window.KavachHud.console({}) : '[]';", hb());
                if let Ok(txt) = document::eval(&js).join::<String>().await {
                    if let Ok(v) = serde_json::from_str::<Vec<ConLine>>(&txt) {
                        if *lines.peek() != v {
                            lines.set(v);
                        }
                    }
                }
                let _ = document::eval("const e=document.getElementById('kv-con-log'); if(e && e.dataset.follow!=='0') e.scrollTop=e.scrollHeight;");
            }
            sleep_ms(500).await;
        }
    });
    let mut send = move || {
        let t = input();
        if !t.is_empty() {
            bridge_call(&format!("sendRaw({})", js_str(&t)));
            input.set(String::new());
        }
    };
    rsx! {
        div { class: "modal", onclick: move |_| open.set(false),
            div { class: "dialog kv-console", onclick: move |e| e.stop_propagation(),
                div { class: "dlg-h",
                    span { "SERIAL CONSOLE" }
                    div { class: "kv-con-tools",
                        button { class: if hb() { "tgl on" } else { "tgl" }, onclick: move |_| hb.set(!hb()), "HEARTBEATS" }
                        button { class: if paused() { "tgl on" } else { "tgl" }, onclick: move |_| paused.set(!paused()), if paused() { "PAUSED" } else { "PAUSE" } }
                        button { class: "tgl", onclick: move |_| bridge_call("clearConsole()"), "CLEAR" }
                        button { class: "x", aria_label: "Close console", onclick: move |_| open.set(false), "\u{00D7}" }
                    }
                }
                div { id: "kv-con-log", class: "kv-con-log",
                    for l in lines() {
                        div { key: "{l.id}", class: "kv-con-l {l.dir.to_lowercase()}",
                            span { class: "ts", "{l.time}" }
                            span { class: "dir", {match l.dir.as_str() { "IN" => "\u{2190}", "OUT" => "\u{2192}", _ => "\u{2022}" }} }
                            span { class: "tx", "{l.text}" }
                        }
                    }
                }
                div { class: "kv-con-in",
                    input {
                        r#type: "text",
                        placeholder: "type a line for the board, e.g. ?  or  $HELLO",
                        value: "{input}",
                        autocomplete: "off",
                        spellcheck: "false",
                        oninput: move |e| input.set(e.value()),
                        onkeydown: move |e: KeyboardEvent| if e.key() == Key::Enter { send() },
                    }
                    button { class: "primary", onclick: move |_| send(), "SEND" }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ settings

const SECTIONS: [&str; 6] = ["Controller", "Drive", "Lights & commands", "Radio", "Safety", "About"];

fn upd(patch: Value) {
    bridge_call(&format!("updateSettings({})", js_str(&patch.to_string())));
}

#[component]
fn HudSettingsView(on_back: EventHandler<()>) -> Element {
    let s = use_context::<AppState>();
    let mut section = use_signal(|| 0usize);
    let d = s.kv.read().clone();
    rsx! {
        div { class: "kv-settings",
            div { class: "kv-set-top",
                button { class: "kv-act", onclick: move |_| on_back.call(()), "\u{2190} BACK TO HUD" }
                b { "HUD SETTINGS" }
                if !d.available { span { class: "crit", "KAVACH app not detected: settings are read-only here" } }
            }
            div { class: "kv-set-body",
                nav { class: "kv-set-nav",
                    for (i , name) in SECTIONS.iter().enumerate() {
                        button { class: if section() == i { "on" } else { "" }, onclick: move |_| section.set(i), "{name}" }
                    }
                }
                div { class: "kv-set-main",
                    match section() {
                        0 => rsx! { ControllerSection { d: d.clone() } },
                        1 => rsx! { DriveSection { d: d.clone() } },
                        2 => rsx! { RelaysSection { d: d.clone() } },
                        3 => rsx! { RadioSection { d: d.clone() } },
                        4 => rsx! { SafetySection { d: d.clone() } },
                        _ => rsx! { AboutSection { d: d.clone() } },
                    }
                }
            }
        }
    }
}

#[component]
fn SetTitle(t: &'static str, #[props(default)] sub: Option<&'static str>) -> Element {
    rsx! { div { class: "kv-set-t", b { "{t}" } if let Some(x) = sub { span { "{x}" } } } }
}

#[component]
fn ControllerSection(d: HudState) -> Element {
    let actions = all_actions(&d.settings);
    let no_estop = !d.settings.mapping.values().any(|a| a.kind == "ESTOP");
    rsx! {
        SetTitle { t: "How to use the controller", sub: "Live view: pressed buttons, triggers and sticks light up. Labels follow your current button assignments." }
        div { class: "kv-card",
            div { class: "kv-guide-wrap", ControllerGuide { d: d.clone() } }
            div { class: "kv-guide-foot mono",
                span { "L {d.pad.lx:+.2} {d.pad.ly:+.2}" }
                span { "R {d.pad.rx:+.2} {d.pad.ry:+.2}" }
                span { "L2 {(d.pad.l2 * 100.0) as i32}%  R2 {(d.pad.r2 * 100.0) as i32}%" }
                if let Some(b) = d.pad.battery_pct { span { class: "dim", "Controller battery: {b}%" } }
            }
        }
        SetTitle { t: "Standby unlock", sub: "After 5 minutes without input the robot locks. Practise the unlock gesture here:" }
        div { class: "kv-card kv-unlock-row",
            {
                let (lx, ly) = scaled(d.pad.lx, d.pad.ly, d.settings.deadzone);
                let (rx, ry) = scaled(d.pad.rx, d.pad.ry, d.settings.deadzone);
                let both = in_zone(lx, ly, true) && in_zone(rx, ry, false);
                rsx! {
                    div { UnlockTarget { x: lx, y: ly, toward_right: true, live: d.pad.connected } b { "LEFT" } span { "down + slightly right" } }
                    div { UnlockTarget { x: rx, y: ry, toward_right: false, live: d.pad.connected } b { "RIGHT" } span { "down + slightly left" } }
                    b { class: if both { "ok" } else { "dim" }, if both { "BOTH IN ZONE \u{2014} hold 1 s on the robot" } else { "not in zone" } }
                }
            }
        }
        SetTitle { t: "Controller buttons", sub: "Pick an action for each button. Tip: on the HUD, long-press any relay or command tile and press a button. Speed limit buttons repeat while held." }
        div { class: "kv-card",
            div { class: "kv-row",
                b { class: if d.pad.connected { "ok" } else { "crit" },
                    if d.pad.connected { "\u{25CF} {d.pad.name}" } else { "\u{25CF} No controller. Pair the DualSense in Android Bluetooth settings" }
                }
                button { class: "kv-act", disabled: !d.available, onclick: move |_| bridge_call("resetMapping()"), "RESET TO DEFAULTS" }
            }
            for b in BUTTONS.iter().filter(|b| b.assignable) {
                {
                    let cur = d.settings.mapping.get(b.id).cloned();
                    let pressed = d.pad.pressed.iter().any(|p| p == b.id);
                    let sel_idx = actions.iter().position(|(a, _)| a.as_ref() == cur.as_ref()).unwrap_or(0);
                    let acts = actions.clone();
                    let id = b.id;
                    rsx! {
                        div { key: "{b.id}", class: "kv-row",
                            Glyph { g: b.glyph, tone: if pressed { "ok" } else { "acc" } }
                            span { class: if pressed { "grow ok" } else { "grow" }, "{b.label}" }
                            select {
                                disabled: !d.available,
                                onchange: move |e| {
                                    if let Ok(i) = e.value().parse::<usize>() {
                                        let (kind, index) = acts.get(i).and_then(|(a, _)| a.clone()).map(|a| (a.kind, a.index)).unwrap_or(("NONE".into(), 0));
                                        bridge_call(&format!("setMapping({},{},{})", js_str(id), js_str(&kind), index));
                                    }
                                },
                                for (i , (_ , label)) in actions.iter().enumerate() {
                                    option { value: "{i}", selected: i == sel_idx, "{label}" }
                                }
                            }
                        }
                    }
                }
            }
            if no_estop {
                b { class: "warn", "No button is assigned to E-STOP. The on-screen button still works." }
            }
        }
        SetTitle { t: "Fixed controls" }
        div { class: "kv-card",
            for (k , v) in [
                ("Left stick", "Direction: the robot follows the stick, diagonals included. Centred = straight ahead"),
                ("R2", "Throttle: speed rises gradually; released = the robot coasts to a stop"),
                ("L2", "Brake. Once stopped, keep holding L2 to reverse"),
                ("Right stick", "Camera pan / tilt (sent to the receiver; gimbal code is a future add-on)"),
            ] {
                div { class: "kv-row", b { class: "acc w110", "{k}" } span { "{v}" } }
            }
        }
    }
}

/// Raw stick (-1..1, y down = +) -> -100..100 (radial deadzone, y up = +), as the engine sends it.
fn scaled(x: f32, y: f32, dz: f32) -> (i32, i32) {
    let mag = (x * x + y * y).sqrt().min(1.0);
    if mag <= dz {
        return (0, 0);
    }
    let k = ((mag - dz) / (1.0 - dz)) / mag;
    (((x * k * 100.0) as i32).clamp(-100, 100), ((-y * k * 100.0) as i32).clamp(-100, 100))
}

// ------------------------------------------------------------------------------------------------
// PS5 DualSense guide (EOD ControllerGuide.kt): a live drawing of the pad with a callout per control.

/// One labelled control: button (None = stick), fixed text, glyph, position on the pad, label row, side.
struct Callout {
    button: Option<&'static str>,
    fixed: Option<&'static str>,
    glyph: &'static str,
    px: f32,
    py: f32,
    ly: f32,
    left: bool,
}
const fn co(button: Option<&'static str>, fixed: Option<&'static str>, glyph: &'static str, px: f32, py: f32, ly: f32, left: bool) -> Callout {
    Callout { button, fixed, glyph, px, py, ly, left }
}
const CALLOUTS: &[Callout] = &[
    co(Some("L2"), Some("Brake \u{00B7} hold at standstill = reverse"), "L2", 300.0, 81.0, 60.0, true),
    co(Some("L1"), None, "L1", 300.0, 103.0, 95.0, true),
    co(Some("CREATE"), None, "\u{29C9}", 430.0, 136.0, 130.0, true),
    co(Some("DPAD_UP"), None, "\u{25B2}", 330.0, 176.0, 165.0, true),
    co(Some("DPAD_LEFT"), None, "\u{25C0}", 306.0, 200.0, 200.0, true),
    co(Some("DPAD_DOWN"), None, "\u{25BC}", 330.0, 224.0, 235.0, true),
    co(Some("DPAD_RIGHT"), None, "\u{25B6}", 354.0, 200.0, 270.0, true),
    co(None, Some("Direction \u{00B7} diagonals = arcs"), "L-stick", 420.0, 270.0, 305.0, true),
    co(Some("L3"), None, "L3", 420.0, 300.0, 340.0, true),
    co(Some("R2"), Some("Throttle \u{00B7} release = coast"), "R2", 700.0, 81.0, 60.0, false),
    co(Some("R1"), None, "R1", 700.0, 103.0, 95.0, false),
    co(Some("OPTIONS"), None, "\u{2630}", 570.0, 136.0, 130.0, false),
    co(Some("TRIANGLE"), None, "\u{25B3}", 670.0, 168.0, 165.0, false),
    co(Some("CIRCLE"), None, "\u{25CB}", 702.0, 200.0, 200.0, false),
    co(Some("CROSS"), None, "\u{2715}", 670.0, 232.0, 235.0, false),
    co(Some("SQUARE"), None, "\u{25A1}", 638.0, 200.0, 270.0, false),
    co(None, Some("Camera pan / tilt (future)"), "R-stick", 580.0, 270.0, 305.0, false),
    co(Some("R3"), None, "R3", 580.0, 300.0, 340.0, false),
];

const PAD_BODY: &str = "M360 112 L640 112 C700 112 740 140 755 200 C775 280 800 380 770 430 C745 465 690 455 670 410 \
    C650 360 610 338 560 338 L440 338 C390 338 350 360 330 410 C310 455 255 465 230 430 C200 380 225 280 245 200 \
    C260 140 300 112 360 112 Z";

#[component]
fn ControllerGuide(d: HudState) -> Element {
    let pressed = |id: &str| d.pad.pressed.iter().any(|p| p == id);
    let on = |id: &str| if pressed(id) { "ctl on" } else { "ctl" };
    let pad = d.pad.clone();
    let lvl = |v: f32| format!("{:.1}", 100.0 * v.clamp(0.0, 1.0));
    rsx! {
        svg { class: "kv-guide", "viewBox": "-200 40 1400 430", "preserveAspectRatio": "xMidYMid meet",
            path { class: "body", d: PAD_BODY }
            // shoulders: triggers (fill = analog level) and bumpers
            rect { class: "ctl", x: "300", y: "70", width: "100", height: "22", rx: "6" }
            rect { class: "lvl", x: "300", y: "70", width: lvl(pad.l2), height: "22", rx: "6" }
            rect { class: on("L1"), x: "295", y: "96", width: "110", height: "14", rx: "6" }
            rect { class: "ctl", x: "600", y: "70", width: "100", height: "22", rx: "6" }
            rect { class: "lvl", x: "600", y: "70", width: lvl(pad.r2), height: "22", rx: "6" }
            rect { class: on("R1"), x: "595", y: "96", width: "110", height: "14", rx: "6" }
            // touchpad, create / options, PS
            rect { class: "pad-touch", x: "450", y: "122", width: "100", height: "72", rx: "10" }
            rect { class: on("CREATE"), x: "424", y: "125", width: "12", height: "22", rx: "6" }
            rect { class: on("OPTIONS"), x: "564", y: "125", width: "12", height: "22", rx: "6" }
            circle { class: on("PS"), cx: "500", cy: "250", r: "10" }
            // D-pad
            for (id , ox , oy) in [("DPAD_UP", 0.0, -24.0), ("DPAD_DOWN", 0.0, 24.0), ("DPAD_LEFT", -24.0, 0.0), ("DPAD_RIGHT", 24.0, 0.0)] {
                rect { key: "{id}", class: on(id), x: "{330.0 + ox - 11.0}", y: "{200.0 + oy - 11.0}", width: "22", height: "22", rx: "4" }
            }
            // face buttons
            for (id , glyph , cx , cy) in [("TRIANGLE", "\u{25B3}", 670.0, 168.0), ("CIRCLE", "\u{25CB}", 702.0, 200.0), ("CROSS", "\u{2715}", 670.0, 232.0), ("SQUARE", "\u{25A1}", 638.0, 200.0)] {
                g { key: "{id}",
                    circle { class: on(id), cx: "{cx}", cy: "{cy}", r: "14" }
                    text { class: "face", x: "{cx}", y: "{cy}", "text-anchor": "middle", "dominant-baseline": "central", "{glyph}" }
                }
            }
            // sticks (dot = live position)
            for (id , cx , x , y) in [("L3", 420.0, pad.lx, pad.ly), ("R3", 580.0, pad.rx, pad.ry)] {
                g { key: "{id}",
                    circle { class: if pressed(id) { "stick on" } else { "stick" }, cx: "{cx}", cy: "270", r: "30" }
                    circle { class: "stick-dot", cx: "{cx + x.clamp(-1.0, 1.0) * 18.0:.1}", cy: "{270.0 + y.clamp(-1.0, 1.0) * 18.0:.1}", r: "9" }
                }
            }
            // callouts
            for (i , c) in CALLOUTS.iter().enumerate() {
                {
                    let action = c.button.and_then(|b| d.settings.mapping.get(b));
                    let text = c.fixed.map(String::from).unwrap_or_else(|| action_label(action, &d.settings));
                    let active = c.button.map(|b| pressed(b)).unwrap_or(false);
                    let tone = if active { "on" } else if c.fixed.is_some() { "fixed" } else if action.is_none() { "none" } else { "" };
                    let ax = if c.left { 215.0 } else { 785.0 };
                    let ex = (ax + c.px) / 2.0;
                    let tx = if c.left { ax - 6.0 } else { ax + 6.0 };
                    rsx! {
                        g { key: "{i}", class: "co {tone}",
                            polyline { points: "{ax},{c.ly} {ex},{c.ly} {c.px},{c.py}" }
                            circle { cx: "{c.px}", cy: "{c.py}", r: "3" }
                            text { x: "{tx}", y: "{c.ly}", "text-anchor": if c.left { "end" } else { "start" }, "dominant-baseline": "central",
                                "{c.glyph}  {text}"
                            }
                        }
                    }
                }
            }
            text { class: "note", x: "500", y: "455", "text-anchor": "middle", "dominant-baseline": "central", "Touchpad and PS button: not used" }
        }
    }
}

#[component]
fn DriveSection(d: HudState) -> Element {
    let st = d.settings.clone();
    rsx! {
        SetTitle { t: "Drive", sub: "The app sends stick, R2 and L2 as they are. Acceleration, coasting, braking and reverse are done on the receiver (DRIVE MODEL in KAVACH_receiver.ino)." }
        div { class: "kv-card",
            Slider { label: "Stick deadzone", value: format!("{:.0} %  (left and right stick)", st.deadzone * 100.0), min: 5, max: 40, step: 1, cur: (st.deadzone * 100.0).round() as i32, enabled: d.available,
                on_set: move |v: i32| upd(json!({"deadzone": v as f32 / 100.0})) }
            Slider { label: "Trigger deadzone", value: format!("{:.0} %  (R2 / L2 travel ignored)", st.trigger_deadzone * 100.0), min: 0, max: 25, step: 1, cur: (st.trigger_deadzone * 100.0).round() as i32, enabled: d.available,
                on_set: move |v: i32| upd(json!({"triggerDeadzone": v as f32 / 100.0})) }
            Slider { label: "Speed limit at start-up", value: format!("{} %  (R1 / L1 change it while driving)", st.default_speed_limit), min: 10, max: 100, step: 10, cur: st.default_speed_limit, enabled: d.available,
                on_set: move |v: i32| upd(json!({"defaultSpeedLimit": v})) }
            div { class: "kv-row",
                div { class: "grow", b { "Speed limit step" } span { class: "dim", " {st.speed_step} % per press" } }
                div { class: "seg",
                    for v in [5, 10, 20] {
                        button { class: if st.speed_step == v { "on" } else { "" }, disabled: !d.available, onclick: move |_| upd(json!({"speedStep": v})), "{v} %" }
                    }
                }
            }
        }
        SetTitle { t: "Receiver drive defaults (firmware)" }
        div { class: "kv-card",
            for (k , v) in [
                ("Acceleration", "0 \u{2192} 100 % in 2.5 s  (ACCEL_PCT_PER_S)"),
                ("Coasting (R2 released)", "100 \u{2192} 0 % in 4 s  (COAST_PCT_PER_S)"),
                ("Full brake (L2)", "100 \u{2192} 0 % in 0.5 s  (BRAKE_MAX_PCT_PER_S)"),
                ("Reverse", "after 0.4 s standstill with L2 held, up to 60 % of the limit"),
                ("Wheel mapping", "motor A = right side mounted reversed (MOTOR_A_IS_LEFT 0, INVERT_RIGHT 1)"),
            ] {
                div { class: "kv-row", b { class: "w200", "{k}" } span { class: "mono dim", "{v}" } }
            }
            span { class: "warn", "Test with the wheels off the ground after flashing." }
        }
    }
}

#[component]
fn Slider(label: &'static str, value: String, min: i32, max: i32, step: i32, cur: i32, enabled: bool, on_set: EventHandler<i32>) -> Element {
    rsx! {
        div { class: "kv-row",
            div { class: "grow", b { "{label}" } br {} span { class: "dim", "{value}" } }
            input { r#type: "range", min: "{min}", max: "{max}", step: "{step}", value: "{cur}", disabled: !enabled,
                onchange: move |e| if let Ok(v) = e.value().parse::<i32>() { on_set.call(v) } }
        }
    }
}

#[component]
fn RelaysSection(d: HudState) -> Element {
    let st = d.settings.clone();
    let names = st.relay_names.clone();
    let cmds = st.commands.clone();
    rsx! {
        SetTitle { t: "Light / AUX names", sub: "Relay 1-4 on the receiver (PC0, PC1, PC2, PC6). Shown on the HUD tiles." }
        div { class: "kv-card",
            for i in 0..RELAYS {
                {
                    let names = names.clone();
                    rsx! {
                        div { key: "{i}", class: "kv-row",
                            span { class: "w110 dim", "Relay {i + 1}" }
                            input { class: "grow", r#type: "text", maxlength: "20", disabled: !d.available,
                                value: "{st.relay_name(i)}",
                                onchange: move |e| {
                                    let mut n = names.clone();
                                    while n.len() < RELAYS { n.push(String::new()); }
                                    n[i] = e.value();
                                    upd(json!({"relayNames": n}));
                                }
                            }
                        }
                    }
                }
            }
        }
        SetTitle { t: "Command buttons", sub: "Each command is sent as text to the receiver, which runs it through its serial console (e.g. ? = status, X = relays off). Max 40 characters, no $ or *." }
        div { class: "kv-card",
            for i in 0..6usize {
                {
                    let c = cmds.get(i).cloned().unwrap_or_default();
                    let err = validate_command(&c.text);
                    let (cl, ct) = (cmds.clone(), cmds.clone());
                    let (sl, stx) = (c.label.clone(), c.text.clone());
                    rsx! {
                        div { key: "{i}", class: "kv-row",
                            span { class: "mono dim w20", "{i + 1}" }
                            input { class: "grow", r#type: "text", placeholder: "Label", maxlength: "18", value: "{c.label}", disabled: !d.available,
                                onchange: move |e| { upd(json!({"commands": set_slot(&cl, i, Some(e.value()), None)})); } }
                            input { class: "grow mono", r#type: "text", placeholder: "Command", maxlength: "40", value: "{c.text}", disabled: !d.available,
                                onchange: move |e| { upd(json!({"commands": set_slot(&ct, i, None, Some(e.value()))})); } }
                            button { class: "kv-act", disabled: !d.available || !c.usable() || err.is_some(),
                                onclick: move |_| bridge_call(&format!("sendCommand({},{})", js_str(&stx), js_str(&sl))), "SEND" }
                        }
                        if let Some(e) = err.filter(|_| !c.text.is_empty()) { span { class: "crit sm", "{e}" } }
                    }
                }
            }
        }
    }
}

fn set_slot(cmds: &[CommandSlot], i: usize, label: Option<String>, text: Option<String>) -> Value {
    let mut v: Vec<CommandSlot> = cmds.to_vec();
    while v.len() < 6 {
        v.push(CommandSlot::default());
    }
    if let Some(l) = label {
        v[i].label = l;
    }
    if let Some(t) = text {
        v[i].text = t;
    }
    Value::Array(v.into_iter().map(|c| json!({"label": c.label, "text": c.text})).collect())
}

fn validate_command(t: &str) -> Option<&'static str> {
    if t.is_empty() {
        Some("Command is empty")
    } else if t.len() > 40 {
        Some("Max 40 characters")
    } else if t.chars().any(|c| matches!(c, '$' | '*' | '\n' | '\r')) {
        Some("$, * and line breaks are not allowed")
    } else if t.chars().any(|c| c as u32 > 126) {
        Some("ASCII characters only")
    } else {
        None
    }
}

#[component]
fn RadioSection(d: HudState) -> Element {
    let cur_air = d.tlm.as_ref().and_then(|t| t.air_idx);
    let cur_pwr = d.tlm.as_ref().and_then(|t| t.pwr_dbm);
    let mut air = use_signal(|| cur_air.unwrap_or(4));
    let mut pwr = use_signal(|| POWER_DBM.iter().position(|p| Some(*p) == cur_pwr).unwrap_or(0) as i32);
    let mut confirm = use_signal(|| false);
    let tx = d.role == "TX";
    rsx! {
        SetTitle { t: "LoRa radio", sub: "Changes both boards at runtime (not saved to module flash). If the new setting doesn't work within 5 s, both sides roll back automatically." }
        div { class: "kv-card",
            div { class: "kv-row", span { class: "grow", "Current" } b { class: "mono", {format!("{} \u{00B7} {} dBm", air_label(cur_air), cur_pwr.map(|p| p.to_string()).unwrap_or("--".into()))} } }
            div { class: "kv-row",
                div { class: "grow", b { "Air data rate" } br {} span { class: "dim", "Lower = longer range, higher latency. 9.6 kbps is the boot default." } }
                select { onchange: move |e| if let Ok(v) = e.value().parse() { air.set(v) },
                    for (i , l) in AIR_LABELS.iter().enumerate() { option { value: "{i}", selected: air() == i as i32, "{l} kbps" } }
                }
            }
            div { class: "kv-row",
                b { class: "grow", "TX power" }
                select { onchange: move |e| if let Ok(v) = e.value().parse() { pwr.set(v) },
                    for (i , p) in POWER_DBM.iter().enumerate() { option { value: "{i}", selected: pwr() == i as i32, "{p} dBm" } }
                }
            }
            if air() <= 1 { span { class: "warn", "0.3 / 1.2 kbps are too slow for driving (receiver times out at 700 ms)." } }
            div { class: "kv-row",
                button { class: "kv-act", disabled: !tx, onclick: move |_| confirm.set(true), "APPLY TO BOTH BOARDS" }
                if !tx { span { class: "dim", "Connect the tablet to the TRANSMITTER to change radio settings." } }
            }
            if confirm() {
                div { class: "kv-confirm",
                    b { "Switch radio settings?" }
                    span { "The link drops for about a second and the robot stops while both boards reconfigure." }
                    div { class: "kv-row",
                        button { class: "kv-act primary", onclick: move |_| { confirm.set(false); bridge_call(&format!("requestAir({},{})", air(), pwr())); }, "SWITCH" }
                        button { class: "kv-act", onclick: move |_| confirm.set(false), "CANCEL" }
                    }
                }
            }
        }
    }
}

#[component]
fn SafetySection(d: HudState) -> Element {
    let st = d.settings.clone();
    rsx! {
        SetTitle { t: "Safety" }
        div { class: "kv-card",
            Toggle { label: "Start with E-stop engaged", sub: "Engages on app start and every time the transmitter (re)connects.", on: st.start_engaged, enabled: d.available, key_name: "startEngaged" }
            Slider { label: "Hold time to release", value: format!("{:.2} s", st.release_hold_ms as f32 / 1000.0), min: 500, max: 5000, step: 250, cur: st.release_hold_ms, enabled: d.available,
                on_set: move |v: i32| upd(json!({"releaseHoldMs": v})) }
            Toggle { label: "Rumble the controller on E-stop", sub: "", on: st.rumble_on_estop, enabled: d.available, key_name: "rumbleOnEstop" }
            Toggle { label: "Haptic feedback on controls", sub: "Short rumble for lights on/off, speed steps (stronger at 10 % / 100 %), commands, standby and unlock", on: st.haptic_buttons, enabled: d.available, key_name: "hapticButtons" }
        }
        SetTitle { t: "What happens when something fails" }
        div { class: "kv-card",
            for (k , v) in [
                ("App unfocused / minimised / crashed", "Drive-enable off \u{2192} the robot brakes to a stop, cannot accelerate or reverse"),
                ("No input for 5 min", "STANDBY: drive locked until the two-stick unlock gesture"),
                ("Controller disconnects", "Drive-enable off (brake to stop) + red banner"),
                ("No control (radio or USB) for 700 ms", "Receiver stops instantly"),
                ("Any E-stop (\u{25B3}, screen, console, receiver button, TX input)", "Instant stop, caution overlay; re-arms only after R2 is released"),
            ] {
                div { class: "kv-row", b { class: "w260", "{k}" } span { "{v}" } }
            }
            span { class: "dim sm", "The HUD indicators are for information only. The receiver E-stop acts in the receiver's own loop. For an armoured platform, also cut motor power in hardware." }
        }
    }
}

#[component]
fn Toggle(label: &'static str, sub: &'static str, on: bool, enabled: bool, key_name: &'static str) -> Element {
    rsx! {
        div { class: "kv-row",
            div { class: "grow", b { "{label}" } if !sub.is_empty() { br {} span { class: "dim", "{sub}" } } }
            button { class: if on { "tgl on" } else { "tgl" }, disabled: !enabled, aria_pressed: on,
                onclick: move |_| upd(json!({key_name: !on})), if on { "ON" } else { "OFF" } }
        }
    }
}

#[component]
fn AboutSection(d: HudState) -> Element {
    rsx! {
        SetTitle { t: "About" }
        div { class: "kv-card",
            div { class: "kv-row", span { class: "grow", "Operator HUD" } b { "KAVACH Control v4 (EOD_v1), integrated" } }
            div { class: "kv-row", span { class: "grow", "Engine" } b { if d.available { "KAVACH Android app" } else { "not available in this browser" } } }
            div { class: "kv-row", span { class: "grow", "Board" } b { {if d.ctl.identity.is_empty() { "\u{2014}".to_string() } else { d.ctl.identity.clone() }} } }
            div { class: "kv-row", span { class: "grow", "Serial" } b { "{d.settings.baud_rate} baud, 8N1" } }
            span { class: "dim sm", "Protocol: docs/KAVACH_PROTOCOL.md ($CTL 20 Hz, $TLM 5 Hz, LoRa packet v4). Firmware: github.com/TheIshanJain/EOD_v1 (flash both boards with v4)." }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlock_zone_matches_firmware() {
        // straight down is not enough (needs 10..50° tilt toward the side)
        assert!(!in_zone(0, -100, true));
        // down + right ~30°
        assert!(in_zone(50, -87, true));
        assert!(!in_zone(50, -87, false));
        assert!(in_zone(-50, -87, false));
        // too little deflection
        assert!(!in_zone(30, -50, true));
    }

    #[test]
    fn parses_engine_push() {
        let v = json!({"t":"hud","available":true,"link":{"status":"CONNECTED","label":"Connected","device":"STM32 STLink","detail":"115200 baud"},
            "role":"TX","tlm":{"fresh":true,"rxFresh":true,"link":true,"rssi":-71,"soc":78,"battMv":50100,"relayBits":5,"driveSpeed":-12,"standbyInS":null},
            "ctl":{"operatorEstop":true,"releaseProgress":0.4,"relays":[true,false,true,false],"speedLimit":60,"driveEnabled":false,"capture":{"type":"RELAY_TOGGLE","index":2}},
            "pad":{"connected":true,"name":"DualSense","pressed":["R1"]},
            "settings":{"mapping":{"TRIANGLE":{"type":"ESTOP","index":0}},"relayNames":["Headlights","Strobe","AUX 1","AUX 2"],"commands":[{"label":"Status","text":"?"}],"releaseHoldMs":2000},
            "toasts":[{"id":3,"text":"Connected to TRANSMITTER","level":"OK"}]});
        let h: HudState = serde_json::from_value(v).unwrap();
        assert!(h.link.connected());
        let t = h.tlm.unwrap();
        assert!(t.relay_on(0) && !t.relay_on(1) && t.relay_on(2));
        assert_eq!(h.ctl.capture, Some(Action::new("RELAY_TOGGLE", 2)));
        assert_eq!(h.settings.buttons_for(&Action::new("ESTOP", 0))[0].id, "TRIANGLE");
    }
}
