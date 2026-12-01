use super::icons::{Ic, Icon};
use crate::platform::utc_now;
use crate::telemetry::{cardinal, fmt_pos, opt};
use crate::{AppState, CamState, Conn, Filter, HwState, Layout, NCAMS};
use dioxus::prelude::*;

/// Name / role of a channel: what the backend reports, else a neutral default.
pub fn cam_label(s: &AppState, i: usize) -> (String, String) {
    let hw = s.hw.read();
    let h = &hw[i];
    let name = if h.name.is_empty() { format!("CAM {}", i + 1) } else { h.name.clone() };
    (name, h.role.clone())
}

#[component]
pub fn CamerasPanel() -> Element {
    let s = use_context::<AppState>();
    let sel = (s.sel_cam)();
    let layout = (s.layout)();
    let filter = (s.filter)();
    let hud = (s.hud)();
    let n_live = s.cams.read().iter().filter(|c| c.state == CamState::Live).count();
    let sub = match s.conn() {
        Conn::Up => format!("{n_live} / {NCAMS} LIVE"),
        Conn::NoLink => "BACKEND NOT CONNECTED".to_string(),
        Conn::Starting => "CONNECTING\u{2026}".to_string(),
        Conn::Lost => "LINK LOST".to_string(),
    };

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

    // Drag a camera's title bar onto the main tile (MAIN+2) to make it the main camera.
    use_effect(move || {
        let mut ev = document::eval(DRAG_JS);
        spawn(async move {
            while let Ok(v) = ev.recv::<serde_json::Value>().await {
                let (Some(from), Some(to)) = (v["from"].as_u64(), v["to"].as_u64()) else { continue };
                let (from, to) = (from as usize, to as usize);
                let mut m = s.main_cam;
                let main = m();
                if to == main && from != main {
                    m.set(from);
                } else if from == main && to != main {
                    m.set(to);
                }
                let mut sc = s.sel_cam;
                sc.set(m());
            }
        });
    });

    rsx! {
        section { class: "panel cams-panel",
            div { class: "sect-h",
                span { class: "ttl", "SURVEILLANCE" }
                span { class: "sub", "{sub}" }
            }
            div { class: "cam-bar",
                div { class: "seg cam-sel",
                    for i in 0..NCAMS {
                        button {
                            class: if sel == i { "on" } else { "" },
                            aria_pressed: sel == i,
                            onclick: move |_| { let mut v = s.sel_cam; v.set(i); },
                            {cam_label(&s, i).0}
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
                                    aria_pressed: filter == f,
                                    onclick: move |_| { let mut v = s.filter; v.set(f); },
                                    "{label}"
                                }
                            }
                        }
                    }
                    button {
                        class: if hud { "tgl on" } else { "tgl" },
                        aria_pressed: hud,
                        onclick: move |_| { let mut v = s.hud; v.set(!hud); },
                        if hud { "HUD ON" } else { "HUD OFF" }
                    }
                    div { class: "seg hide-sm",
                        for (l , label) in [(Layout::Mosaic, "MAIN+2"), (Layout::Row, "3-UP"), (Layout::Single, "SINGLE")] {
                            button {
                                class: if layout == l { "on" } else { "" },
                                aria_pressed: layout == l,
                                onclick: move |_| { let mut v = s.layout; v.set(l); },
                                "{label}"
                            }
                        }
                    }
                }
            }

            div { class: "cams {layout_cls} {filter_cls}",
                for i in 0..NCAMS {
                    CamTile { key: "{i}", idx: i }
                }
            }
            if layout == Layout::Mosaic {
                div { class: "drag-hint hide-sm", Icon { name: Ic::Grip } "Drag a camera's title bar onto the large tile to make it the main camera" }
            }

            PhoneStrip {}
            PtzBar {}
        }
    }
}

/// What a tile can honestly show.
#[derive(Clone, PartialEq)]
enum TileState {
    Live,
    /// No picture: `crit` = fault (hatched, red), otherwise waiting (plain, amber).
    Panel { crit: bool, badge: &'static str, title: String, detail: String, hint: &'static str },
}

