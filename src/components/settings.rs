use crate::{AppState, Theme};

const VERSION: &str = env!("CARGO_PKG_VERSION");
use dioxus::prelude::*;

#[component]
pub fn SettingsDialog() -> Element {
    let s = use_context::<AppState>();
    let link = (s.link)();
    let mut url = s.backend_url;

    let (status, cls) = if link.up {
        (format!("CONNECTED \u{00B7} {}", link.base), "ok")
    } else if !link.err.is_empty() {
        ("NOT CONNECTED".to_string(), "crit")
    } else if !link.want.is_empty() {
        (format!("CONNECTING \u{00B7} {}\u{2026}", link.want), "warn")
    } else {
        ("NO BACKEND FOUND \u{00B7} local simulation".to_string(), "warn")
    };

    rsx! {
        div { class: "modal", onclick: move |_| { let mut o = s.settings; o.set(false); },
            div { class: "dialog", role: "dialog", onclick: move |e| e.stop_propagation(),
                div { class: "dlg-h", span { "CONSOLE SETTINGS" } button { class: "x", onclick: move |_| { let mut o = s.settings; o.set(false); }, "\u{2715}" } }
                div { class: "dlg-b",
                    label { "THEME" }
                    div { class: "theme-pick",
                        for t in Theme::ALL {
                            button {
                                class: if (s.theme)() == t { "on" } else { "" },
                                onclick: move |_| s.set_theme(t),
                                i { class: "sw {t.key()}" }
                                span { class: "tp-l", {t.key().to_uppercase()} }
                            }
                        }
                    }
                    label { "BACKEND ADDRESS" }
                    input {
                        r#type: "text",
                        placeholder: "laptop IP, e.g. 192.168.1.20  (empty = auto-detect)",
                        value: "{url}",
                        autocomplete: "off",
                        spellcheck: "false",
                        oninput: move |e| url.set(e.value()),
                    }
                    p { class: "hint", "Just the laptop IP is enough - http:// and port 8088 are added. Video uses WebRTC over UDP 50000-50200; telemetry and commands use port 8088." }
                    div { class: "kvline", span { "STATUS" } b { class: "{cls}", "{status}" } }
                    if !link.up && !link.err.is_empty() {
                        p { class: "diag", "{link.err}" }
                    }
                    div { class: "kvline", span { "TELEMETRY SOURCE" } b { "{link.source}" } }
                }
                div { class: "dlg-f",
                    span { class: "ver", "VAJRA C2 \u{00B7} v{VERSION}" }
                    button {
                        class: "primary",
                        onclick: move |_| {
                            let raw = url();
                            let v = serde_json::to_string(&raw).unwrap_or_else(|_| "\"\"".into());
                            let _ = document::eval(&format!("window.c2 && window.c2.setBackend({v})"));
                            // show "CONNECTING ..." right away; the link layer reports the outcome
                            let mut l = s.link;
                            l.set(crate::Link { want: raw.trim().to_string(), ..Default::default() });
                        },
                        "SAVE & CONNECT"
                    }
                    button { onclick: move |_| { let mut o = s.settings; o.set(false); }, "CLOSE" }
                }
            }
        }
    }
}
