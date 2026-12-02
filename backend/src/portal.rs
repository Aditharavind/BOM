//! APK download portal:  http://<host>:7600 (the UGV computer, or a laptop)
//!
//! Also hands the vehicle-software teams their integration kit: the Python link script and the
//! integration guide (copied next to the APK by tools/deploy_ugv.sh).
//!
//! Any phone / tablet on the same network opens that address, taps DOWNLOAD and installs the
//! console. The page also tells the operator which backend address to enter in the app - derived
//! from the very IP the device used to reach this page, so it is right for that network.

use crate::config::PortalCfg;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use tracing::info;

pub const APK_NAME: &str = "kavach-c2.apk";
/// Integration kit served next to the APK: (file name, content type).
const KIT: &[(&str, &str)] = &[
    ("kavach_vehicle_link.py", "text/x-python; charset=utf-8"),
    ("VEHICLE_INTEGRATION.md", "text/markdown; charset=utf-8"),
];

#[derive(Clone)]
struct Portal {
    apk: Arc<PathBuf>,
    backend_port: u16,
}

pub async fn run(cfg: PortalCfg, backend_port: u16) -> anyhow::Result<()> {
    let st = Portal { apk: Arc::new(PathBuf::from(&cfg.apk)), backend_port };
    let app = Router::new()
        .route("/", get(page))
        .route(&format!("/{APK_NAME}"), get(download))
        .route("/kit/{name}", get(kit_file))
        .with_state(st);
    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    let port = listener.local_addr()?.port();
    for ip in local_ipv4s() {
        info!("APK download portal: http://{ip}:{port}");
    }
    axum::serve(listener, app).await?;
    Ok(())
}

/// Host header -> host part, restricted to safe characters (it is echoed into the page).
fn host_of(headers: &HeaderMap) -> Option<String> {
    let h = headers.get(header::HOST)?.to_str().ok()?;
    let host = if h.starts_with('[') { h.split(']').next()?.to_string() + "]" } else { h.split(':').next()?.to_string() };
    host.chars().all(|c| c.is_ascii_alphanumeric() || ".-[]:".contains(c)).then_some(host)
}

async fn apk_info(path: &PathBuf) -> Option<(u64, String)> {
    let bytes = tokio::fs::read(path).await.ok()?;
    let len = bytes.len() as u64;
    let sha = tokio::task::spawn_blocking(move || {
        let d = Sha256::digest(&bytes);
        d.iter().map(|b| format!("{b:02x}")).collect::<String>()
    })
    .await
    .ok()?;
    Some((len, sha))
}

/// `dist/kavach-c2.apk.txt` (written by android/build_apk.sh): version=…, built=…, abi=…
async fn apk_meta(path: &PathBuf) -> Vec<(String, String)> {
    let side = PathBuf::from(format!("{}.txt", path.display()));
    let Ok(txt) = tokio::fs::read_to_string(side).await else { return Vec::new() };
    txt.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_uppercase(), v.trim().chars().filter(|c| !"<>&\"".contains(*c)).collect()))
        .collect()
}