#[component]
fn CamTile(idx: usize) -> Element {
    let s = use_context::<AppState>();
    let (name, role) = cam_label(&s, idx);
    let stat = s.cams.read()[idx].clone();
    let hw = s.hw.read()[idx].clone();
    let conn = s.conn();
    let t = s.telem.read().clone();
    let hud = (s.hud)();
    let sel = (s.sel_cam)() == idx;
    let main = (s.main_cam)() == idx;
    let zoom = s.control.read().ptz(idx).zoom.max(1.0);

    let state = match conn {
        Conn::Starting => TileState::Panel { crit: false, badge: "CONNECTING", title: "CONNECTING\u{2026}".into(), detail: String::new(), hint: "Looking for the backend." },
        Conn::NoLink => TileState::Panel {
            crit: true,
            badge: "NO BACKEND",
            title: "BACKEND NOT CONNECTED".into(),
            detail: (s.link)().err,
            hint: "Set the backend address in Settings (the UGV computer, e.g. 192.168.0.130).",
        },
        Conn::Lost => TileState::Panel { crit: true, badge: "LINK LOST", title: "NO VIDEO \u{2014} BACKEND LINK LOST".into(), detail: String::new(), hint: "Video returns by itself when the backend is reachable again." },
        Conn::Up if hw.down() => TileState::Panel {
            crit: true,
            badge: if hw.state == HwState::Disconnected { "DISCONNECTED" } else { "CAMERA ERROR" },
            title: if hw.state == HwState::Disconnected { "CAMERA DISCONNECTED".into() } else { "CAMERA ERROR".into() },
            detail: hw.detail.clone(),
            hint: "Check the camera cable \u{2014} the feed returns automatically when the camera is back.",
        },
        Conn::Up if stat.state == CamState::Live => TileState::Live,
        Conn::Up if hw.state == HwState::Starting => TileState::Panel { crit: false, badge: "STARTING", title: "CAMERA STARTING".into(), detail: String::new(), hint: "Waiting for the first frames\u{2026}" },
        Conn::Up if !stat.err.is_empty() => TileState::Panel { crit: true, badge: "NO VIDEO", title: "NO VIDEO".into(), detail: stat.err.clone(), hint: "Reconnecting automatically." },
        Conn::Up => TileState::Panel { crit: false, badge: "ACQUIRING", title: "ACQUIRING VIDEO\u{2026}".into(), detail: String::new(), hint: "Opening the video stream." },
    };
    let live = state == TileState::Live;
    let show_hud = hud && live;

    // heading on the feed: CAM 2 = mast-relative, CAM 3 = reverse, else vehicle heading
    let hdg = t.yaw.map(|y| match idx {
        1 => (y + t.mast_az.unwrap_or(0.0)).rem_euclid(360.0),
        2 => (y + 180.0).rem_euclid(360.0),
        _ => y,
    });
    let hdg_txt = opt(hdg, |h| format!("HDG {:03.0}\u{00B0} {}", h, cardinal(h)));
    let pos = fmt_pos(&t);
    let zulu = utc_now().format("%H:%M:%SZ").to_string();
    let rng = opt(t.lrf_m, |r| format!("RNG {r:.0} m"));
    let ptz = s.control.read().ptz(idx);

    // meta_a = what the stream is, meta_b = link quality (hidden on narrow tiles)
    let (meta_a, meta_b) = match &state {
        TileState::Live => {
            let a = format!("{}\u{00D7}{} \u{00B7} {:.0} FPS \u{00B7} {:.1} Mb/s", stat.w, stat.h, stat.fps, stat.kbps as f64 / 1000.0);
            let mut b = String::new();
            if let Some(r) = stat.rtt_ms {
                b.push_str(&format!("RTT {r} ms"));
            }
            if let Some(j) = stat.jb_ms {
                b.push_str(&format!(" \u{00B7} JITTER BUF {j} ms"));
            }
            (a, b)
        }
        TileState::Panel { .. } => (String::new(), String::new()),
    };
    let (badge, badge_cls, dot, tile_cls) = match &state {
        TileState::Live => ("LIVE", "badge live", "dot", " live"),
        TileState::Panel { crit: true, badge, .. } => (*badge, "badge crit", "dot bad", " down"),
        TileState::Panel { badge, .. } => (*badge, "badge warn", "dot warn", " wait"),
    };
    let cls = format!("tile cam{}{}{}{}", idx + 1, if sel { " sel" } else { "" }, if main { " main" } else { "" }, tile_cls);
    let vstyle = if zoom > 1.001 { format!("transform: scale({zoom:.2})") } else { String::new() };

    rsx! {
        div { class: "{cls}",
            role: "button",
            tabindex: "0",
            "data-cam": "{idx}",
            "data-name": "{name}",
            aria_pressed: sel,
            aria_label: "{name} {role}: {badge}",
            onclick: move |_| { let mut v = s.sel_cam; v.set(idx); },
            ondoubleclick: move |_| { let (mut m, mut v) = (s.main_cam, s.sel_cam); m.set(idx); v.set(idx); },
            onkeydown: move |e: KeyboardEvent| if e.key() == Key::Enter || e.key() == Key::Character(" ".into()) { let mut v = s.sel_cam; v.set(idx); },
            div { class: "tile-head", title: "Drag onto the large tile to make this the main camera",
                span { class: "t-grip", Icon { name: Ic::Grip } }
                span { class: "t-id", i { class: "{dot}" } "{name}" }
                span { class: "t-role", "{role}" }
                span { class: "t-meta", span { "{meta_a}" } if !meta_b.is_empty() { span { class: "m2", "{meta_b}" } } }
                span { class: "{badge_cls}", "{badge}" }
            }
            div { class: "tile-view",
                video { id: "cam-video-{idx}", class: "stream", style: "{vstyle}", autoplay: true, muted: true, "playsinline": "true", "disablepictureinpicture": "true" }

                if let TileState::Panel { crit, title, detail, hint, .. } = &state {
                    div { class: if *crit { "nosig" } else { "nosig warn" },
                        svg { class: "nosig-ico", "viewBox": "0 0 48 48", fill: "none", "stroke-width": "2.4", "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true",
                            path { d: "M6 15h22a3 3 0 0 1 3 3v12a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V18a3 3 0 0 1 3-3z" }
                            path { d: "M31 21l12-6v18l-12-6" }
                            if *crit {
                                path { d: "M5 6l38 36", class: "slash" }
                            }
                        }
                        div { class: "nosig-t", "{title}" }
                        div { class: "nosig-n", if role.is_empty() { "{name}" } else { "{name} \u{00B7} {role}" } }
                        if !detail.is_empty() {
                            div { class: "nosig-d", "{detail}" }
                        }
                        div { class: "nosig-h", "{hint}" }
                    }
                }
                if show_hud {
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
                        div { class: "hud-bl",
                            span { "{pos}" }
                            span { "{zulu}" }
                        }
                        div { class: "hud-br",
                            span { "PAN {ptz.pan:+.0}\u{00B0}  TILT {ptz.tilt:+.0}\u{00B0}" }
                            if zoom > 1.001 { span { class: "zoom-tag", "DIGITAL ZOOM {zoom:.2}\u{00D7}" } } else { span { "{rng}" } }
                        }
                    }
                }
            }
        }
    }
}

