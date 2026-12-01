//! Side rail: CONSOLE · OPERATOR HUD · UGV SYSTEM · LOGS · SETTINGS (a top strip on phones).

use super::icons::{Ic, Icon};
use crate::{AppState, Conn, Page};
use dioxus::prelude::*;
use serde_json::json;

#[component]
pub fn Rail() -> Element {
    let s = use_context::<AppState>();
    let page = (s.page)();
    let kv = s.kv.read();
    // operator HUD badge: board + controller state at a glance
    let hud_dot = if !kv.available {
        ""
    } else if kv.ctl.operator_estop {
        "crit"
    } else if kv.link.connected() && kv.pad.connected {
        "ok"
    } else {
        "warn"
    };
    drop(kv);
    let sys_hot = s.system.read().as_ref().and_then(|x| x.max_temp_c).map(|t| t >= 80.0).unwrap_or(false);
    let up = s.conn() == Conn::Up;

    let go = move |p: Page| {
        let mut pg = s.page;
        if pg() == p {
            return;
        }
        // live backend logs only while the LOGS page is open
        if p == Page::Logs {
            s.send_cmd(json!({"cmd":"logs","enabled":true}));
            let _ = document::eval("window.c2 && window.c2.logsBacklog(1500)");
        } else if pg() == Page::Logs {
            s.send_cmd(json!({"cmd":"logs","enabled":false}));
        }
        pg.set(p);
    };

    rsx! {
        nav { class: "rail", aria_label: "Pages",
            for (p , ic , label , dot) in [
                (Page::Console, Ic::Cam, "CONSOLE", ""),
                (Page::Hud, Ic::Pad, "OPERATOR HUD", hud_dot),
                (Page::System, Ic::Cpu, "UGV SYSTEM", if sys_hot { "crit" } else { "" }),
                (Page::Logs, Ic::Logs, "LOGS", ""),
            ] {
                button {
                    class: if page == p { "on" } else { "" },
                    aria_pressed: page == p,
                    disabled: !up && matches!(p, Page::Logs),
                    title: "{label}",
                    onclick: move |_| go(p),
                    Icon { name: ic }
                    span { "{label}" }
                    if !dot.is_empty() { i { class: "rail-dot {dot}" } }
                }
            }
            button {
                class: "rail-end",
                title: "Console settings",
                onclick: move |_| { let mut o = s.settings; o.set(true); },
                Icon { name: Ic::Gear }
                span { "SETTINGS" }
            }
        }
    }
}
