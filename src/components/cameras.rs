use crate::platform::utc_now;
use crate::telemetry::{cardinal, fmt_latlon};
use crate::{AppState, CamState, Filter, HwState, Layout};
use dioxus::prelude::*;

pub struct Camera {
    pub name: &'static str,
    pub role: &'static str,
    /// Nominal mode shown while the camera is not streaming (SIM).
    pub nominal: &'static str,
}

pub const CAMERAS: [Camera; 3] = [
    Camera { name: "CAM 1", role: "FRONT EO", nominal: "1920\u{00D7}1080 \u{00B7} 30 FPS" },
    Camera { name: "CAM 2", role: "MAST PTZ", nominal: "1920\u{00D7}1080 \u{00B7} 30 FPS" },
    Camera { name: "CAM 3", role: "REAR", nominal: "1920\u{00D7}1080 \u{00B7} 30 FPS" },
];

#[component]
pub fn CamerasPanel() -> Element {
    let s = use_context::<AppState>();
    let sel = (s.sel_cam)();
    let layout = (s.layout)();
    let filter = (s.filter)();
    let hud = (s.hud)();

    let layout_cls = match layout {
        Layout::Mosaic => "mosaic",
        Layout::Row => "row",
        Layout::Single => "single",
    };
    let filter_cls = match filter {
        Filter::EoDay => "f-eo",
        Filter::IrThermal => "f-ir",
        Filter::NvgGreen => "f-nvg",
    };

    rsx! {
        section { class: "panel cams-panel",
            div { class: "sect-h",
                span { class: "ttl", "SURVEILLANCE" }
                span { class: "sub", "3 CHANNELS \u{00B7} H.264 \u{00B7} WEBRTC / UDP" }
            }
            div { class: "cam-bar",
                div { class: "seg cam-sel",
                    for (i , c) in CAMERAS.iter().enumerate() {
                        button {
                            class: if sel == i { "on" } else { "" },
                            onclick: move |_| { let mut v = s.sel_cam; v.set(i); },
                            "{c.name}"
                        }
                    }
                }
                div { class: "cam-opts",
                    div { class: "opt-grp",
                        span { class: "opt-lbl", "DISPLAY" }
                        div { class: "seg",
                            for (f , label) in [(Filter::EoDay, "DAY"), (Filter::IrThermal, "MONO"), (Filter::NvgGreen, "NVG")] {
                                button {
                                    class: if filter == f { "on" } else { "" },
                                    onclick: move |_| { let mut v = s.filter; v.set(f); },
                                    "{label}"
                                }
                            }
                        }
                    }
                    button {
                        class: if hud { "tgl on" } else { "tgl" },
                        onclick: move |_| { let mut v = s.hud; v.set(!hud); },
                        if hud { "HUD ON" } else { "HUD OFF" }
                    }
                    div { class: "seg hide-sm",
                        for (l , label) in [(Layout::Mosaic, "MAIN+2"), (Layout::Row, "3-UP"), (Layout::Single, "SINGLE")] {
                            button {
                                class: if layout == l { "on" } else { "" },
                                onclick: move |_| { let mut v = s.layout; v.set(l); },
                                "{label}"
                            }
                        }
                    }
                }
            }

            div { class: "cams {layout_cls} {filter_cls}",
                for i in 0..CAMERAS.len() {
                    CamTile { key: "{i}", idx: i }
                }
            }

            PhoneStrip {}
            PtzBar {}
        }
    }
}

