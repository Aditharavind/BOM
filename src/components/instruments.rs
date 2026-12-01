//! Small SVG instruments. Colours are fixed (they read the same in every theme, like a real cockpit).

use dioxus::prelude::*;

/// Artificial horizon.
#[component]
pub fn Attitude(pitch: f64, roll: f64, #[props(default = true)] known: bool) -> Element {
    let tf = format!("rotate({:.1}) translate(0 {:.1})", -roll, pitch * 1.6);
    let ladder: Vec<f64> = [-20.0, -10.0, 10.0, 20.0].iter().map(|p: &f64| -p * 1.6).collect();
    rsx! {
        div { class: if known { "inst" } else { "inst unknown" }, title: if known { "Attitude" } else { "Attitude: no data" },
            svg { "viewBox": "-50 -50 100 100",
                g { transform: "{tf}",
                    rect { x: "-160", y: "-320", width: "320", height: "320", fill: "#2b4b69" }
                    rect { x: "-160", y: "0", width: "320", height: "320", fill: "#5b4730" }
                    line { x1: "-160", y1: "0", x2: "160", y2: "0", stroke: "#fff", "stroke-width": "0.7" }
                    for y in ladder {
                        line { x1: "-9", y1: "{y}", x2: "9", y2: "{y}", stroke: "#fff", "stroke-width": "0.5" }
                    }
                }
                path { d: "M-24 0 H-9 L-5 4 M24 0 H9 L5 4", stroke: "#ffcf3a", "stroke-width": "1.7", fill: "none" }
                circle { r: "1.5", fill: "#ffcf3a" }
                path { d: "M0 -47 L-3.2 -41.5 H3.2 Z", fill: "#fff" }
            }
        }
    }
}

/// Compass card: rotates under a fixed lubber line.
#[component]
pub fn Rose(yaw: f64, #[props(default = true)] known: bool) -> Element {
    let tf = format!("rotate({:.1})", -yaw);
    let ticks: Vec<(i32, f64)> = (0..36)
        .map(|k| (k * 10, if k % 3 == 0 { 7.0 } else { 3.5 }))
        .collect();
    let labels = [(0, "N"), (90, "E"), (180, "S"), (270, "W")];
    let txt = if known { format!("{:03.0}\u{00B0}", yaw) } else { "\u{2014}".to_string() };
    rsx! {
        div { class: if known { "inst" } else { "inst unknown" }, title: if known { "Heading" } else { "Heading: no data" },
            svg { "viewBox": "-50 -50 100 100",
                circle { r: "47", class: "rose-bg" }
                g { transform: "{tf}",
                    for (d , len) in ticks {
                        line { x1: "0", y1: "-46", x2: "0", y2: "{-46.0 + len}", transform: "rotate({d})", class: "rose-tick" }
                    }
                    for (d , l) in labels {
                        text { x: "0", y: "-30", "text-anchor": "middle", "font-size": "9", transform: "rotate({d})", class: "rose-lbl", "{l}" }
                    }
                }
                path { d: "M0 -49 L-3.4 -43 H3.4 Z", class: "rose-ptr" }
                text { x: "0", y: "5", "text-anchor": "middle", "font-size": "11", class: "rose-num", "{txt}" }
            }
        }
    }
}

/// Trend line for the last N samples.
#[component]
pub fn Spark(data: Vec<f32>, lo: f32, hi: f32) -> Element {
    let n = data.len().max(2) as f32;
    let pts: Vec<String> = data
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = i as f32 * 120.0 / (n - 1.0);
            let y = 26.0 - ((v - lo) / (hi - lo)).clamp(0.0, 1.0) * 24.0;
            format!("{x:.1},{y:.1}")
        })
        .collect();
    let pts = pts.join(" ");
    rsx! {
        svg { class: "spark", "viewBox": "0 0 120 28", "preserveAspectRatio": "none",
            line { x1: "0", y1: "14", x2: "120", y2: "14", class: "spark-grid" }
            polyline { points: "{pts}", fill: "none", "stroke-width": "1.4", "vector-effect": "non-scaling-stroke" }
        }
    }
}