/// Compact key-values under the camera on phones (the telemetry tab has the rest).
#[component]
fn PhoneStrip() -> Element {
    let s = use_context::<AppState>();
    let t = s.telem.read().clone();
    let spd = if (s.estop)() { Some(0.0) } else { t.speed_kmh };
    rsx! {
        div { class: "phone-strip",
            div { span { "RF" } b { {opt(t.rf_dbm, |r| format!("{r:.0} dBm"))} } }
            div { span { "BATT" } b { {opt(t.batt_main, |b| format!("{b:.0}%"))} } }
            div { span { "HDG" } b { {opt(t.yaw, |y| format!("{y:03.0}\u{00B0}"))} } }
            div { span { "SPD" } b { {opt(spd, |v| format!("{v:.1} km/h"))} } }
        }
    }
}

/// Pan / tilt / zoom of the SELECTED camera (WebSocket {"cmd":"ptz","cam":N,"action":…}).
#[component]
fn PtzBar() -> Element {
    let s = use_context::<AppState>();
    let cam = (s.sel_cam)();
    let up = s.can_send();
    let estop = (s.estop)();
    let move_off = estop || !up;
    let p = s.control.read().ptz(cam);
    let (name, _) = cam_label(&s, cam);
    let t = s.telem.read().clone();

    rsx! {
        div { class: "ptz",
            div { class: "ptz-read",
                span { class: "ptz-cam", b { "{name}" } }
                span { "PAN " b { "{p.pan:+.0}\u{00B0}" } }
                span { "TILT " b { "{p.tilt:+.0}\u{00B0}" } }
                span { "ZOOM " b { "{p.zoom:.2}\u{00D7}" } }
                if t.mast_az.is_some() || t.lrf_m.is_some() {
                    span { class: "hide-sm", "MAST " b { {opt(t.mast_az, |a| format!("{a:+.0}\u{00B0}"))} " / " {opt(t.mast_el, |e| format!("{e:+.0}\u{00B0}"))} } }
                    span { class: "hide-sm", "LRF " b { {opt(t.lrf_m, |r| format!("{r:.0} m"))} } }
                }
            }
            div { class: if move_off { "ptz-btns off" } else { "ptz-btns" },
                button { disabled: move_off, title: if estop { "Inhibited while E-STOP is latched" } else { "" }, aria_label: "Pan left", onclick: move |_| s.ptz_action("pan_left"), Icon { name: Ic::Left } "PAN" }
                button { disabled: move_off, aria_label: "Pan right", onclick: move |_| s.ptz_action("pan_right"), "PAN" Icon { name: Ic::Right } }
                button { disabled: move_off, aria_label: "Tilt up", onclick: move |_| s.ptz_action("tilt_up"), "TILT" Icon { name: Ic::Up } }
                button { disabled: move_off, aria_label: "Tilt down", onclick: move |_| s.ptz_action("tilt_down"), "TILT" Icon { name: Ic::Down } }
                button { class: "alt", disabled: !up || p.zoom <= 1.0, aria_label: "Zoom out", onclick: move |_| s.ptz_action("zoom_out"), "ZOOM" Icon { name: Ic::Minus } }
                button { class: "alt", disabled: !up || p.zoom >= 8.0, aria_label: "Zoom in", onclick: move |_| s.ptz_action("zoom_in"), "ZOOM" Icon { name: Ic::Plus } }
                button { class: "dim", disabled: !up, aria_label: "Pan, tilt and zoom back to zero", onclick: move |_| s.ptz_action("home"), Icon { name: Ic::Zero } "HOME" }
            }
        }
    }
}

