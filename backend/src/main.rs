//! UGV-803 C2 backend.
//!
//!  * 3 x camera -> H.264 1080p30 -> RTP/UDP -> WebRTC (SRTP over UDP) -> browser
//!  * vehicle telemetry in over UDP, console telemetry out over WebSocket, commands back over UDP

mod config;
mod peer;
mod pipeline;
mod portal;
mod telemetry;
mod video;

use anyhow::Result;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rtc::peer_connection::sdp::RTCSessionDescription;
use serde_json::json;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;
use tracing::{info, warn};

#[derive(Clone)]
struct App {
    cams: Arc<BTreeMap<usize, Arc<video::Camera>>>,
    peers: Arc<peer::PeerHub>,
    tel: Arc<telemetry::TelemetryHub>,
    started: Instant,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,webrtc=warn,rtc=warn".into()))
        .init();

    let path = std::env::args().nth(1).unwrap_or_else(|| "config.toml".into());
    let cfg = match config::Config::load(&path) {
        Ok(c) => c,
        Err(e) => {
            warn!("{e:#} - using built-in defaults (1 test-pattern camera)");
            let mut c = config::Config::default();
            c.cameras.push(config::CameraCfg { name: "CAM 1".into(), test_pattern: true, ..Default::default() });
            c
        }
    };

    // ---- cameras ----
    let mut cams = BTreeMap::new();
    for cc in cfg.cameras.iter().filter(|c| c.enabled) {
        let cam = video::Camera::new(cc.clone());
        let ing = cam.clone();
        tokio::spawn(async move {
            if let Err(e) = ing.run_ingest().await {
                warn!("ingest stopped: {e:#}");
            }
        });
        if cc.spawn {
            tokio::spawn(pipeline::supervise(cam.clone()));
        } else {
            cam.set_hw(video::HwState::Starting, "waiting for external encoder", "");
        }
        cams.insert(cc.id, cam);
    }

    // ---- telemetry ----
    let tel = telemetry::TelemetryHub::new(cfg.telemetry.clone());
    tokio::spawn({
        let t = tel.clone();
        async move {
            if let Err(e) = t.run_ingest().await {
                warn!("telemetry ingest stopped: {e:#}");
            }
        }
    });
    tokio::spawn(tel.clone().run_publisher());
    tokio::spawn(tel.clone().run_heartbeat());

    let cams = Arc::new(cams);

    // Camera health -> every console, 1 Hz (same WebSocket as telemetry).
    tokio::spawn({
        let (cams, tel) = (cams.clone(), tel.clone());
        async move {
            let mut iv = tokio::time::interval(std::time::Duration::from_secs(1));
            loop {
                iv.tick().await;
                let _ = tel.tx.send(cams_json(&cams).into());
            }
        }
    });

    let app_state = App { cams, peers: peer::PeerHub::new(cfg.webrtc.clone()), tel, started: Instant::now() };

    let mut router = Router::new()
        .route("/api/health", get(health))
        .route("/api/cameras", get(cameras))
        .route("/api/cam/{id}/offer", post(offer))
        .route("/ws", get(ws))
        .with_state(app_state)
        .layer(CorsLayer::permissive());
    if let Some(dir) = &cfg.server.static_dir {
        info!("serving UI from {dir}");
        router = router.fallback_service(ServeDir::new(dir).append_index_html_on_directories(true));
    }

    // APK download portal (phones/tablets install the console from http://<laptop-ip>:7600)
    if cfg.portal.enabled {
        let backend_port = cfg.server.http_bind.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(8088);
        let pc = cfg.portal.clone();
        tokio::spawn(async move {
            if let Err(e) = portal::run(pc, backend_port).await {
                warn!("APK portal stopped: {e:#}");
            }
        });
    }

