use crate::platform::{ist_now, sleep_ms, utc_now};
use crate::{telemetry::temp_tone, AppState, Mode, View};
use dioxus::prelude::*;
use serde_json::json;

fn flash(s: AppState, msg: String) {
    let mut toast = s.toast;
    toast.set(Some(msg));
    spawn(async move {
        sleep_ms(1800).await;
        toast.set(None);
    });
}

#[component]
pub fn Footer() -> Element {
    let s = use_context::<AppState>();
    let t = s.telem.read();
    let _ = t.tick; // re-render every tick so the clock advances
    let zulu = utc_now().format("%H:%M:%SZ").to_string();
    let ist = ist_now().format("%d %b %Y  %H:%M:%S IST").to_string().to_uppercase();
    let mode = match (s.mode)() {
        Mode::ReconObs => "BORDER RECON / SURVEILLANCE",
        Mode::AutoPatrol => "AUTO-PATROL / PERIMETER",
    };

    let link = s.link.read().clone();
    let hw = s.hw.read().clone();
    let cams_down: Vec<&str> = if link.up {
        hw.iter()
            .zip(super::cameras::CAMERAS.iter())
            .filter(|(h, _)| h.down())
            .map(|(_, c)| c.name)
            .collect()
    } else {
        Vec::new()
    };
    let (sys_txt, sys_cls): (String, &str) = if (s.estop)() {
        ("E-STOP LATCHED \u{2014} VEHICLE HALTED".into(), "sys crit")
    } else if !link.up && !link.err.is_empty() {
        ("NO LINK TO BACKEND \u{2014} SEE SETTINGS".into(), "sys crit")
    } else if !cams_down.is_empty() {
        (format!("{} DISCONNECTED", cams_down.join(", ")), "sys warn")
    } else if t.rf_dbm < -85.0 {
        ("LINK DEGRADED \u{2014} CHECK C2".into(), "sys warn")
    } else if temp_tone(t.core_temp.max(t.drive_temp)) == "crit" {
        ("THERMAL CAUTION \u{2014} MONITOR".into(), "sys warn")
    } else {
        ("ALL SYSTEMS NOMINAL \u{2014} READY".into(), "sys ok")
    };
    let (lat, lon) = (t.lat, t.lon);
    drop(t);

    rsx! {
        footer { class: "ftr",
            div { class: "ftr-l",
                span { class: "clock", b { "ZULU " } "{zulu}" }
                span { class: "clock hide-sm", "{ist}" }
                span { class: "op", "OP: " b { "{mode}" } }
            }
            div { class: "ftr-actions",
                button {
                    onclick: move |_| {
                        s.send_cmd(json!({"cmd":"snapshot"}));
                        flash(s, "SNAPSHOT SAVED \u{2014} CAM 1-3".into());
                    },
                    "SNAPSHOT"
                }
                button {
                    onclick: move |_| {
                        s.send_cmd(json!({"cmd":"waypoint"}));
                        flash(s, format!("WAYPOINT BOOKMARKED  {lat:.4}N {lon:.4}E"));
                    },
                    "BOOKMARK WAYPOINT"
                }
                button {
                    class: "tgt",
                    onclick: move |_| {
                        s.send_cmd(json!({"cmd":"mark_target"}));
                        flash(s, "TARGET MARKED \u{2014} TRK-01".into());
                    },
                    "MARK TARGET"
                }
            }
            div { class: "{sys_cls}", i { class: "led" } "{sys_txt}" }
        }
    }
}

/// Bottom tab bar - only visible on phone-width screens.
#[component]
pub fn PhoneTabs() -> Element {
    let s = use_context::<AppState>();
    let view = (s.view)();
    let sel = (s.sel_cam)();
    let link_up = s.link.read().up;
    let hw = s.hw.read().clone();

    rsx! {
        nav { class: "phone-tabs",
            for i in 0..3usize {
                button {
                    class: format!(
                        "{}{}",
                        if view == View::Cams && sel == i { "on" } else { "" },
                        if link_up && hw[i].down() { " bad" } else { "" }
                    ),
                    onclick: move |_| {
                        let (mut v, mut c) = (s.view, s.sel_cam);
                        v.set(View::Cams);
                        c.set(i);
                    },
                    "CAM {i + 1}"
                }
            }
            button {
                class: if view == View::Telem { "on" } else { "" },
                onclick: move |_| { let mut v = s.view; v.set(View::Telem); },
                "TELEMETRY"
            }
        }
    }
}

#[component]
pub fn EstopOverlay() -> Element {
    let s = use_context::<AppState>();
    rsx! {
        div { class: "estop-banner", role: "alert",
            span { "EMERGENCY STOP LATCHED \u{2014} DRIVE & MAST INHIBITED" }
            button {
                onclick: move |_| {
                    let mut e = s.estop;
                    e.set(false);
                    s.send_cmd(json!({"cmd":"estop","latched":false}));
                },
                "RELEASE"
            }
        }
    }
}