#[component]
fn CamTile(idx: usize) -> Element {
    let s = use_context::<AppState>();
    let cam = &CAMERAS[idx];
    let stat = s.cams.read()[idx].clone();
    let hw = s.hw.read()[idx].clone();
    let link_up = s.link.read().up;
    // what the BACKEND says about the camera itself (only meaningful while connected)
    let down = link_up && hw.down();
    let starting = link_up && hw.state == HwState::Starting && stat.state != CamState::Live;
    let t = s.telem.read();
    let hud = (s.hud)();
    let sel = (s.sel_cam)() == idx;
    let live = stat.state == CamState::Live;
    let sim = stat.state == CamState::Sim;

    // heading shown on the feed: CAM1 = vehicle heading, CAM2 = mast-relative, CAM3 = reverse
    let hdg = match idx {
        1 => (t.yaw + t.mast_az).rem_euclid(360.0),
        2 => (t.yaw + 180.0).rem_euclid(360.0),
        _ => t.yaw,
    };
    let hdg_txt = format!("HDG {:03.0}\u{00B0} {}", hdg, cardinal(hdg));
    let pos = fmt_latlon(t.lat, t.lon);
    let zulu = utc_now().format("%H:%M:%SZ").to_string();
    let rng = format!("RNG {:.0} m", t.lrf_m);
    let zoom = format!("ZOOM {:.1}\u{00D7}", t.zoom);
    let mast = format!("AZ {:+04.0}\u{00B0}  EL {:+03.0}\u{00B0}", t.mast_az, t.mast_el);
    let trk = format!("TRK-01  {:.0} m", t.lrf_m);
    drop(t);

    // meta_a = what the stream is, meta_b = link quality (hidden on narrow tiles)
    let (meta_a, meta_b) = match stat.state {
        CamState::Live => {
            let a = format!("{}\u{00D7}{} \u{00B7} {:.0} FPS \u{00B7} {:.1} Mb/s", stat.w, stat.h, stat.fps, stat.kbps as f64 / 1000.0);
            let mut b = String::new();
            if let Some(r) = stat.rtt_ms {
                b.push_str(&format!("RTT {r} ms"));
            }
            if let Some(j) = stat.jb_ms {
                b.push_str(&format!(" \u{00B7} JB {j} ms"));
            }
            (a, b)
        }
        CamState::Connecting => ("NEGOTIATING\u{2026}".to_string(), String::new()),
        CamState::Sim => (cam.nominal.to_string(), String::new()),
    };
    let failed = stat.state == CamState::Sim && !stat.err.is_empty() && !down && !starting;
    let (badge, badge_cls) = match stat.state {
        _ if down && hw.state == HwState::Disconnected => ("DISCONNECTED", "badge crit"),
        _ if down => ("CAMERA ERROR", "badge crit"),
        _ if starting => ("STARTING", "badge warn"),
        CamState::Live => ("LIVE", "badge live"),
        CamState::Connecting => ("LINK\u{2026}", "badge warn"),
        CamState::Sim if failed => ("NO VIDEO", "badge crit"),
        CamState::Sim => ("SIM", "badge sim"),
    };
    let sim_text = if failed {
        format!("NO VIDEO \u{2014} {}", stat.err)
    } else {
        "SIMULATED FEED \u{2014} NO STREAM".to_string()
    };
    let (meta_a, meta_b) = if down {
        (hw.detail.to_uppercase(), String::new())
    } else if starting {
        ("CAMERA STARTING\u{2026}".to_string(), String::new())
    } else {
        (meta_a, meta_b)
    };
    let dot = if down { "dot bad" } else if starting || stat.state == CamState::Connecting { "dot warn" } else if live { "dot" } else { "dot idle" };
    let cls = format!(
        "tile cam{}{}{}{}",
        idx + 1,
        if sel { " sel" } else { "" },
        if live && !down { " live" } else { "" },
        if down { " down" } else if starting { " starting" } else { "" }
    );

    rsx! {
        div { class: "{cls}", onclick: move |_| { let mut v = s.sel_cam; v.set(idx); },
            div { class: "tile-head",
                span { class: "t-id", i { class: "{dot}" } "{cam.name}" }
                span { class: "t-role", "{cam.role}" }
                span { class: "t-meta", span { "{meta_a}" } if !meta_b.is_empty() { span { class: "m2", "{meta_b}" } } }
                span { class: "{badge_cls}", "{badge}" }
            }
            div { class: "tile-view",
                // placeholder scene, shown until a real stream is playing
                div { class: "feed",
                    div { class: "sky" }
                    div { class: "hills" }
                    div { class: "road" }
                    if idx == 0 {
                        div { class: "bldg", i {} i {} }
                    }
                    if idx == 2 {
                        div { class: "lane l" }
                        div { class: "lane r" }
                    }
                }
                video { id: "cam-video-{idx}", class: "stream", autoplay: true, muted: true, "playsinline": "true", "disablepictureinpicture": "true" }
                div { class: "scan" }

                if down || starting {
                    div { class: if down { "nosig" } else { "nosig warn" },
                        svg { class: "nosig-ico", "viewBox": "0 0 48 48", fill: "none", "stroke-width": "2.4", "stroke-linecap": "round", "stroke-linejoin": "round",
                            path { d: "M6 15h22a3 3 0 0 1 3 3v12a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V18a3 3 0 0 1 3-3z" }
                            path { d: "M31 21l12-6v18l-12-6" }
                            if down {
                                path { d: "M5 6l38 36", class: "slash" }
                            }
                        }
                        div { class: "nosig-t",
                            if hw.state == HwState::Disconnected { "CAMERA DISCONNECTED" } else if down { "CAMERA ERROR" } else { "CAMERA STARTING" }
                        }
                        div { class: "nosig-n", "{cam.name} \u{00B7} {cam.role}" }
                        if down && !hw.detail.is_empty() {
                            div { class: "nosig-d", "{hw.detail}" }
                        }
                        div { class: "nosig-h",
                            if down { "Check the camera cable \u{2014} the feed returns automatically when the camera is back." } else { "Waiting for the first frames\u{2026}" }
                        }
                    }
                }
                if hud && !down && !starting {
                    div { class: "hud",
                        i { class: "cn tl" }
                        i { class: "cn tr" }
                        i { class: "cn bl" }
                        i { class: "cn br" }
                        svg { class: "xhair", "viewBox": "-50 -50 100 100",
                            path { d: "M-42 0 H-9 M9 0 H42 M0 -42 V-9 M0 9 V42", fill: "none", "stroke-width": "0.9" }
                            path { d: "M-24 -2 V2 M24 -2 V2 M-2 -24 H2 M-2 24 H2", fill: "none", "stroke-width": "0.7" }
                            circle { r: "1.1" }
                        }
                        div { class: "hud-tc", span { "{hdg_txt}" } }
                        div { class: "hud-tr", i { class: "rec" } "REC" }
                        div { class: "hud-bl",
                            span { "{pos}" }
                            span { "{zulu}" }
                        }
                        div { class: "hud-br",
                            if idx == 1 {
                                span { "{mast}" }
                                span { "{zoom}" }
                            } else {
                                span { "{rng}" }
                            }
                        }
                        if idx == 1 && sim {
                            div { class: "trk", span { "{trk}" } }
                        }
                    }
                }
                if sim && !down && !starting {
                    div { class: if failed { "sim-mark crit" } else { "sim-mark" }, "{sim_text}" }
                }
            }
        }
    }
}