    let listener = tokio::net::TcpListener::bind(&cfg.server.http_bind).await?;
    let http_port = listener.local_addr()?.port();
    for ip in portal::local_ipv4s() {
        info!("C2 console: http://{ip}:{http_port}");
    }
    info!("C2 backend on http://{}  (UDP media {}-{})", cfg.server.http_bind, cfg.webrtc.udp_port_min, cfg.webrtc.udp_port_max);
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown_signal()).await?;
    info!("shutting down (encoders are stopped with the backend)");
    Ok(())
}

fn cam_json(c: &video::Camera) -> serde_json::Value {
    let (state, detail, device) = c.status();
    json!({
        "id": c.cfg.id, "name": c.cfg.name, "role": c.cfg.role,
        "state": state, "detail": detail, "device": device,
        "live": state == "live", "viewers": c.viewers.load(Ordering::Relaxed),
        "kbps": c.kbps.load(Ordering::Relaxed), "packets": c.packets.load(Ordering::Relaxed),
        "size": c.cfg.size, "fps": c.cfg.fps,
    })
}

/// {"type":"cams","cams":[{"id":0,"state":"live"|"starting"|"disconnected"|"error","detail":…},…]}
fn cams_json(cams: &BTreeMap<usize, Arc<video::Camera>>) -> String {
    json!({ "type": "cams", "cams": cams.values().map(|c| cam_json(c)).collect::<Vec<_>>() }).to_string()
}

async fn health(State(s): State<App>) -> Json<serde_json::Value> {
    let cams: Vec<_> = s.cams.values().map(|c| cam_json(c)).collect();
    Json(json!({
        "ok": true,
        "uptime_s": s.started.elapsed().as_secs(),
        "telemetry_source": s.tel.source(),
        "operators": s.tel.operators.load(Ordering::Relaxed),
        "peers": s.peers.peer_count(),
        "cameras": cams,
    }))
}

async fn cameras(State(s): State<App>) -> Json<serde_json::Value> {
    Json(json!(s.cams.values().map(|c| json!({"id": c.cfg.id, "name": c.cfg.name, "role": c.cfg.role})).collect::<Vec<_>>()))
}

struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

async fn offer(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<usize>, Json(offer): Json<RTCSessionDescription>) -> Result<Json<RTCSessionDescription>, ApiError> {
    let cam = s.cams.get(&id).cloned().ok_or(ApiError(StatusCode::NOT_FOUND, format!("no camera {id}")))?;
    s.peers
        .answer(cam, offer, peer.ip())
        .await
        .map(Json)
        .map_err(|e| {
            warn!("offer failed: {e:#}");
            ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
        })
}

async fn ws(State(s): State<App>, up: WebSocketUpgrade) -> Response {
    up.on_upgrade(move |sock| ws_session(s, sock))
}

async fn ws_session(s: App, mut sock: WebSocket) {
    s.tel.operators.fetch_add(1, Ordering::Relaxed);
    info!("operator connected");
    let mut rx = s.tel.tx.subscribe();
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(m) => { if sock.send(Message::Text(m.to_string().into())).await.is_err() { break; } }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue, // stale frames are worthless
                Err(_) => break,
            },
            inc = sock.recv() => match inc {
                Some(Ok(Message::Text(t))) => match serde_json::from_str::<telemetry::Command>(&t) {
                    Ok(cmd) => {
                        let name = format!("{cmd:?}");
                        let info_s = s.tel.handle_command(cmd).await;
                        let ack = json!({"type":"ack","cmd":name,"detail":info_s}).to_string();
                        if sock.send(Message::Text(ack.into())).await.is_err() { break; }
                    }
                    Err(e) => { let _ = sock.send(Message::Text(json!({"type":"error","detail":e.to_string()}).to_string().into())).await; }
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    s.tel.operators.fetch_sub(1, Ordering::Relaxed);
    info!("operator disconnected");
}

async fn shutdown_signal() {
    let ctrl_c = async { let _ = tokio::signal::ctrl_c().await; };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}
