//! UGV SYSTEM (computer health) and LOGS (backend log) pages.

use super::telemetry_panel::{Kv, Section};
use crate::telemetry::{fmt_hms, temp_tone, DASH};
use crate::{AppState, Conn, LogLine};
use dioxus::prelude::*;

fn bar_tone(p: f32) -> &'static str {
    if p >= 90.0 {
        "crit"
    } else if p >= 75.0 {
        "warn"
    } else {
        "ok"
    }
}

#[component]
fn Meter(label: String, pct: f32, text: String) -> Element {
    let tone = bar_tone(pct);
    rsx! {
        div { class: "gauge-row",
            div { class: "kv", span { class: "k", "{label}" } span { class: "v {tone}", "{text}" } }
            div { class: "gauge", div { class: "fill {tone}", style: "width:{pct.clamp(0.0, 100.0):.1}%" } }
        }
    }
}

#[component]
pub fn SystemPage() -> Element {
    let s = use_context::<AppState>();
    let conn = s.conn();
    let sys = s.system.read().clone();
    let base = s.link.read().base.clone();
    let Some(x) = sys.filter(|_| conn != Conn::NoLink) else {
        return rsx! {
            section { class: "panel page",
                div { class: "sect-h", span { class: "ttl", "UGV SYSTEM" } span { class: "sub crit", if conn == Conn::Up { "WAITING FOR DATA" } else { "BACKEND NOT CONNECTED" } } }
                div { class: "telem-empty",
                    b { if conn == Conn::Up { "WAITING FOR THE FIRST SAMPLE\u{2026}" } else { "BACKEND NOT CONNECTED" } }
                    p { "The backend reports the UGV computer's CPU, memory, temperatures, disks and network once a second." }
                }
            }
        };
    };
    let stale = conn != Conn::Up;
    let mut temps = x.temperatures.clone();
    temps.sort_by(|a, b| b.temp_c.partial_cmp(&a.temp_c).unwrap_or(std::cmp::Ordering::Equal));

    rsx! {
        section { class: if stale { "panel page stale" } else { "panel page" },
            div { class: "sect-h",
                span { class: "ttl", "UGV SYSTEM" }
                span { class: if stale { "sub crit" } else { "sub ok" }, "{x.hostname.to_uppercase()} \u{00B7} " if stale { "FROZEN" } else { "LIVE" } }
            }
            div { class: "page-grid",
                Section { title: "CPU", sub: format!("{} CORES", x.cpu.cores),
                    Meter { label: "TOTAL".to_string(), pct: x.cpu.usage_pct, text: format!("{:.0} %", x.cpu.usage_pct) }
                    div { class: "cores",
                        for (i , c) in x.cpu.per_core_pct.iter().enumerate() {
                            div { key: "{i}", class: "core", title: "core {i}: {c:.0} %", i { class: "fill {bar_tone(*c)}", style: "height:{c.clamp(0.0, 100.0):.0}%" } }
                        }
                    }
                    Kv { label: "LOAD 1 / 5 / 15 MIN", value: format!("{:.2} / {:.2} / {:.2}", x.cpu.load_1m, x.cpu.load_5m, x.cpu.load_15m) }
                    Kv { label: "CLOCK", value: format!("{} MHz", x.cpu.freq_mhz) }
                    Kv { label: "MODEL", value: x.cpu.model.clone() }
                }
                Section { title: "MEMORY",
                    Meter { label: "RAM".to_string(), pct: x.memory.used_pct, text: format!("{:.1} / {:.1} GB", x.memory.used_mb as f64 / 1024.0, x.memory.total_mb as f64 / 1024.0) }
                    {
                        let sp = if x.memory.swap_total_mb > 0 { x.memory.swap_used_mb as f32 * 100.0 / x.memory.swap_total_mb as f32 } else { 0.0 };
                        rsx! { Meter { label: "SWAP".to_string(), pct: sp, text: format!("{:.1} / {:.1} GB", x.memory.swap_used_mb as f64 / 1024.0, x.memory.swap_total_mb as f64 / 1024.0) } }
                    }
                    Kv { label: "AVAILABLE", value: format!("{:.1} GB", x.memory.available_mb as f64 / 1024.0) }
                    Kv { label: "BACKEND PROCESS", value: format!("{:.1} % CPU \u{00B7} {} MB", x.backend.cpu_pct, x.backend.memory_mb) }
                    Kv { label: "UPTIME", value: fmt_hms(x.uptime_s) }
                    Kv { label: "OS", value: x.os.clone() }
                }
                Section { title: "TEMPERATURES", sub: x.max_temp_c.map(|c| format!("MAX {c:.0}\u{00B0}C")).unwrap_or_default(),
                    if temps.is_empty() { Kv { label: "SENSORS", value: "none readable".to_string() } }
                    for t in temps {
                        div { class: "kv", key: "{t.label}-v",
                            span { class: "k", "{t.label.to_uppercase()}" }
                            span { class: "v {temp_tone(t.temp_c as f64 - 20.0)}", "{t.temp_c:.1} \u{00B0}C" }
                        }
                    }
                }
                Section { title: "GPU",
                    if let Some(g) = x.gpu.clone() {
                        Kv { label: "MODEL", value: g.name.clone() }
                        if let Some(u) = g.usage_pct { Meter { label: "LOAD".to_string(), pct: u, text: format!("{u:.0} %") } }
                        Kv { label: "TEMPERATURE", value: g.temp_c.map(|t| format!("{t:.0} \u{00B0}C")).unwrap_or(DASH.into()) }
                        Kv { label: "MEMORY", value: match (g.mem_used_mb, g.mem_total_mb) { (Some(u), Some(t)) => format!("{u} / {t} MB"), _ => DASH.into() } }
                    } else {
                        Kv { label: "GPU", value: "none detected".to_string() }
                    }
                }
                Section { title: "DISKS",
                    for d in x.disks.clone() {
                        Meter { key: "{d.mount}", label: d.mount.to_uppercase(), pct: d.used_pct, text: format!("{:.0} / {:.0} GB", d.used_gb, d.total_gb) }
                    }
                }
                Section { title: "NETWORK",
                    for n in x.network.clone() {
                        div { class: "kv", key: "{n.iface}-v",
                            span { class: "k", "{n.iface.to_uppercase()}" }
                            span { class: "v", "\u{2193} {fmt_rate(n.rx_kbps)}  \u{2191} {fmt_rate(n.tx_kbps)}" }
                        }
                    }
                }
            }
            div { class: "page-foot",
                "API: " code { "{base}/api/system" } "  \u{00B7}  WebSocket " code { "{{\"type\":\"system\"}}" } " once a second"
            }
        }
    }
}

