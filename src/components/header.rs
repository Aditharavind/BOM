use crate::{AppState, Conn, Mode};
use dioxus::prelude::*;
use serde_json::json;

#[component]
pub fn Header() -> Element {
    let s = use_context::<AppState>();
    let estop = (s.estop)();
    let mode = (s.mode)();
    let link = (s.link)();
    let conn = s.conn();
    let rf = s.telem.read().rf_dbm;
    let vehicle = conn == Conn::Up && link.source == "vehicle";

    let (be_cls, be_txt) = match conn {
        Conn::Up => ("chip ok", "BACKEND: CONNECTED"),
        Conn::Lost => ("chip crit", "BACKEND: LINK LOST"),
        Conn::NoLink => ("chip crit", "BACKEND NOT CONNECTED"),
        Conn::Starting => ("chip warn", "BACKEND: CONNECTING"),
    };
    let (data_cls, data_txt) = match (conn, link.source.as_str()) {
        (Conn::Up, "vehicle") => ("chip ok", "VEHICLE: LIVE"),
        (Conn::Up, "stale") => ("chip crit", "VEHICLE: SILENT"),
        (Conn::Up, _) => ("chip idle", "VEHICLE: NO DATA"),
        (Conn::Lost, _) => ("chip crit", "VEHICLE: FROZEN"),
        _ => ("chip idle", "VEHICLE: NO DATA"),
    };
    // RF quality is reported by the vehicle: without live data there is nothing to say about it.
    let (rf_cls, rf_txt) = match rf {
        Some(r) if vehicle && r < -100.0 => ("chip crit", "RF: LOST"),
        Some(r) if vehicle && r < -85.0 => ("chip warn", "RF: WEAK"),
        Some(_) if vehicle => ("chip ok", "RF: GOOD"),
        _ => ("chip idle", "RF: NO DATA"),
    };
    // a mode change needs a delivered command, and never moves the vehicle out of an E-STOP
    let mode_locked = estop || conn != Conn::Up;

    rsx! {
        header { class: "hdr",
            div { class: "brand",
                svg { class: "emblem", "viewBox": "0 0 32 32", "aria-hidden": "true",
                    path { d: "M16 2 L28 6 V16 C28 23 22 28 16 30 C10 28 4 23 4 16 V6 Z", fill: "none", "stroke-width": "1.6" }
                    path { d: "M9 15 L16 9 L23 15 M9 21 L16 15 L23 21", fill: "none", "stroke-width": "1.8" }
                }
                div { class: "brand-txt",
                    h1 { "KAVACH" }
                    p { "UGV-803 \u{00B7} COMMAND & CONTROL" }
                }
            }

            div { class: "hdr-mid",
                button {
                    class: "{be_cls}",
                    title: "Backend link \u{2014} tap to configure",
                    onclick: move |_| { let mut o = s.settings; o.set(true); },
                    i { class: "led" }
                    "{be_txt}"
                }
                span { class: "{data_cls} hide-md", role: "status", i { class: "led" } "{data_txt}" }
                span { class: "{rf_cls} hide-md", role: "status", i { class: "led" } "{rf_txt}" }

                div { class: if mode_locked { "seg mode-sw locked" } else { "seg mode-sw" }, role: "group", aria_label: "Vehicle mode",
                    for (m , label) in [(Mode::ReconObs, "RECON / OBS"), (Mode::AutoPatrol, "AUTO-PATROL")] {
                        button {
                            class: if mode == m { "on" } else { "" },
                            aria_pressed: mode == m,
                            disabled: mode_locked,
                            title: if estop { "Locked while E-STOP is latched" } else if conn != Conn::Up { "Needs the backend" } else { "" },
                            onclick: move |_| {
                                let mut v = s.mode;
                                v.set(m);
                                s.send_cmd(json!({"cmd":"mode","mode":m.wire()}));
                            },
                            "{label}"
                        }
                    }
                }
            }

            div { class: "hdr-r",
                // Latch only: a second tap (panic double-tap, glove bounce) can never release the stop.
                // Release is a deliberate press-and-hold on the E-STOP banner.
                // Sent as {"cmd":"estop","estop":true} on the WebSocket AND to the HUD control link.
                button {
                    class: if estop { "estop-btn latched" } else { "estop-btn" },
                    aria_label: "Emergency stop",
                    aria_pressed: estop,
                    onclick: move |_| s.engage_estop(),
                    if estop { "E-STOP LATCHED" } else { "E-STOP" }
                }
            }
        }
    }
}