async fn page(State(st): State<Portal>, headers: HeaderMap) -> Html<String> {
    let host = host_of(&headers).unwrap_or_else(|| "LAPTOP-IP".into());
    let meta: String = apk_meta(&st.apk)
        .await
        .into_iter()
        .map(|(k, v)| format!(r#"<div class="kv"><span>{k}</span><b>{v}</b></div>"#))
        .collect();
    let backend = format!("http://{host}:{}", st.backend_port);
    let port = st.backend_port;
    let (status, button) = match apk_info(&st.apk).await {
        Some((len, sha)) => (
            format!(
                r#"<div class="kv"><span>FILE</span><b>{APK_NAME}</b></div>
{meta}
<div class="kv"><span>SIZE</span><b>{:.1} MB</b></div>
<div class="kv"><span>SHA-256</span><b class="sha">{sha}</b></div>"#,
                len as f64 / 1_048_576.0
            ),
            format!(r#"<a class="btn" href="/{APK_NAME}" download>DOWNLOAD APK</a>"#),
        ),
        None => (
            r#"<div class="warn">APK NOT BUILT YET &mdash; run <code>android/build_apk.sh</code> on the laptop, then <code>tools/deploy_ugv.sh</code>.</div>"#.to_string(),
            String::new(),
        ),
    };
    Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>UGV-803 C2 Console - install</title>
<style>
:root{{--bg:#0b0e0a;--panel:#11160f;--head:#1a2217;--line:#2c3827;--text:#d9e1d0;--dim:#8c9b82;--acc:#9db75c;--warn:#e3a72a}}
*{{box-sizing:border-box;margin:0;padding:0}}
body{{background:var(--bg);color:var(--text);font:15px/1.45 "Roboto Condensed","Arial Narrow",Arial,sans-serif;letter-spacing:.02em;padding:16px}}
.cls{{background:var(--acc);color:#0b0e0a;text-align:center;font-weight:700;font-size:11px;letter-spacing:.5em;margin:-16px -16px 16px;padding:2px 0}}
.card{{max-width:560px;margin:0 auto;background:var(--panel);border:1px solid var(--line)}}
h1{{font-size:20px;letter-spacing:.1em;padding:10px 14px;background:var(--head);border-bottom:1px solid var(--line);border-left:3px solid var(--acc)}}
h1 small{{display:block;font-size:11px;color:var(--dim);letter-spacing:.2em;font-weight:400}}
.b{{padding:14px}}
.kv{{display:flex;justify-content:space-between;gap:12px;padding:5px 0;border-bottom:1px dotted var(--line);font-size:13px}}
.kv span{{color:var(--dim);letter-spacing:.12em;font-weight:600}}
.kv b{{font-family:ui-monospace,Consolas,monospace;font-weight:600;text-align:right;word-break:break-all}}
.sha{{font-size:11px}}
.btn{{display:block;text-align:center;margin:16px 0 6px;padding:16px;background:var(--acc);color:#0b0e0a;font-weight:700;font-size:18px;letter-spacing:.16em;text-decoration:none}}
.btn2{{display:block;margin:8px 0;padding:10px 12px;border:1px solid var(--acc);color:var(--acc);font-family:ui-monospace,Consolas,monospace;font-weight:600;text-decoration:none;word-break:break-all}}
ol{{margin:8px 0 0 20px}} li{{margin:8px 0}}
code{{font-family:ui-monospace,Consolas,monospace;background:#000;border:1px solid var(--line);padding:1px 6px;color:var(--acc);word-break:break-all}}
.warn{{color:var(--warn);font-weight:700;letter-spacing:.06em;padding:8px 0}}
h2{{font-size:13px;letter-spacing:.18em;color:var(--dim);margin-top:16px;border-bottom:1px solid var(--line);padding-bottom:4px}}
</style></head><body>
<div class="cls">RESTRICTED</div>
<div class="card">
<h1>KAVACH &middot; UGV-803 C2 CONSOLE<small>ANDROID INSTALL &middot; PHONE / TABLET</small></h1>
<div class="b">
{status}
{button}
<h2>INSTALL</h2>
<ol>
<li>Tap <b>DOWNLOAD APK</b>. If Android asks, allow your browser to <b>install unknown apps</b>.</li>
<li>Open the <b>KAVACH C2</b> app (uninstall the old VAJRA C2 app).</li>
<li>Tap the <b>DATA</b> chip (or the gear) &rarr; <b>Backend address</b>: <code>{host}</code><br>(just the IP &mdash; http:// and port {port} are added) &rarr; <b>SAVE &amp; CONNECT</b>.<br>STATUS must turn <b>CONNECTED</b>; if not, it says why.</li>
</ol>
<h2>NO INSTALL NEEDED?</h2>
<p style="margin-top:8px">Open <code>{backend}</code> in Chrome on the device to use the console in the browser.</p>
<p style="margin-top:10px;color:var(--dim);font-size:12.5px">The device must be on the same network as this computer. Video uses WebRTC over UDP ports 50000&ndash;50200.</p>
<h2>VEHICLE SOFTWARE TEAMS</h2>
<p style="margin-top:8px">Send satellite / signal / power / thermal data to the console and receive the operators' commands (E-STOP, speed limit, pan / tilt / zoom). Python 3.8+, nothing to install.</p>
<a class="btn2" href="/kit/kavach_vehicle_link.py" download>kavach_vehicle_link.py</a>
<a class="btn2" href="/kit/VEHICLE_INTEGRATION.md" download>VEHICLE_INTEGRATION.md &mdash; every field, units, commands</a>
<p style="margin-top:8px">Try it: <code>python3 kavach_vehicle_link.py --host {host} send --set batt_main=80</code><br>All endpoints: <code>{backend}/swagger-ui/</code></p>
</div></div></body></html>"#
    ))
}

/// Integration kit file (whitelisted names only), from the APK's folder.
async fn kit_file(State(st): State<Portal>, axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    let Some((file, ctype)) = KIT.iter().find(|(f, _)| *f == name) else {
        return (StatusCode::NOT_FOUND, "no such file").into_response();
    };
    let path = st.apk.parent().map(|d| d.join(file)).unwrap_or_else(|| PathBuf::from(file));
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, ctype.to_string()),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\"")),
                (header::CACHE_CONTROL, "no-store".to_string()),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, format!("{file} is not on this computer (tools/deploy_ugv.sh copies it)")).into_response(),
    }
}

async fn download(State(st): State<Portal>) -> Response {
    match tokio::fs::read(&*st.apk).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, "application/vnd.android.package-archive".to_string()),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{APK_NAME}\"")),
                (header::CACHE_CONTROL, "no-store".to_string()),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "APK not built yet - run android/build_apk.sh").into_response(),
    }
}

/// Non-loopback IPv4 addresses of this machine (to print the URLs an operator can type).
pub fn local_ipv4s() -> Vec<std::net::Ipv4Addr> {
    let mut out = Vec::new();
    #[cfg(unix)]
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) == 0 {
            let mut p = ifap;
            while !p.is_null() {
                let ifa = &*p;
                if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                    let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                    if !ip.is_loopback() && !out.contains(&ip) {
                        out.push(ip);
                    }
                }
                p = ifa.ifa_next;
            }
            libc::freeifaddrs(ifap);
        }
    }
    out
}
