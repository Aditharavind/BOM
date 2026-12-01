use super::footer::fmt_age;
use super::icons::{Ic, Icon};
use super::instruments::{Attitude, Rose, Spark};
use crate::telemetry::{cardinal, fmt_hms, fmt_pos, opt, temp_tone, DASH};
use crate::{AppState, Conn, Page};
use dioxus::prelude::*;

#[component]
pub fn Section(title: &'static str, #[props(into, default)] sub: String, children: Element) -> Element {
    rsx! {
        div { class: "sect",
            div { class: "sect-h", span { class: "ttl", "{title}" } span { class: "sub", "{sub}" } }
            div { class: "sect-b", {children} }
        }
    }
}

#[component]
pub fn Kv(label: &'static str, value: String, #[props(into, default)] tone: String) -> Element {
    rsx! {
        div { class: "kv",
            span { class: "k", "{label}" }
            span { class: "v {tone}", "{value}" }
        }
    }
}

/// Horizontal gauge with warn / crit thresholds ("—" when unknown).
#[component]
pub fn Gauge(label: &'static str, value: Option<f64>, unit: &'static str, lo: f64, hi: f64, warn: f64, crit: f64) -> Element {
    let pct = value.map(|v| ((v - lo) / (hi - lo)).clamp(0.0, 1.0) * 100.0).unwrap_or(0.0);
    let wp = ((warn - lo) / (hi - lo)).clamp(0.0, 1.0) * 100.0;
    let cp = ((crit - lo) / (hi - lo)).clamp(0.0, 1.0) * 100.0;
    let tone = match value {
        Some(v) if v >= crit => "crit",
        Some(v) if v >= warn => "warn",
        Some(_) => "ok",
        None => "",
    };
    let txt = opt(value, |v| format!("{v:.1} {unit}"));
    rsx! {
        div { class: "gauge-row",
            div { class: "kv",
                span { class: "k", "{label}" }
                span { class: "v {tone}", "{txt}" }
            }
            div { class: "gauge",
                div { class: "fill {tone}", style: "width:{pct:.1}%" }
                i { class: "mk", style: "left:{wp:.1}%" }
                i { class: "mk c", style: "left:{cp:.1}%" }
            }
        }
    }
}

#[component]
fn Battery(label: &'static str, pct: Option<f64>) -> Element {
    let segs = 20usize;
    let on = pct.map(|p| ((p / 100.0) * segs as f64).round() as usize).unwrap_or(0);
    let tone = match pct {
        Some(p) if p < 20.0 => "crit",
        Some(p) if p < 40.0 => "warn",
        Some(_) => "ok",
        None => "",
    };
    rsx! {
        div { class: "gauge-row",
            div { class: "kv",
                span { class: "k", "{label}" }
                span { class: "v {tone}", {opt(pct, |p| format!("{p:.0} %"))} }
            }
            div { class: "segbar {tone}",
                for k in 0..segs {
                    i { class: if k < on { "on" } else { "" } }
                }
            }
        }
    }
}

/// Speed limit (shared by every console, the backend and the HUD control link).
#[component]
fn SpeedControl() -> Element {
    let s = use_context::<AppState>();
    let lim = s.control.read().speed_limit;
    let up = s.can_send();
    let actual = s.telem.read().speed_kmh;
    rsx! {
        div { class: "speed-ctl",
            button { class: "sp-btn", disabled: !up || lim <= 10, aria_label: "Lower the speed limit", onclick: move |_| s.set_speed(None, -10), Icon { name: Ic::Minus } }
            div { class: "sp-mid",
                div { class: "sp-h", span { "SPEED LIMIT" } b { "{lim} %" } }
                div { class: "sp-segs",
                    for i in 1..=10i32 {
                        button {
                            key: "{i}",
                            class: if i * 10 <= lim { "on" } else { "" },
                            disabled: !up,
                            aria_label: "Set the speed limit to {i * 10} %",
                            onclick: move |_| s.set_speed(Some(i * 10), 0),
                        }
                    }
                }
                div { class: "sp-f", span { "ACTUAL" } b { {opt(actual, |v| format!("{v:.1} km/h"))} } }
            }
            button { class: "sp-btn", disabled: !up || lim >= 100, aria_label: "Raise the speed limit", onclick: move |_| s.set_speed(None, 10), Icon { name: Ic::Plus } }
        }
    }
}