/// Compact key-values under the camera on phones (the telemetry tab has the rest).
#[component]
fn PhoneStrip() -> Element {
    let s = use_context::<AppState>();
    let t = s.telem.read();
    let spd = if (s.estop)() { 0.0 } else { t.speed_kmh };
    rsx! {
        div { class: "phone-strip",
            div { span { "RF" } b { "{t.rf_dbm:.0} dBm" } }
            div { span { "BATT" } b { "{t.batt_main:.0}%" } }
            div { span { "HDG" } b { "{t.yaw:03.0}\u{00B0}" } }
            div { span { "SPD" } b { "{spd:.1} km/h" } }
        }
    }
}

#[component]
fn PtzBar() -> Element {
    let s = use_context::<AppState>();
    let t = s.telem.read();
    let inhibited = (s.estop)();
    let (az, el, zoom, lrf) = (t.mast_az, t.mast_el, t.zoom, t.lrf_m);
    drop(t);

    rsx! {
        div { class: "ptz",
            div { class: "ptz-read",
                span { "MAST AZ " b { "{az:+04.0}\u{00B0}" } }
                span { "EL " b { "{el:+03.0}\u{00B0}" } }
                span { "OPTICAL " b { "{zoom:.1}\u{00D7}" } }
                span { "LRF " b { "{lrf:.0} m" } }
            }
            div { class: if inhibited { "ptz-btns off" } else { "ptz-btns" },
                button { onclick: move |_| s.ptz(|t| t.mast_az = (t.mast_az - 5.0).max(-180.0)), "PAN \u{25C0}" }
                button { onclick: move |_| s.ptz(|t| t.mast_az = (t.mast_az + 5.0).min(180.0)), "PAN \u{25B6}" }
                button { onclick: move |_| s.ptz(|t| t.mast_el = (t.mast_el + 2.0).min(60.0)), "TILT \u{25B2}" }
                button { onclick: move |_| s.ptz(|t| t.mast_el = (t.mast_el - 2.0).max(-30.0)), "TILT \u{25BC}" }
                button { class: "alt", onclick: move |_| s.ptz(|t| t.zoom = (t.zoom - 0.5).max(1.0)), "ZOOM \u{2212}" }
                button { class: "alt", onclick: move |_| s.ptz(|t| t.zoom = (t.zoom + 0.5).min(30.0)), "ZOOM +" }
                button { class: "dim", onclick: move |_| s.ptz(|t| { t.mast_az = 0.0; t.mast_el = 0.0; t.zoom = 1.0; }), "ZERO" }
            }
        }
    }
}