fn fmt_rate(kbps: f64) -> String {
    if kbps >= 1000.0 {
        format!("{:.1} Mb/s", kbps / 1000.0)
    } else {
        format!("{kbps:.0} kb/s")
    }
}

#[component]
pub fn LogsPage() -> Element {
    let s = use_context::<AppState>();
    let mut level = use_signal(|| "INFO".to_string());
    let mut q = use_signal(String::new);
    let mut follow = use_signal(|| true);
    let mut tab = use_signal(|| 0u8); // 0 = live, 1 = files on disk
    let base = s.link.read().base.clone();
    let rank = |l: &str| match l {
        "ERROR" => 0,
        "WARN" => 1,
        "INFO" => 2,
        "DEBUG" => 3,
        _ => 4,
    };
    let min = rank(&level());
    let needle = q().to_lowercase();
    let lines: Vec<LogLine> = s
        .logs
        .read()
        .iter()
        .filter(|l| rank(&l.level) <= min)
        .filter(|l| needle.is_empty() || l.message.to_lowercase().contains(&needle) || l.target.to_lowercase().contains(&needle))
        .rev()
        .take(800)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let n = lines.len();
    let total = s.logs.read().len();

    use_effect(move || {
        let _ = s.logs.read().len();
        if follow() {
            let _ = document::eval("requestAnimationFrame(()=>{const e=document.getElementById('log-view'); if(e) e.scrollTop=e.scrollHeight;})");
        }
    });

    rsx! {
        section { class: "panel page logs-page",
            div { class: "sect-h",
                span { class: "ttl", "BACKEND LOGS" }
                div { class: "seg log-tabs",
                    button { class: if tab() == 0 { "on" } else { "" }, onclick: move |_| tab.set(0), "LIVE" }
                    button { class: if tab() == 1 { "on" } else { "" }, onclick: move |_| tab.set(1), "FILES & SERVICE EVENTS" }
                }
                span { class: "sub hide-sm", if tab() == 0 { "{n} SHOWN \u{00B7} {total} HELD \u{00B7} LIVE" } else { "KEPT 7 DAYS" } }
            }
            if tab() == 1 {
                LogFiles {}
            } else {
            div { class: "log-bar",
                div { class: "seg",
                    for l in ["ERROR", "WARN", "INFO", "DEBUG"] {
                        button { class: if level() == l { "on" } else { "" }, onclick: move |_| level.set(l.to_string()), "{l}" }
                    }
                }
                input { class: "log-q", r#type: "search", placeholder: "filter text / module", value: "{q}", oninput: move |e| q.set(e.value()) }
                button { class: if follow() { "tgl on" } else { "tgl" }, onclick: move |_| follow.set(!follow()), if follow() { "FOLLOW ON" } else { "FOLLOW OFF" } }
                button { class: "tgl", onclick: move |_| { let _ = document::eval("window.c2 && window.c2.logsBacklog(5000)"); }, "RELOAD" }
                if !base.is_empty() {
                    a { class: "tgl", href: "{base}/swagger-ui/", target: "_blank", "API DOCS" }
                }
            }
            div { id: "log-view", class: "log-view",
                if lines.is_empty() {
                    div { class: "log-empty", if s.conn() == Conn::Up { "No log lines match." } else { "Backend not connected." } }
                }
                for l in lines {
                    div { key: "{l.seq}", class: "log-l {l.level.to_lowercase()}",
                        span { class: "ts", {fmt_ts(l.ts_ms)} }
                        span { class: "lv", "{l.level}" }
                        span { class: "tg", {l.target.trim_start_matches("ugv_backend::").to_string()} }
                        span { class: "msg", "{l.message}" }
                    }
                }
            }
            }
        }
    }
}

#[derive(Clone, PartialEq, serde::Deserialize)]
struct FileEntry {
    name: String,
    bytes: u64,
}

/// Log files on the backend computer (daily backend logs + service-events.log), readable on a
/// phone: the last lines are fetched and shown in the page (no download needed).
#[component]
fn LogFiles() -> Element {
    let s = use_context::<AppState>();
    let mut files = use_signal(Vec::<FileEntry>::new);
    let mut open = use_signal(|| None::<String>);
    let mut text = use_signal(String::new);
    let mut lines_n = use_signal(|| 500usize);
    let mut busy = use_signal(|| false);
    let base = s.link.read().base.clone();

    let b1 = base.clone();
    let refresh = move || {
        let b = b1.clone();
        spawn(async move {
            let js = format!("return await (await fetch({}, {{cache:'no-store'}})).text();", serde_json::to_string(&format!("{b}/api/logs/files")).unwrap_or_default());
            if let Ok(t) = document::eval(&js).join::<String>().await {
                if let Ok(mut v) = serde_json::from_str::<Vec<FileEntry>>(&t) {
                    // service events first, then newest day first
                    v.sort_by_key(|f| (f.name != "service-events.log", std::cmp::Reverse(f.name.clone())));
                    files.set(v);
                }
            }
        });
    };
    let b2 = base.clone();
    let load = move |name: String, n: usize| {
        let b = b2.clone();
        open.set(Some(name.clone()));
        busy.set(true);
        spawn(async move {
            let url = format!("{b}/api/logs/files/{name}?tail={n}");
            let js = format!("return await (await fetch({}, {{cache:'no-store'}})).text();", serde_json::to_string(&url).unwrap_or_default());
            let t = document::eval(&js).join::<String>().await.unwrap_or_else(|e| format!("could not load: {e:?}"));
            text.set(t);
            busy.set(false);
            let _ = document::eval("requestAnimationFrame(()=>{const e=document.getElementById('log-file-view'); if(e) e.scrollTop=e.scrollHeight;})");
        });
    };
    let r0 = refresh.clone();
    use_hook(move || r0());

    if s.conn() != Conn::Up {
        return rsx! { div { class: "log-empty", "Backend not connected." } };
    }
    let cur = open();
    let mut load_more = load.clone();
    let mut reload = load.clone();
    rsx! {
        div { class: "log-files",
            div { class: "log-file-list",
                for f in files() {
                    {
                        let name = f.name.clone();
                        let mut ld = load.clone();
                        let svc = f.name == "service-events.log";
                        rsx! {
                            button {
                                key: "{f.name}",
                                class: if cur.as_deref() == Some(f.name.as_str()) { "on" } else { "" },
                                onclick: move |_| ld(name.clone(), lines_n()),
                                b { if svc { "SERVICE EVENTS" } else { {f.name.trim_start_matches("kavach-backend.").trim_end_matches(".log").to_string()} } }
                                span { if svc { "start / stop / kill \u{00B7} " } {fmt_size(f.bytes)} }
                            }
                        }
                    }
                }
                button { class: "tgl", onclick: move |_| { let r = refresh.clone(); r() }, "REFRESH LIST" }
            }
            div { class: "log-file-pane",
                if let Some(name) = cur.clone() {
                    div { class: "log-bar",
                        b { class: "log-file-name", "{name}" }
                        span { class: "dim", if busy() { "loading\u{2026}" } else { "last {lines_n()} lines" } }
                        button { class: "tgl", onclick: { let n2 = name.clone(); move |_| { lines_n.set(lines_n() * 4); load_more(n2.clone(), lines_n()) } }, "MORE" }
                        button { class: "tgl", onclick: { let n3 = name.clone(); move |_| reload(n3.clone(), lines_n()) }, "RELOAD" }
                        a { class: "tgl", href: "{base}/api/logs/files/{name}", target: "_blank", "DOWNLOAD" }
                    }
                    pre { id: "log-file-view", class: "log-file-view", "{text}" }
                } else {
                    div { class: "log-empty", "Pick a file. SERVICE EVENTS lists every start and stop of the backend service: how it ended (clean stop, killed, crashed, out of memory) and who stopped it." }
                }
            }
        }
    }
}

fn fmt_size(b: u64) -> String {
    if b >= 1_048_576 {
        format!("{:.1} MB", b as f64 / 1_048_576.0)
    } else {
        format!("{:.0} KB", (b as f64 / 1024.0).max(1.0))
    }
}

/// Unix ms -> "HH:MM:SS.mmm" IST.
fn fmt_ts(ms: u64) -> String {
    let ist = ms as i64 + (5 * 3600 + 30 * 60) * 1000;
    let d = ist.rem_euclid(86_400_000);
    format!("{:02}:{:02}:{:02}.{:03}", d / 3_600_000, (d / 60_000) % 60, (d / 1000) % 60, d % 1000)
}
