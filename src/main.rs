mod components;
mod hud;
mod platform;
mod state;
mod telemetry;

use components::{CamerasPanel, EstopOverlay, Footer, Header, LogsPage, PhoneTabs, Rail, SettingsDialog, SystemPage, TelemetryPanel};
use dioxus::prelude::*;
pub use state::*;

const MAIN_CSS: Asset = asset!("/assets/main.css");
const HUD_CSS: Asset = asset!("/assets/hud.css");
const F_BARLOW_500: Asset = asset!("/assets/fonts/BarlowCondensed-500.woff2");
const F_BARLOW_600: Asset = asset!("/assets/fonts/BarlowCondensed-600.woff2");
const F_BARLOW_700: Asset = asset!("/assets/fonts/BarlowCondensed-700.woff2");
const F_MONO_400: Asset = asset!("/assets/fonts/PlexMono-400.woff2");
const F_MONO_600: Asset = asset!("/assets/fonts/PlexMono-600.woff2");

/// Browser-side WebRTC + WebSocket link layer (see assets/c2_link.js).
const LINK_JS: &str = include_str!("../assets/c2_link.js");

fn main() {
    dioxus::launch(App);
}

fn font_faces() -> String {
    let f = |fam: &str, w: u16, a: Asset| {
        format!("@font-face{{font-family:'{fam}';font-weight:{w};font-style:normal;font-display:swap;src:url({a}) format('woff2');}}")
    };
    [
        f("Barlow Condensed", 500, F_BARLOW_500),
        f("Barlow Condensed", 600, F_BARLOW_600),
        f("Barlow Condensed", 700, F_BARLOW_700),
        f("Plex Mono", 400, F_MONO_400),
        f("Plex Mono", 600, F_MONO_600),
    ]
    .join("\n")
}

#[component]
fn App() -> Element {
    let state = use_context_provider(AppState::new);

    // Link layer: backend discovery, WebSocket (telemetry / control / system / logs), WebRTC video,
    // and the operator HUD engine of the Android app. Events arrive here.
    use_future(move || async move {
        let mut ev = document::eval(LINK_JS);
        while let Ok(v) = ev.recv::<serde_json::Value>().await {
            state.on_link_event(v);
        }
    });

    // 4 Hz housekeeping: clock / ages, RF trend (only from live vehicle data - never simulated).
    use_future(move || async move {
        let mut tick = state.tick;
        let mut hist = state.rf_hist;
        let mut n = 0u32;
        loop {
            platform::sleep_ms(250).await;
            n = n.wrapping_add(1);
            tick += 1;
            let live = state.conn() == Conn::Up && state.link.peek().source == "vehicle";
            if n % 2 == 0 && live {
                if let Some(rf) = state.telem.peek().rf_dbm {
                    let mut h = hist.write();
                    h.push(rf as f32);
                    if h.len() > 90 {
                        h.remove(0);
                    }
                }
            }
        }
    });

    let view = match (state.view)() {
        View::Cams => "cams",
        View::Telem => "telem",
    };
    let page = (state.page)();
    let cls = format!(
        "app{}{}",
        if (state.estop)() { " estop" } else { "" },
        match state.conn() {
            Conn::Lost => " stale",
            Conn::NoLink | Conn::Starting => " nodata",
            Conn::Up => "",
        }
    );
    let theme = (state.theme)().key();
    let page_key = match page {
        Page::Console => "console",
        Page::Hud => "hud",
        Page::System => "system",
        Page::Logs => "logs",
    };

    rsx! {
        document::Stylesheet { href: MAIN_CSS }
        document::Stylesheet { href: HUD_CSS }
        document::Style { "{font_faces()}" }
        div { class: "{cls}", "data-view": "{view}", "data-page": "{page_key}", "data-theme": "{theme}",
            div { class: "classif", "RESTRICTED" }
            Header {}
            if (state.estop)() {
                EstopOverlay {}
            }
            div { class: "body",
                Rail {}
                // The console stays mounted on every page so the camera <video> elements and their
                // WebRTC sessions survive page switches (hidden pages stop streaming by themselves).
                main { class: "main",
                    CamerasPanel {}
                    TelemetryPanel {}
                }
                match page {
                    Page::Console => rsx! {},
                    Page::Hud => rsx! { div { class: "page-host", hud::HudPage {} } },
                    Page::System => rsx! { div { class: "page-host", SystemPage {} } },
                    Page::Logs => rsx! { div { class: "page-host", LogsPage {} } },
                }
            }
            PhoneTabs {}
            Footer {}
            if (state.settings)() {
                SettingsDialog {}
            }
            if let Some(msg) = (state.toast)() {
                div { class: "toast", role: "status", aria_live: "polite", "{msg}" }
            }
        }
    }
}
