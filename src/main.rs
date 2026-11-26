mod components;
mod platform;
mod state;
mod telemetry;

use components::{CamerasPanel, EstopOverlay, Footer, Header, PhoneTabs, SettingsDialog, TelemetryPanel};
use dioxus::prelude::*;
pub use state::*;

const MAIN_CSS: Asset = asset!("/assets/main.css");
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

    // Link layer: backend discovery, telemetry WS, WebRTC video. Events arrive here.
    use_future(move || async move {
        let mut ev = document::eval(LINK_JS);
        while let Ok(v) = ev.recv::<serde_json::Value>().await {
            state.on_link_event(v);
        }
    });

    // 4 Hz housekeeping. With no backend the console runs a local simulation so the UI is demo-able.
    use_future(move || async move {
        let mut telem = state.telem;
        let mut hist = state.rf_hist;
        let mut n = 0u32;
        loop {
            platform::sleep_ms(250).await;
            n = n.wrapping_add(1);
            if (state.link)().up {
                telem.write().tick += 1;
            } else {
                telem.write().step();
            }
            if n % 2 == 0 {
                let rf = telem.read().rf_dbm as f32;
                let mut h = hist.write();
                h.push(rf);
                if h.len() > 90 {
                    h.remove(0);
                }
            }
        }
    });

    let view = match (state.view)() {
        View::Cams => "cams",
        View::Telem => "telem",
    };
    let cls = if (state.estop)() { "app estop" } else { "app" };
    let theme = (state.theme)().key();

    rsx! {
        document::Stylesheet { href: MAIN_CSS }
        document::Style { "{font_faces()}" }
        div { class: "{cls}", "data-view": "{view}", "data-theme": "{theme}",
            div { class: "classif", "RESTRICTED" }
            Header {}
            if (state.estop)() {
                EstopOverlay {}
            }
            main { class: "main",
                CamerasPanel {}
                TelemetryPanel {}
            }
            PhoneTabs {}
            Footer {}
            if (state.settings)() {
                SettingsDialog {}
            }
            if let Some(msg) = (state.toast)() {
                div { class: "toast", "{msg}" }
            }
        }
    }
}