/// Pointer-driven drag (works with touch): drag a tile's title bar onto another tile.
const DRAG_JS: &str = r#"
(function () {
  if (window.__camDrag) document.removeEventListener('pointerdown', window.__camDrag, true);
  const clear = () => { document.querySelectorAll('.tile.drop,.tile.dragging').forEach((x) => x.classList.remove('drop', 'dragging')); };
  window.__camDrag = (e) => {
    const head = e.target.closest('.cams.mosaic .tile .tile-head');
    if (!head || e.button > 0) return;
    const tile = head.closest('.tile');
    const from = +tile.dataset.cam;
    let ghost = null, over = null;
    const sx = e.clientX, sy = e.clientY;
    try { head.setPointerCapture(e.pointerId); } catch (_) {}
    const move = (ev) => {
      if (!ghost) {
        if (Math.hypot(ev.clientX - sx, ev.clientY - sy) < 10) return;
        ghost = document.createElement('div');
        ghost.className = 'drag-ghost';
        ghost.textContent = tile.dataset.name || ('CAM ' + (from + 1));
        document.body.appendChild(ghost);
        tile.classList.add('dragging');
      }
      ghost.style.left = ev.clientX + 'px'; ghost.style.top = ev.clientY + 'px';
      const el = document.elementFromPoint(ev.clientX, ev.clientY);
      const tgt = el && el.closest('.cams.mosaic .tile');
      document.querySelectorAll('.tile.drop').forEach((x) => x.classList.remove('drop'));
      over = tgt && tgt !== tile ? tgt : null;
      if (over) over.classList.add('drop');
    };
    const end = () => {
      head.removeEventListener('pointermove', move);
      head.removeEventListener('pointerup', end);
      head.removeEventListener('pointercancel', end);
      if (ghost) { ghost.remove(); if (over) dioxus.send({ from, to: +over.dataset.cam }); }
      clear();
    };
    head.addEventListener('pointermove', move);
    head.addEventListener('pointerup', end);
    head.addEventListener('pointercancel', end);
  };
  document.addEventListener('pointerdown', window.__camDrag, true);
})();
"#;
