use super::instruments::{Attitude, Rose, Spark};
use crate::telemetry::{cardinal, fmt_hms, fmt_latlon};
use crate::AppState;
use dioxus::prelude::*;

#[component]
fn Section(title: &'static str, #[props(into, default)] sub: String, children: Element) -> Element {
    rsx! {
        div { class: "sect",
            div { class: "sect-h", span { class: "ttl", "{title}" } span { class: "sub", "{sub}" } }
            div { class: "sect-b", {children} }
        }
    }
}

#[component]
fn Kv(label: &'static str, value: String, #[props(default = "")] tone: &'static str) -> Element {
    rsx! {
        div { class: "kv",
            span { class: "k", "{label}" }
            span { class: "v {tone}", "{value}" }
        }
    }
}

/// Horizontal gauge with warn / crit thresholds.
#[component]
fn Gauge(label: &'static str, value: f64, unit: &'static str, lo: f64, hi: f64, warn: f64, crit: f64) -> Element {
    let pct = ((value - lo) / (hi - lo)).clamp(0.0, 1.0) * 100.0;
    let wp = ((warn - lo) / (hi - lo)).clamp(0.0, 1.0) * 100.0;
    let cp = ((crit - lo) / (hi - lo)).clamp(0.0, 1.0) * 100.0;
    let tone = if value >= crit { "crit" } else if value >= warn { "warn" } else { "ok" };
    rsx! {
        div { class: "gauge-row",
            div { class: "kv",
                span { class: "k", "{label}" }
                span { class: "v {tone}", "{value:.1} {unit}" }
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
fn Battery(label: &'static str, pct: f64) -> Element {
    let segs = 20usize;
    let on = ((pct / 100.0) * segs as f64).round() as usize;
    let tone = if pct < 20.0 { "crit" } else if pct < 40.0 { "warn" } else { "ok" };
    rsx! {
        div { class: "gauge-row",
            div { class: "kv",
                span { class: "k", "{label}" }
                span { class: "v {tone}", "{pct:.0} %" }
            }
            div { class: "segbar {tone}",
                for k in 0..segs {
                    i { class: if k < on { "on" } else { "" } }
                }
            }
        }
    }
}

#[component]
pub fn TelemetryPanel() -> Element {
    let s = use_context::<AppState>();
    let t = s.telem.read().clone();
    let hist = s.rf_hist.read().clone();
    let spd = if (s.estop)() { 0.0 } else { t.speed_kmh };
    let bars = t.rf_bars();
    let rf_tone = if t.rf_dbm < -100.0 { "crit" } else if t.rf_dbm < -85.0 { "warn" } else { "ok" };
    let spd_tone = if (s.estop)() { "crit" } else { "" };

    rsx! {
        section { class: "panel telem-panel",
            div { class: "sect-h",
                span { class: "ttl", "TELEMETRY" }
                span { class: "sub", "NavIC / IRNSS \u{00B7} RTK" }
            }

            div { class: "telem-scroll",
                Section { title: "ATTITUDE & HEADING",
                    div { class: "instr",
                        Attitude { pitch: t.pitch, roll: t.roll }
                        Rose { yaw: t.yaw }
                        div { class: "instr-kv",
                            Kv { label: "PITCH", value: format!("{:+05.1}\u{00B0}", t.pitch) }
                            Kv { label: "ROLL", value: format!("{:+05.1}\u{00B0}", t.roll) }
                            Kv { label: "YAW", value: format!("{:03.0}\u{00B0} {}", t.yaw, cardinal(t.yaw)) }
                        }
                    }
                }

                Section { title: "NAVIGATION", sub: t.fix.clone(),
                    Kv { label: "POSITION", value: fmt_latlon(t.lat, t.lon) }
                    Kv { label: "SATELLITES", value: format!("{} SV", t.sats), tone: "ok" }
                    Kv { label: "GROUND SPEED", value: format!("{spd:.1} km/h"), tone: spd_tone }
                    Kv { label: "MAST AZ / EL", value: format!("{:+04.0}\u{00B0} / {:+03.0}\u{00B0}", t.mast_az, t.mast_el) }
                }

                Section { title: "COMMS", sub: "C2 RF LINK",
                    div { class: "kv",
                        span { class: "k", "SIGNAL" }
                        span { class: "v {rf_tone}",
                            "{t.rf_dbm:.0} dBm"
                            span { class: "sig",
                                for k in 1..=5u8 {
                                    i { class: if k <= bars { "on" } else { "" }, style: "height:{k * 3 + 3}px" }
                                }
                            }
                        }
                    }
                    Spark { data: hist, lo: -110.0, hi: -40.0 }
                    Kv { label: "DATA RATE", value: format!("{:.1} Mb/s", t.data_mbps) }
                }

                Section { title: "POWER & THERMAL",
                    Battery { label: "UGV MAIN PACK", pct: t.batt_main }
                    Battery { label: "GCS RUGGED UNIT", pct: t.batt_gcs }
                    Gauge { label: "CORE TEMP", value: t.core_temp, unit: "\u{00B0}C", lo: 20.0, hi: 80.0, warn: 45.0, crit: 60.0 }
                    Gauge { label: "DRIVE TEMP", value: t.drive_temp, unit: "\u{00B0}C", lo: 20.0, hi: 80.0, warn: 45.0, crit: 60.0 }
                }

                Section { title: "MISSION",
                    Kv { label: "MISSION UPTIME", value: fmt_hms(t.uptime_s), tone: "ok" }
                    Kv { label: "TOTAL HOURS", value: fmt_hms(t.total_s) }
                }
            }
        }
    }
}