#[component]
pub fn TelemetryPanel() -> Element {
    let s = use_context::<AppState>();
    let t = s.telem.read().clone();
    let hist = s.rf_hist.read().clone();
    let estop = (s.estop)();
    let spd = if estop { Some(0.0) } else { t.speed_kmh };
    let bars = t.rf_bars();
    let rf_tone = match t.rf_dbm {
        Some(r) if r < -100.0 => "crit",
        Some(r) if r < -85.0 => "warn",
        Some(_) => "ok",
        None => "",
    };
    let conn = s.conn();
    let src = s.link.read().source.clone();
    let (sub, sub_cls) = match conn {
        Conn::Up if src == "vehicle" => ("VEHICLE \u{00B7} LIVE".to_string(), "sub ok"),
        Conn::Up if src == "stale" => ("VEHICLE SILENT \u{00B7} FROZEN".to_string(), "sub crit"),
        Conn::Up => ("NO VEHICLE DATA YET".to_string(), "sub warn"),
        Conn::Lost => (format!("FROZEN \u{00B7} {} AGO", fmt_age(s.lost_for())), "sub crit"),
        Conn::NoLink => ("BACKEND NOT CONNECTED".to_string(), "sub crit"),
        Conn::Starting => ("CONNECTING\u{2026}".to_string(), "sub warn"),
    };
    let has_backend = !matches!(conn, Conn::NoLink | Conn::Starting);
    let sys = s.system.read().clone();

    rsx! {
        section { class: "panel telem-panel",
            div { class: "sect-h",
                span { class: "ttl", "TELEMETRY" }
                span { class: "{sub_cls}", "{sub}" }
            }

            if !has_backend {
                div { class: "telem-empty",
                    svg { "viewBox": "0 0 48 48", fill: "none", "stroke-width": "2.4", "stroke-linecap": "square", "aria-hidden": "true",
                        path { d: "M6 34h8l5-14 6 20 5-12h12" }
                        path { d: "M6 8l36 32", class: "slash" }
                    }
                    b { if conn == Conn::Starting { "CONNECTING\u{2026}" } else { "BACKEND NOT CONNECTED" } }
                    p { "No data from the KAVACH backend. Values appear here as soon as it is reachable." }
                    button { onclick: move |_| { let mut o = s.settings; o.set(true); }, "OPEN SETTINGS" }
                }
            }
            div { class: if has_backend { "telem-scroll" } else { "telem-scroll gone" },
                Section { title: "DRIVE",
                    SpeedControl {}
                }

                Section { title: "ATTITUDE & HEADING",
                    div { class: "instr",
                        Attitude { pitch: t.pitch.unwrap_or(0.0), roll: t.roll.unwrap_or(0.0), known: t.pitch.is_some() }
                        Rose { yaw: t.yaw.unwrap_or(0.0), known: t.yaw.is_some() }
                        div { class: "instr-kv",
                            Kv { label: "PITCH", value: opt(t.pitch, |p| format!("{p:+05.1}\u{00B0}")) }
                            Kv { label: "ROLL", value: opt(t.roll, |r| format!("{r:+05.1}\u{00B0}")) }
                            Kv { label: "YAW", value: opt(t.yaw, |y| format!("{y:03.0}\u{00B0} {}", cardinal(y))) }
                        }
                    }
                }

                Section { title: "NAVIGATION", sub: t.fix.clone().unwrap_or_else(|| "SATELLITE".into()),
                    Kv { label: "POSITION", value: fmt_pos(&t) }
                    Kv { label: "SATELLITES", value: opt(t.sats, |n| format!("{n} SV")), tone: if t.sats.map(|n| n >= 6).unwrap_or(false) { "ok" } else { "" } }
                    Kv { label: "ALTITUDE", value: opt(t.alt_m, |a| format!("{a:.0} m")) }
                    Kv { label: "HDOP", value: opt(t.hdop, |h| format!("{h:.1}")) }
                    Kv { label: "GROUND SPEED", value: opt(spd, |v| format!("{v:.1} km/h")), tone: if estop { "crit" } else { "" } }
                }

                Section { title: "SIGNAL", sub: "C2 RF LINK",
                    div { class: "kv",
                        span { class: "k", "RSSI" }
                        span { class: "v {rf_tone}",
                            {opt(t.rf_dbm, |r| format!("{r:.0} dBm"))}
                            span { class: "sig",
                                for k in 1..=5u8 {
                                    i { class: if k <= bars { "on" } else { "" }, style: "height:{k * 3 + 3}px" }
                                }
                            }
                        }
                    }
                    if hist.len() > 1 { Spark { data: hist, lo: -110.0, hi: -40.0 } }
                    Kv { label: "SNR", value: opt(t.snr_db, |v| format!("{v:.0} dB")) }
                    Kv { label: "LINK QUALITY", value: opt(t.link_quality, |v| format!("{v:.0} %")) }
                    Kv { label: "DATA RATE", value: opt(t.data_mbps, |v| format!("{v:.1} Mb/s")) }
                    Kv { label: "LATENCY", value: opt(t.latency_ms, |v| format!("{v:.0} ms")) }
                    Kv { label: "PACKET LOSS", value: opt(t.packet_loss_pct, |v| format!("{v:.1} %")), tone: if t.packet_loss_pct.map(|l| l > 5.0).unwrap_or(false) { "warn" } else { "" } }
                }

                Section { title: "POWER",
                    Battery { label: "UGV MAIN PACK", pct: t.batt_main }
                    Kv { label: "VOLTAGE / CURRENT", value: format!("{} / {}", opt(t.batt_v, |v| format!("{v:.1} V")), opt(t.batt_a, |a| format!("{a:.1} A"))) }
                    Kv { label: "POWER DRAW", value: opt(t.power_w, |w| format!("{w:.0} W")) }
                    Kv { label: "RUNTIME LEFT", value: opt(t.runtime_min, |m| format!("{}h {:02}m", (m as i64) / 60, (m as i64) % 60)) }
                    Battery { label: "GCS UNIT", pct: t.batt_gcs }
                }

                Section { title: "THERMAL",
                    Gauge { label: "CORE", value: t.core_temp, unit: "\u{00B0}C", lo: 20.0, hi: 90.0, warn: 45.0, crit: 60.0 }
                    Gauge { label: "DRIVE", value: t.drive_temp, unit: "\u{00B0}C", lo: 20.0, hi: 90.0, warn: 45.0, crit: 60.0 }
                    Kv { label: "MOTOR L / R", value: format!("{} / {}", opt(t.motor_l_temp, |v| format!("{v:.0}\u{00B0}C")), opt(t.motor_r_temp, |v| format!("{v:.0}\u{00B0}C"))),
                        tone: [t.motor_l_temp, t.motor_r_temp].into_iter().flatten().reduce(f64::max).map(temp_tone).unwrap_or("") }
                    Kv { label: "BATTERY", value: opt(t.batt_temp, |v| format!("{v:.0}\u{00B0}C")), tone: t.batt_temp.map(temp_tone).unwrap_or("") }
                    Kv { label: "AMBIENT", value: opt(t.ambient_temp, |v| format!("{v:.0}\u{00B0}C")) }
                }

                Section { title: "UGV COMPUTER", sub: sys.as_ref().map(|x| x.hostname.to_uppercase()).unwrap_or_default(),
                    if let Some(x) = sys {
                        Kv { label: "CPU", value: format!("{:.0} %  \u{00B7}  LOAD {:.2}", x.cpu.usage_pct, x.cpu.load_1m), tone: if x.cpu.usage_pct > 90.0 { "warn" } else { "" } }
                        Kv { label: "MEMORY", value: format!("{:.0} %  \u{00B7}  {:.1} / {:.1} GB", x.memory.used_pct, x.memory.used_mb as f64 / 1024.0, x.memory.total_mb as f64 / 1024.0) }
                        Kv { label: "HOTTEST SENSOR", value: x.max_temp_c.map(|c| format!("{c:.0}\u{00B0}C")).unwrap_or(DASH.into()), tone: x.max_temp_c.map(|c| temp_tone(c as f64 - 20.0)).unwrap_or("") }
                        button { class: "sect-link", onclick: move |_| { let mut p = s.page; p.set(Page::System); }, "ALL SENSORS, DISKS, NETWORK \u{2192}" }
                    } else {
                        Kv { label: "STATUS", value: DASH.to_string() }
                    }
                }

                Section { title: "MISSION",
                    Kv { label: "MISSION UPTIME", value: opt(t.uptime_s, fmt_hms), tone: if t.uptime_s.is_some() { "ok" } else { "" } }
                    Kv { label: "TOTAL HOURS", value: opt(t.total_s, fmt_hms) }
                }
            }
        }
    }
}
