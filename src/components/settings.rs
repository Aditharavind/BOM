use super::icons::{Ic, Icon};
use crate::{AppState, Conn, Theme};
use dioxus::prelude::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[component]
pub fn SettingsDialog() -> Element {
    let s = use_context::<AppState>();
    let link = (s.link)();
    let mut url = s.backend_url;

    let (status, cls) = match s.conn() {
        Conn::Up => (format!("CONNECTED \u{00B7} {}", link.base), "ok"),
        Conn::Lost => ("LINK LOST \u{00B7} RECONNECTING\u{2026}".to_string(), "crit"),
        Conn::NoLink => ("BACKEND NOT CONNECTED".to_string(), "crit"),
        Conn::Starting => (format!("CONNECTING \u{00B7} {}\u{2026}", if link.want.is_empty() { "AUTO" } else { &link.want }), "warn"),
    };
    let source = match (link.up, link.source.as_str()) {
        (false, _) => "\u{2014}",
        (true, "vehicle") => "VEHICLE (LIVE)",
        (true, "stale") => "VEHICLE (SILENT, FROZEN)",
        (true, _) => "NONE YET (cameras only)",
    };
    let close = move || {
        let mut o = s.settings;
        o.set(false);
    };

    rsx! {
        div { class: "modal",
            onclick: move |_| close(),
            onkeydown: move |e: KeyboardEvent| if e.key() == Key::Escape { close() },
            div { class: "dialog", role: "dialog", aria_modal: "true", aria_labelledby: "dlg-title", tabindex: "-1",
                onmounted: move |e| async move { let _ = e.set_focus(true).await; },
                onclick: move |e| e.stop_propagation(),
                div { class: "dlg-h", span { id: "dlg-title", "CONSOLE SETTINGS" } button { class: "x", aria_label: "Close settings", onclick: move |_| close(), Icon { name: Ic::Close } } }
                div { class: "dlg-b",
                    label { "THEME" }
                    div { class: "theme-pick",
                        for t in Theme::ALL {
                            button {
                                class: if (s.theme)() == t { "on" } else { "" },
                                aria_pressed: (s.theme)() == t,
                                title: "{t.label()}",
                                onclick: move |_| s.set_theme(t),
                                i { class: "sw {t.key()}" }
                                span { class: "tp-l", {t.key().to_uppercase()} }
                            }
                        }
                    }
                    label { "BACKEND ADDRESS" }
                    input {
                        r#type: "text",
                        placeholder: "UGV computer IP, e.g. 192.168.0.130  (empty = auto-detect)",
                        value: "{url}",
                        autocomplete: "off",
                        spellcheck: "false",
                        oninput: move |e| url.set(e.value()),
                    }
                    p { class: "hint", "Just the IP is enough \u{2014} http:// and port 8088 are added. Telemetry and commands use port 8088; video uses WebRTC over UDP 50000-50200." }
                    div { class: "kvline", span { "STATUS" } b { class: "{cls}", "{status}" } }
                    if !link.up && !link.err.is_empty() {
                        p { class: "diag", "{link.err}" }
                    }
                    div { class: "kvline", span { "VEHICLE DATA" } b { "{source}" } }
                    if link.up {
                        div { class: "kvline", span { "API (SWAGGER)" } b { a { href: "{link.base}/swagger-ui/", target: "_blank", "{link.base}/swagger-ui/" } } }
                    }
                }
                div { class: "dlg-f",
                    span { class: "ver", "KAVACH C2 \u{00B7} v{VERSION}" }
                    button {
                        class: "primary",
                        onclick: move |_| {
                            let raw = url();
                            let v = serde_json::to_string(&raw).unwrap_or_else(|_| "\"\"".into());
                            let _ = document::eval(&format!("window.c2 && window.c2.setBackend({v})"));
                            // show "CONNECTING ..." right away; the link layer reports the outcome
                            s.reset_link(raw.trim().to_string());
                        },
                        "SAVE & CONNECT"
                    }
                    button { onclick: move |_| close(), "CLOSE" }
                }
            }
        }
    }
}
