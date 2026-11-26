use crate::{AppState, Mode, Theme};
use dioxus::prelude::*;
use serde_json::json;

#[component]
pub fn Header() -> Element {
    let s = use_context::<AppState>();
    let estop = (s.estop)();
    let mode = (s.mode)();
    let theme = (s.theme)();
    let link = (s.link)();
    let rf = s.telem.read().rf_dbm;

    let (rf_cls, rf_txt) = if rf < -100.0 {
        ("chip crit", "RF LINK: LOST")
    } else if rf < -85.0 {
        ("chip warn", "RF LINK: WEAK")
    } else {
        ("chip ok", "RF LINK: GOOD")
    };
    let (data_cls, data_txt) = match (link.up, link.source.as_str()) {
        (false, _) if !link.err.is_empty() => ("chip crit", "DATA: NO LINK"),
        (false, _) => ("chip warn", "DATA: LOCAL SIM"),
        (true, "vehicle") => ("chip ok", "DATA: VEHICLE"),
        (true, "stale") => ("chip crit", "DATA: VEHICLE STALE"),
        (true, _) => ("chip warn", "DATA: BACKEND SIM"),
    };

    rsx! {
        header { class: "hdr",
            div { class: "brand",
                svg { class: "emblem", "viewBox": "0 0 32 32", "aria-hidden": "true",
                    path { d: "M16 2 L28 6 V16 C28 23 22 28 16 30 C10 28 4 23 4 16 V6 Z", fill: "none", "stroke-width": "1.6" }
                    path { d: "M9 15 L16 9 L23 15 M9 21 L16 15 L23 21", fill: "none", "stroke-width": "1.8" }
                }
                div { class: "brand-txt",
                    h1 { "UGV-803 \u{201C}VAJRA\u{201D}" }
                    p { "UNMANNED GROUND VEHICLE \u{00B7} COMMAND & CONTROL" }
                }
            }

            select { class: "unit-sel", aria_label: "Unit",
                option { "UGV-803  \u{00B7}  CORPS OF ENGINEERS" }
                option { "UGV-804  \u{00B7}  CORPS OF ENGINEERS" }
                option { "UGV-811  \u{00B7}  RECON" }
            }

            div { class: "hdr-mid",
                span { class: "{rf_cls}", i { class: "led" } "{rf_txt}" }
                button {
                    class: "{data_cls}",
                    title: "Backend link - tap to configure",
                    onclick: move |_| { let mut o = s.settings; o.set(true); },
                    i { class: "led" }
                    "{data_txt}"
                }

                div { class: "seg mode-sw",
                    button {
                        class: if mode == Mode::ReconObs { "on" } else { "" },
                        onclick: move |_| {
                            let mut m = s.mode;
                            m.set(Mode::ReconObs);
                            s.send_cmd(json!({"cmd":"mode","mode":Mode::ReconObs.wire()}));
                        },
                        "RECON / OBS"
                    }
                    button {
                        class: if mode == Mode::AutoPatrol { "on" } else { "" },
                        onclick: move |_| {
                            let mut m = s.mode;
                            m.set(Mode::AutoPatrol);
                            s.send_cmd(json!({"cmd":"mode","mode":Mode::AutoPatrol.wire()}));
                        },
                        "AUTO-PATROL"
                    }
                }
            }

            div { class: "hdr-r",
                div { class: "theme-sw", role: "group", aria_label: "Theme",
                    for t in Theme::ALL {
                        button {
                            class: if theme == t { "on" } else { "" },
                            title: "{t.label()}",
                            aria_label: "{t.label()}",
                            onclick: move |_| s.set_theme(t),
                            i { class: "sw {t.key()}" }
                        }
                    }
                }
                button {
                    class: "icon-btn",
                    title: "Console settings",
                    aria_label: "Console settings",
                    onclick: move |_| { let mut o = s.settings; o.set(true); },
                    svg { "viewBox": "0 0 24 24", fill: "none", "stroke-width": "1.8",
                        circle { cx: "12", cy: "12", r: "3.2" }
                        path { d: "M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M18.7 5.3l-2.1 2.1M7.4 16.6l-2.1 2.1" }
                    }
                }
                button {
                    class: if estop { "estop-btn latched" } else { "estop-btn" },
                    aria_label: "Emergency stop",
                    onclick: move |_| {
                        let mut e = s.estop;
                        let v = !e();
                        e.set(v);
                        s.send_cmd(json!({"cmd":"estop","latched":v}));
                    },
                    if estop { "E-STOP LATCHED" } else { "E-STOP" }
                }
            }
        }
    }
}
