use super::icons::{Ic, Icon};
use crate::platform::{ist_now, sleep_ms, utc_now};
use crate::{telemetry::temp_tone, AppState, Conn, Mode, Page, View, NCAMS};
use dioxus::prelude::*;

/// How long RELEASE must be held before an E-STOP is released.
const RELEASE_HOLD_MS: u32 = 1500;

/// "00:14" / "12:05" / "1:02:33"
pub fn fmt_age(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[component]
pub fn Footer() -> Element {
    let s = use_context::<AppState>();
    let _ = (s.tick)(); // re-render every tick so the clock advances
    let zulu = utc_now().format("%H:%M:%SZ").to_string();
    let ist = ist_now().format("%d %b %Y  %H:%M:%S IST").to_string().to_uppercase();
    let mode = match (s.mode)() {
        Mode::ReconObs => "BORDER RECON / SURVEILLANCE",
        Mode::AutoPatrol => "AUTO-PATROL / PERIMETER",
    };

    let conn = s.conn();
    let link = s.link.read().clone();
    let hw = s.hw.read().clone();
    let t = s.telem.read().clone();
    let cams_down: Vec<String> = if conn == Conn::Up { hw.iter().filter(|h| h.down()).map(|h| h.name.clone()).collect() } else { Vec::new() };
    let hottest = [t.core_temp, t.drive_temp, t.motor_l_temp, t.motor_r_temp, t.batt_temp].into_iter().flatten().fold(f64::MIN, f64::max);
    // Highest-severity truth first. Never "nominal" while the data is not from a live vehicle link.
    let (sys_txt, sys_cls): (String, &str) = if (s.estop)() {
        ("E-STOP LATCHED \u{2014} VEHICLE HALTED".into(), "sys crit")
    } else if conn == Conn::Lost {
        (format!("BACKEND LINK LOST \u{2014} DATA FROZEN {} AGO", fmt_age(s.lost_for())), "sys crit")
    } else if conn == Conn::NoLink {
        ("BACKEND NOT CONNECTED \u{2014} SEE SETTINGS".into(), "sys crit")
    } else if conn == Conn::Starting {
        ("CONNECTING TO BACKEND\u{2026}".into(), "sys warn")
    } else if !cams_down.is_empty() {
        (format!("{} DISCONNECTED", cams_down.join(", ")), "sys crit")
    } else if link.source == "stale" {
        ("VEHICLE SILENT \u{2014} DATA FROZEN".into(), "sys crit")
    } else if link.source != "vehicle" {
        ("NO VEHICLE DATA YET \u{2014} CAMERAS ONLY".into(), "sys warn")
    } else if t.rf_dbm.map(|r| r < -85.0).unwrap_or(false) {
        ("RF LINK DEGRADED \u{2014} CHECK C2".into(), "sys warn")
    } else if hottest > f64::MIN && temp_tone(hottest) == "crit" {
        ("THERMAL CAUTION \u{2014} MONITOR".into(), "sys warn")
    } else {
        ("ALL SYSTEMS NOMINAL \u{2014} READY".into(), "sys ok")
    };

    rsx! {
        footer { class: "ftr",
            div { class: "ftr-l",
                span { class: "clock", b { "ZULU " } "{zulu}" }
                span { class: "clock hide-sm", "{ist}" }
                span { class: "op", "OP: " b { "{mode}" } }
            }
            div { class: "{sys_cls}", role: "status", i { class: "led" } "{sys_txt}" }
        }
    }
}

/// Bottom tab bar - only visible on phone-width screens (console page).
#[component]
pub fn PhoneTabs() -> Element {
    let s = use_context::<AppState>();
    if (s.page)() != Page::Console {
        return rsx! {};
    }
    let view = (s.view)();
    let sel = (s.sel_cam)();
    let link_up = s.link.read().up;
    let hw = s.hw.read().clone();

    rsx! {
        nav { class: "phone-tabs", aria_label: "Views",
            for i in 0..NCAMS {
                button {
                    class: format!(
                        "{}{}",
                        if view == View::Cams && sel == i { "on" } else { "" },
                        if link_up && hw[i].down() { " bad" } else { "" }
                    ),
                    aria_pressed: view == View::Cams && sel == i,
                    onclick: move |_| {
                        let (mut v, mut c) = (s.view, s.sel_cam);
                        v.set(View::Cams);
                        c.set(i);
                    },
                    "CAM {i + 1}"
                    if link_up && hw[i].down() {
                        Icon { name: Ic::Close }
                    }
                }
            }
            button {
                class: if view == View::Telem { "on" } else { "" },
                aria_pressed: view == View::Telem,
                onclick: move |_| { let mut v = s.view; v.set(View::Telem); },
                "TELEMETRY"
            }
        }
    }
}

fn hold_start(s: AppState, mut holding: Signal<bool>, mut gen: Signal<u32>) {
    if holding() {
        return;
    }
    let g = gen() + 1;
    gen.set(g);
    holding.set(true);
    spawn(async move {
        sleep_ms(RELEASE_HOLD_MS).await;
        if holding() && gen() == g {
            holding.set(false);
            s.release_estop();
        }
    });
}

#[component]
pub fn EstopOverlay() -> Element {
    let s = use_context::<AppState>();
    let holding = use_signal(|| false);
    let gen = use_signal(|| 0u32);
    let delivered = s.conn() == Conn::Up;
    let stop = move || {
        let mut h = holding;
        h.set(false);
    };

    rsx! {
        div { class: "estop-banner", role: "alert",
            span { class: "eb-t",
                if delivered {
                    "EMERGENCY STOP LATCHED \u{2014} DRIVE & MAST INHIBITED"
                } else {
                    "EMERGENCY STOP LATCHED \u{2014} BACKEND NOT CONNECTED: NOT YET DELIVERED THROUGH THE BACKEND"
                }
            }
            button {
                class: if holding() { "rel holding" } else { "rel" },
                aria_label: "Hold to release the emergency stop",
                style: "--hold: {RELEASE_HOLD_MS}ms",
                onpointerdown: move |_| hold_start(s, holding, gen),
                onpointerup: move |_| stop(),
                onpointerleave: move |_| stop(),
                onpointercancel: move |_| stop(),
                onkeydown: move |e: KeyboardEvent| {
                    if !e.is_auto_repeating() && (e.key() == Key::Enter || e.key() == Key::Character(" ".into())) {
                        hold_start(s, holding, gen);
                    }
                },
                onkeyup: move |_| stop(),
                oncontextmenu: move |e| e.prevent_default(),
                i { class: "rel-fill" }
                span { if holding() { "KEEP HOLDING\u{2026}" } else { "HOLD TO RELEASE" } }
            }
        }
    }
}
