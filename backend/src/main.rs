//! KAVACH UGV C2 backend.
//!
//!  * cameras -> H.264 -> RTP/UDP -> WebRTC (SRTP over UDP) -> any number of viewers per camera
//!  * vehicle telemetry in over UDP or HTTP, out to every console over WebSocket
//!  * operator control (E-STOP, speed limit, pan/tilt/zoom, mode) over WebSocket or REST -> vehicle over UDP
//!  * UGV computer health (CPU, memory, temperatures, disks, network) and backend logs
//!  * REST API documented in Swagger UI at /swagger-ui (OpenAPI JSON at /api-docs/openapi.json)

mod config;
mod logs;
mod peer;
mod pipeline;
mod portal;
mod system;
mod telemetry;
mod video;

use anyhow::Result;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rtc::peer_connection::sdp::RTCSessionDescription;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use telemetry::{Ack, Command, ControlState, PtzAction, Telemetry, ZoomAction};
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;
use tracing::{info, warn};
use utoipa::{IntoParams, OpenApi, ToSchema};
use utoipa_swagger_ui::SwaggerUi;

#[derive(Clone)]
struct App {
    cams: Arc<BTreeMap<usize, Arc<video::Camera>>>,
    peers: Arc<peer::PeerHub>,
    tel: Arc<telemetry::TelemetryHub>,
    sys: Arc<system::SystemHub>,
    ops: Arc<Operators>,
    started: Instant,
}

/// Connected consoles (WebSocket sessions).
#[derive(Default)]
struct Operators {
    next: AtomicU64,
    list: Mutex<BTreeMap<u64, OperatorInfo>>,
}

/// `GET /api/operators` entry.
#[derive(Debug, Clone, Serialize, ToSchema)]
struct OperatorInfo {
    id: u64,
    /// Console address.
    ip: String,
    /// Name given with `/ws?client=` (e.g. "tablet-1"), else empty.
    client: String,
    connected_ms: u64,
    /// Receiving live backend logs.
    logs: bool,
    commands: u64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "config.toml".into());
    let loaded = config::Config::load(&path);
    let log_cfg = loaded.as_ref().map(|c| c.logs.clone()).unwrap_or_default();
    let _log_guard = logs::init(&log_cfg.dir, log_cfg.ring, log_cfg.keep_days);
    info!(
        "KAVACH backend v{} starting: pid {}, config {path}, logs in {}/ (kept {} days)",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        log_cfg.dir,
        log_cfg.keep_days
    );
    // A crash is logged (file + console LOGS page) before the process dies.
    std::panic::set_hook(Box::new(|p| {
        tracing::error!("BACKEND CRASHED (panic): {p}");
        eprintln!("BACKEND CRASHED (panic): {p}");
    }));

    let cfg = match loaded {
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
    let cam_ids: Vec<usize> = cams.keys().copied().collect();

    // ---- telemetry + control ----
    let tel = telemetry::TelemetryHub::new(cfg.telemetry.clone(), &cam_ids);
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

    // ---- UGV computer health ----
    let sys = system::SystemHub::new(tel.tx.clone());
    sys.spawn();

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

    let app_state = App { cams, peers: peer::PeerHub::new(cfg.webrtc.clone()), tel, sys, ops: Arc::new(Operators::default()), started: Instant::now() };

    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/cameras", get(cameras))
        .route("/api/cameras/{id}", get(camera))
        .route("/api/cameras/{id}/ptz/{action}", post(camera_ptz))
        .route("/api/cameras/{id}/zoom/{action}", post(camera_zoom))
        .route("/api/cam/{id}/offer", post(offer))
        .route("/api/sessions", get(sessions))
        .route("/api/sessions/{id}", get(session).delete(close_session))
        .route("/api/telemetry", get(telemetry_get).post(telemetry_post))
        .route("/api/telemetry/{group}", get(telemetry_group))
        .route("/api/control", get(control_get))
        .route("/api/command", post(command_post))
        .route("/api/control/estop", post(estop_post))
        .route("/api/control/speed", post(speed_post))
        .route("/api/control/ptz", post(ptz_post))
        .route("/api/control/zoom", post(zoom_post))
        .route("/api/control/mode", post(mode_post))
        .route("/api/system", get(system_get))
        .route("/api/logs", get(logs_get))
        .route("/api/logs/files", get(log_files))
        .route("/api/logs/files/{name}", get(log_file))
        .route("/api/operators", get(operators_get))
        .route("/ws", get(ws))
        .route("/docs", get(|| async { Redirect::temporary("/swagger-ui/") }))
        .route("/api/docs", get(|| async { Redirect::temporary("/swagger-ui/") }))
        .with_state(app_state);

    let mut router = Router::new()
        .merge(SwaggerUi::new("/swagger-ui").url("/api-docs/openapi.json", ApiDoc::openapi()))
        .merge(api)
        .layer(CorsLayer::permissive());
    if let Some(dir) = &cfg.server.static_dir {
        info!("serving the console from {dir}");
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
        if cfg.server.static_dir.is_some() {
            info!("C2 console: http://{ip}:{http_port}");
        }
        info!("API docs (Swagger): http://{ip}:{http_port}/swagger-ui/");
    }
    info!("backend on http://{}  (WebRTC media UDP {}-{})", cfg.server.http_bind, cfg.webrtc.udp_port_min, cfg.webrtc.udp_port_max);
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown_signal()).await?;
    info!("backend stopped cleanly (camera encoders stopped with it)");
    Ok(())
}

// ================================================================================================
// OpenAPI

#[derive(OpenApi)]
#[openapi(
    info(
        title = "KAVACH UGV C2 backend",
        description = "Camera streaming (WebRTC, multi-viewer), vehicle telemetry, operator control \
(E-STOP, speed limit, pan/tilt/zoom, mode), UGV computer health and backend logs.\n\n\
**Live data and control also go over the WebSocket `/ws`** (see the `websocket` section): every \
REST command below has the same JSON as its WebSocket message.\n\n\
Vehicle software sends telemetry as JSON datagrams to UDP 14560 or with `POST /api/telemetry`; \
commands and a 5 Hz heartbeat go back to the vehicle as UDP JSON (`vehicle_cmd_addr` in config.toml). \
A ready-made Python client is in `tools/kavach_vehicle_link.py`."
    ),
    paths(
        health, cameras, camera, camera_ptz, camera_zoom, offer, sessions, session, close_session,
        telemetry_get, telemetry_group, telemetry_post,
        control_get, command_post, estop_post, speed_post, ptz_post, zoom_post, mode_post,
        system_get, logs_get, log_files, log_file, operators_get, ws
    ),
    components(schemas(
        Health, CameraInfo, SdpOffer, SdpAnswer, peer::SessionInfo,
        TelemetryFrame, Telemetry, IngestResult, ControlState, telemetry::Ptz, Command, Ack, PtzAction, ZoomAction,
        EstopReq, SpeedReq, PtzReq, ZoomReq, ModeReq,
        system::SystemStatus, system::CpuStatus, system::MemoryStatus, system::TempSensor, system::DiskStatus,
        system::NetStatus, system::GpuStatus, system::ProcessStatus,
        LogsResponse, logs::LogEntry, LogFile, OperatorInfo,
        WsTelemetry, WsControl, WsCams, WsSystem, WsLog
    )),
    tags(
        (name = "status", description = "Backend health and connected consoles"),
        (name = "cameras", description = "Cameras, WebRTC viewer sessions (any number of viewers per camera), pan/tilt/zoom"),
        (name = "telemetry", description = "Vehicle telemetry: navigation (satellite), signal, power, thermal, mast, status"),
        (name = "control", description = "Operator commands: E-STOP, speed limit, pan/tilt/zoom, mode"),
        (name = "system", description = "UGV computer: CPU, memory, temperatures, disks, network, GPU"),
        (name = "logs", description = "Backend logs (also saved to daily files)"),
        (name = "websocket", description = "Live stream + commands over one WebSocket")
    )
)]
struct ApiDoc;

// ================================================================================================
// status

#[derive(Serialize, ToSchema)]
struct Health {
    ok: bool,
    version: String,
    uptime_s: u64,
    /// "vehicle" (live) | "stale" (vehicle silent, data frozen) | "none" (never received)
    telemetry_source: String,
    /// Consoles connected over the WebSocket.
    operators: usize,
    /// Open camera viewer sessions.
    peers: usize,
    cameras: Vec<CameraInfo>,
}

/// Backend health, camera states and connection counts.
#[utoipa::path(get, path = "/api/health", tag = "status", responses((status = 200, body = Health)))]
async fn health(State(s): State<App>) -> Json<Health> {
    Json(Health {
        ok: true,
        version: env!("CARGO_PKG_VERSION").into(),
        uptime_s: s.started.elapsed().as_secs(),
        telemetry_source: s.tel.source().into(),
        operators: s.ops.list.lock().unwrap().len(),
        peers: s.peers.peer_count(),
        cameras: s.cams.values().map(|c| cam_info(c)).collect(),
    })
}

/// Consoles connected over the WebSocket.
#[utoipa::path(get, path = "/api/operators", tag = "status", responses((status = 200, body = Vec<OperatorInfo>)))]
async fn operators_get(State(s): State<App>) -> Json<Vec<OperatorInfo>> {
    Json(s.ops.list.lock().unwrap().values().cloned().collect())
}

// ================================================================================================
// cameras

#[derive(Serialize, ToSchema)]
struct CameraInfo {
    id: usize,
    /// "CAM 1"
    name: String,
    /// e.g. "FRONT ZED 2i"
    role: String,
    /// live | starting | disconnected | error
    state: String,
    /// Why it is not live (ffmpeg message, "camera not detected …").
    detail: String,
    /// Resolved V4L2 device, e.g. /dev/video0.
    device: String,
    live: bool,
    /// Viewers currently receiving this camera.
    viewers: usize,
    /// Encoder output, kbit/s.
    kbps: u64,
    packets: u64,
    /// Configured capture size "WxH" and fps.
    size: String,
    fps: u32,
}

fn cam_info(c: &video::Camera) -> CameraInfo {
    let (state, detail, device) = c.status();
    CameraInfo {
        id: c.cfg.id,
        name: c.cfg.name.clone(),
        role: c.cfg.role.clone(),
        state: state.into(),
        detail,
        device,
        live: state == "live",
        viewers: c.viewers.load(Ordering::Relaxed),
        kbps: c.kbps.load(Ordering::Relaxed),
        packets: c.packets.load(Ordering::Relaxed),
        size: c.cfg.size.clone(),
        fps: c.cfg.fps,
    }
}

/// {"type":"cams","cams":[…]}
fn cams_json(cams: &BTreeMap<usize, Arc<video::Camera>>) -> String {
    json!({ "type": "cams", "cams": cams.values().map(|c| cam_info(c)).collect::<Vec<_>>() }).to_string()
}

/// All cameras with live state.
#[utoipa::path(get, path = "/api/cameras", tag = "cameras", responses((status = 200, body = Vec<CameraInfo>)))]
async fn cameras(State(s): State<App>) -> Json<Vec<CameraInfo>> {
    Json(s.cams.values().map(|c| cam_info(c)).collect())
}

/// One camera.
#[utoipa::path(get, path = "/api/cameras/{id}", tag = "cameras", params(("id" = usize, Path, description = "camera id")),
    responses((status = 200, body = CameraInfo), (status = 404, description = "no such camera")))]
async fn camera(State(s): State<App>, Path(id): Path<usize>) -> Result<Json<CameraInfo>, ApiError> {
    s.cams.get(&id).map(|c| Json(cam_info(c))).ok_or_else(|| ApiError::not_found(format!("no camera {id}")))
}

/// Pan / tilt / zoom step for a camera: pan_left, pan_right, tilt_up, tilt_down, zoom_in, zoom_out, home, stop.
/// Same as WebSocket `{"cmd":"ptz","cam":<id>,"action":"<action>"}`.
#[utoipa::path(post, path = "/api/cameras/{id}/ptz/{action}", tag = "cameras",
    params(("id" = usize, Path, description = "camera id"), ("action" = PtzAction, Path, description = "step to make"),
           ("step" = Option<f64>, Query, description = "degrees per pan/tilt step (default 5)")),
    responses((status = 200, body = Ack), (status = 404, description = "no such camera")))]
async fn camera_ptz(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path((id, action)): Path<(usize, PtzAction)>, Query(q): Query<StepQuery>) -> Result<Json<Ack>, ApiError> {
    if !s.cams.contains_key(&id) {
        return Err(ApiError::not_found(format!("no camera {id}")));
    }
    let cmd = Command::Ptz { cam: id, action: Some(action), step: q.step, pan: None, tilt: None, zoom: None };
    Ok(Json(s.tel.handle_command(cmd, &peer.ip().to_string()).await))
}

#[derive(Deserialize, IntoParams)]
struct StepQuery {
    step: Option<f64>,
}

/// Zoom a camera in / out / reset (1x-8x). Same as WebSocket `{"cmd":"zoom","cam":<id>,"action":"in"}`.
#[utoipa::path(post, path = "/api/cameras/{id}/zoom/{action}", tag = "cameras",
    params(("id" = usize, Path, description = "camera id"), ("action" = ZoomAction, Path, description = "in | out | reset")),
    responses((status = 200, body = Ack), (status = 404, description = "no such camera")))]
async fn camera_zoom(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path((id, action)): Path<(usize, ZoomAction)>) -> Result<Json<Ack>, ApiError> {
    if !s.cams.contains_key(&id) {
        return Err(ApiError::not_found(format!("no camera {id}")));
    }
    Ok(Json(s.tel.handle_command(Command::Zoom { cam: id, zoom: None, action: Some(action) }, &peer.ip().to_string()).await))
}

/// WebRTC SDP offer from a browser (documentation only: the body is parsed as an RTCSessionDescription).
#[allow(dead_code)]
#[derive(Deserialize, ToSchema)]
struct SdpOffer {
    /// "offer"
    #[serde(rename = "type")]
    kind: String,
    sdp: String,
}

#[derive(Serialize, ToSchema)]
struct SdpAnswer {
    /// "answer"
    #[serde(rename = "type")]
    kind: String,
    sdp: String,
    /// Id of the new viewer session (`GET/DELETE /api/sessions/{id}`).
    session_id: u64,
}

#[derive(Deserialize, IntoParams)]
struct OfferQuery {
    /// Optional viewer name shown in `GET /api/sessions` (e.g. "tablet-1").
    client: Option<String>,
}

/// Start watching a camera: send a WebRTC offer (non-trickle, H.264), get the answer.
/// Every call opens a new independent viewer session, so any number of clients can watch any
/// camera at the same time. Media flows over UDP (ports 50000-50200 by default).
#[utoipa::path(post, path = "/api/cam/{id}/offer", tag = "cameras", request_body = SdpOffer,
    params(("id" = usize, Path, description = "camera id"), OfferQuery),
    responses((status = 200, body = SdpAnswer), (status = 404, description = "no such camera"), (status = 500, description = "WebRTC setup failed")))]
async fn offer(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<usize>, Query(q): Query<OfferQuery>, Json(body): Json<Value>) -> Result<Json<SdpAnswer>, ApiError> {
    let cam = s.cams.get(&id).cloned().ok_or_else(|| ApiError::not_found(format!("no camera {id}")))?;
    let offer: RTCSessionDescription = serde_json::from_value(body).map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("bad SDP offer: {e}")))?;
    let client = q.client.unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect();
    match s.peers.answer(cam, offer, peer.ip(), client).await {
        Ok((session_id, ans)) => Ok(Json(SdpAnswer { kind: ans.sdp_type.to_string(), sdp: ans.sdp, session_id })),
        Err(e) => {
            warn!("offer failed: {e:#}");
            Err(ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))
        }
    }
}

/// Open viewer sessions (who is watching which camera).
#[utoipa::path(get, path = "/api/sessions", tag = "cameras", responses((status = 200, body = Vec<peer::SessionInfo>)))]
async fn sessions(State(s): State<App>) -> Json<Vec<peer::SessionInfo>> {
    Json(s.peers.sessions())
}

/// One viewer session.
#[utoipa::path(get, path = "/api/sessions/{id}", tag = "cameras", params(("id" = u64, Path, description = "session id")),
    responses((status = 200, body = peer::SessionInfo), (status = 404, description = "no such session")))]
async fn session(State(s): State<App>, Path(id): Path<u64>) -> Result<Json<peer::SessionInfo>, ApiError> {
    s.peers.sessions().into_iter().find(|x| x.id == id).map(Json).ok_or_else(|| ApiError::not_found(format!("no session {id}")))
}

/// Close a viewer session (stop streaming to that client).
#[utoipa::path(delete, path = "/api/sessions/{id}", tag = "cameras", params(("id" = u64, Path, description = "session id")),
    responses((status = 204, description = "closed"), (status = 404, description = "no such session")))]
async fn close_session(State(s): State<App>, Path(id): Path<u64>) -> Result<StatusCode, ApiError> {
    if s.peers.close(id).await {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found(format!("no session {id}")))
    }
}

// ================================================================================================
// telemetry

#[derive(Serialize, ToSchema)]
struct TelemetryFrame {
    /// "vehicle" (live) | "stale" (vehicle silent, values frozen) | "none" (never received)
    source: String,
    /// Age of the newest vehicle data, ms (null = never received).
    age_ms: Option<u64>,
    ts_ms: u64,
    data: Telemetry,
}

/// Current vehicle telemetry (every field; `null` = never reported).
#[utoipa::path(get, path = "/api/telemetry", tag = "telemetry", responses((status = 200, body = TelemetryFrame)))]
async fn telemetry_get(State(s): State<App>) -> Json<TelemetryFrame> {
    Json(TelemetryFrame { source: s.tel.source().into(), age_ms: s.tel.age_ms(), ts_ms: video::now_ms(), data: s.tel.telemetry() })
}

/// One group of telemetry: navigation (satellite/GNSS + attitude), signal, power, thermal, mast, status.
#[utoipa::path(get, path = "/api/telemetry/{group}", tag = "telemetry",
    params(("group" = String, Path, description = "navigation | signal | power | thermal | mast | status")),
    responses((status = 200, description = "{source, age_ms, group, data:{…}}"), (status = 404, description = "unknown group")))]
async fn telemetry_group(State(s): State<App>, Path(group): Path<String>) -> Result<Json<Value>, ApiError> {
    let fields = telemetry::GROUPS
        .iter()
        .find(|(g, _)| *g == group)
        .map(|(_, f)| *f)
        .ok_or_else(|| ApiError::not_found(format!("unknown group {group:?}: navigation | signal | power | thermal | mast | status")))?;
    let all = serde_json::to_value(s.tel.telemetry()).unwrap_or_default();
    let data: serde_json::Map<String, Value> = fields.iter().map(|f| (f.to_string(), all.get(*f).cloned().unwrap_or(Value::Null))).collect();
    Ok(Json(json!({"source": s.tel.source(), "age_ms": s.tel.age_ms(), "group": group, "data": data})))
}

#[derive(Serialize, ToSchema)]
struct IngestResult {
    ok: bool,
    /// Known fields applied (unknown keys are ignored).
    applied: usize,
}

/// Vehicle → backend: send telemetry over HTTP (alternative to UDP 14560). Any subset of the
/// telemetry fields; they are merged into the current state and pushed to every console.
#[utoipa::path(post, path = "/api/telemetry", tag = "telemetry", request_body = Telemetry,
    responses((status = 200, body = IngestResult), (status = 400, description = "not a JSON object / wrong field type")))]
async fn telemetry_post(State(s): State<App>, Json(patch): Json<Value>) -> Result<Json<IngestResult>, ApiError> {
    s.tel.ingest(&patch).map(|n| Json(IngestResult { ok: true, applied: n })).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))
}

// ================================================================================================
// control

/// What the operators have commanded: E-STOP, speed limit, mode, pan/tilt/zoom per camera.
#[utoipa::path(get, path = "/api/control", tag = "control", responses((status = 200, body = ControlState)))]
async fn control_get(State(s): State<App>) -> Json<ControlState> {
    Json(s.tel.control())
}

/// Any command, same JSON as on the WebSocket, e.g. `{"cmd":"estop","estop":true}`,
/// `{"cmd":"speed","limit":40}`, `{"cmd":"ptz","cam":1,"action":"pan_left"}`, `{"cmd":"zoom","cam":0,"zoom":2}`.
#[utoipa::path(post, path = "/api/command", tag = "control", request_body = Command, responses((status = 200, body = Ack)))]
async fn command_post(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Json(cmd): Json<Command>) -> Json<Ack> {
    Json(s.tel.handle_command(cmd, &peer.ip().to_string()).await)
}

#[derive(Deserialize, ToSchema)]
struct EstopReq {
    /// true = latch the emergency stop, false = release it.
    estop: bool,
}
/// Latch / release the emergency stop. Forwarded to the vehicle 5 times as `{"cmd":"estop","estop":true}`.
#[utoipa::path(post, path = "/api/control/estop", tag = "control", request_body = EstopReq, responses((status = 200, body = Ack)))]
async fn estop_post(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Json(r): Json<EstopReq>) -> Json<Ack> {
    Json(s.tel.handle_command(Command::Estop { estop: r.estop }, &peer.ip().to_string()).await)
}

#[derive(Deserialize, ToSchema)]
struct SpeedReq {
    /// Absolute speed limit, % (10-100).
    limit: Option<i32>,
    /// Or change it relatively, e.g. 10 / -10.
    delta: Option<i32>,
}
/// Set / step the speed limit. Forwarded as `{"cmd":"speed","speed_limit":N}`.
#[utoipa::path(post, path = "/api/control/speed", tag = "control", request_body = SpeedReq, responses((status = 200, body = Ack)))]
async fn speed_post(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Json(r): Json<SpeedReq>) -> Json<Ack> {
    Json(s.tel.handle_command(Command::Speed { limit: r.limit, delta: r.delta }, &peer.ip().to_string()).await)
}

#[derive(Deserialize, ToSchema)]
struct PtzReq {
    /// Camera id.
    cam: usize,
    /// Step to make (pan_left, pan_right, tilt_up, tilt_down, zoom_in, zoom_out, home, stop).
    action: Option<PtzAction>,
    /// Degrees per pan/tilt step (default 5).
    step: Option<f64>,
    /// Absolute pan / tilt (degrees) and zoom (1-8x).
    pan: Option<f64>,
    tilt: Option<f64>,
    zoom: Option<f64>,
}
/// Pan / tilt / zoom a camera (step or absolute).
#[utoipa::path(post, path = "/api/control/ptz", tag = "control", request_body = PtzReq, responses((status = 200, body = Ack)))]
async fn ptz_post(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Json(r): Json<PtzReq>) -> Json<Ack> {
    let cmd = Command::Ptz { cam: r.cam, action: r.action, step: r.step, pan: r.pan, tilt: r.tilt, zoom: r.zoom };
    Json(s.tel.handle_command(cmd, &peer.ip().to_string()).await)
}

#[derive(Deserialize, ToSchema)]
struct ZoomReq {
    cam: usize,
    /// Absolute zoom, 1-8x.
    zoom: Option<f64>,
    /// Or in / out / reset.
    action: Option<ZoomAction>,
}
/// Zoom the selected camera (absolute or in/out/reset).
#[utoipa::path(post, path = "/api/control/zoom", tag = "control", request_body = ZoomReq, responses((status = 200, body = Ack)))]
async fn zoom_post(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Json(r): Json<ZoomReq>) -> Json<Ack> {
    Json(s.tel.handle_command(Command::Zoom { cam: r.cam, zoom: r.zoom, action: r.action }, &peer.ip().to_string()).await)
}

#[derive(Deserialize, ToSchema)]
struct ModeReq {
    /// "recon" | "patrol" (refused while E-STOP is latched).
    mode: String,
}
/// Set the mission mode.
#[utoipa::path(post, path = "/api/control/mode", tag = "control", request_body = ModeReq, responses((status = 200, body = Ack)))]
async fn mode_post(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Json(r): Json<ModeReq>) -> Json<Ack> {
    Json(s.tel.handle_command(Command::Mode { mode: r.mode }, &peer.ip().to_string()).await)
}

// ================================================================================================
// system + logs

/// UGV computer health: CPU, memory, temperatures, disks, network, GPU, backend process.
#[utoipa::path(get, path = "/api/system", tag = "system", responses((status = 200, body = system::SystemStatus)))]
async fn system_get(State(s): State<App>) -> Json<system::SystemStatus> {
    Json(s.sys.snapshot())
}

#[derive(Deserialize, IntoParams)]
struct LogsQuery {
    /// Only lines with seq > after (poll with the last `last_seq` you got).
    after: Option<u64>,
    /// Max lines (default 500, max 5000).
    limit: Option<usize>,
    /// Minimum level: error | warn | info | debug | trace.
    level: Option<String>,
    /// Text filter (case-insensitive, message or module).
    q: Option<String>,
}

#[derive(Serialize, ToSchema)]
struct LogsResponse {
    /// Newest sequence number in the backend (pass it as `after` next time).
    last_seq: u64,
    entries: Vec<logs::LogEntry>,
}

/// Backend log lines (newest last) from memory. Full history is in the daily files (`/api/logs/files`).
#[utoipa::path(get, path = "/api/logs", tag = "logs", params(LogsQuery), responses((status = 200, body = LogsResponse)))]
async fn logs_get(Query(q): Query<LogsQuery>) -> Json<LogsResponse> {
    let h = logs::hub();
    let level = q.level.as_deref().and_then(|l| l.parse::<tracing::Level>().ok());
    let entries = h.query(q.after.unwrap_or(0), q.limit.unwrap_or(500).clamp(1, 5000), level, q.q.as_deref());
    Json(LogsResponse { last_seq: h.last_seq(), entries })
}

#[derive(Serialize, ToSchema)]
struct LogFile {
    name: String,
    bytes: u64,
}

/// Log files on disk, newest first: daily backend logs (7 days kept) and `service-events.log`
/// (every service start / stop: how it ended and who stopped it).
#[utoipa::path(get, path = "/api/logs/files", tag = "logs", responses((status = 200, body = Vec<LogFile>)))]
async fn log_files() -> Json<Vec<LogFile>> {
    Json(logs::hub().files().into_iter().map(|(name, bytes)| LogFile { name, bytes }).collect())
}

#[derive(Deserialize, IntoParams)]
struct FileQuery {
    /// Only the last N lines (for phones); omit for the whole file.
    tail: Option<usize>,
    /// `1` = show in the browser instead of downloading.
    inline: Option<u8>,
}

/// One log file as plain text (whole file, or `?tail=N` last lines).
#[utoipa::path(get, path = "/api/logs/files/{name}", tag = "logs", params(("name" = String, Path, description = "file name from /api/logs/files"), FileQuery),
    responses((status = 200, description = "text/plain log file", content_type = "text/plain"), (status = 404, description = "no such file")))]
async fn log_file(Path(name): Path<String>, Query(q): Query<FileQuery>) -> Result<Response, ApiError> {
    let h = logs::hub();
    if !h.files().iter().any(|(n, _)| *n == name) {
        return Err(ApiError::not_found(format!("no log file {name:?}")));
    }
    let raw = tokio::fs::read(std::path::Path::new(&h.dir).join(&name)).await.map_err(|e| ApiError::not_found(e.to_string()))?;
    let body = match q.tail {
        Some(n) => {
            let txt = String::from_utf8_lossy(&raw);
            let lines: Vec<&str> = txt.lines().collect();
            lines[lines.len().saturating_sub(n.max(1))..].join("\n").into_bytes()
        }
        None => raw,
    };
    let disp = if q.inline == Some(1) || q.tail.is_some() { "inline".to_string() } else { format!("attachment; filename=\"{name}\"") };
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, disp)], body).into_response())
}

// ================================================================================================
// WebSocket

/// `{"type":"telemetry", …}` - vehicle telemetry, 10 Hz.
#[derive(Serialize, ToSchema)]
struct WsTelemetry {
    /// "telemetry"
    #[serde(rename = "type")]
    kind: String,
    source: String,
    age_ms: Option<u64>,
    seq: u64,
    ts_ms: u64,
    data: Telemetry,
}
/// `{"type":"control","data":{…}}` - on every change and once a second.
#[derive(Serialize, ToSchema)]
struct WsControl {
    /// "control"
    #[serde(rename = "type")]
    kind: String,
    data: ControlState,
}
/// `{"type":"cams","cams":[…]}` - camera health, 1 Hz.
#[derive(Serialize, ToSchema)]
struct WsCams {
    /// "cams"
    #[serde(rename = "type")]
    kind: String,
    cams: Vec<CameraInfo>,
}
/// `{"type":"system","data":{…}}` - UGV computer health, 1 Hz.
#[derive(Serialize, ToSchema)]
struct WsSystem {
    /// "system"
    #[serde(rename = "type")]
    kind: String,
    data: system::SystemStatus,
}
/// `{"type":"log","entry":{…}}` - live backend log line (after `{"cmd":"logs","enabled":true}`).
#[derive(Serialize, ToSchema)]
struct WsLog {
    /// "log"
    #[serde(rename = "type")]
    kind: String,
    entry: logs::LogEntry,
}

#[derive(Deserialize, IntoParams)]
struct WsQuery {
    /// Optional console name shown in `GET /api/operators`.
    client: Option<String>,
}

/// **WebSocket** (`ws://<host>:8088/ws`) - live data out, commands in. Upgrade with a normal
/// WebSocket client; any number of consoles may connect.
///
/// **Backend → client** (JSON text frames):
/// * `{"type":"telemetry","source":"vehicle|stale|none","age_ms":…,"seq":…,"ts_ms":…,"data":{…Telemetry}}` - 10 Hz
/// * `{"type":"control","data":{"estop":false,"speed_limit":50,"mode":"recon","ptz":{"0":{"pan":0,"tilt":0,"zoom":1}},…}}` - on change + 1 Hz
/// * `{"type":"cams","cams":[{"id":0,"state":"live",…}]}` - 1 Hz
/// * `{"type":"system","data":{…SystemStatus}}` - 1 Hz
/// * `{"type":"ack","cmd":"…","ok":true,"detail":"…","control":{…}}` - reply to each command
/// * `{"type":"log","entry":{"seq":…,"ts_ms":…,"level":"INFO","target":"…","message":"…"}}` - only after `{"cmd":"logs","enabled":true}`
/// * `{"type":"error","detail":"…"}` - unparseable command
///
/// **Client → backend** (same JSON as `POST /api/command`):
/// * `{"cmd":"estop","estop":true}` / `{"cmd":"estop","estop":false}`
/// * `{"cmd":"speed","limit":60}` / `{"cmd":"speed","delta":10}` / `{"cmd":"speed","delta":-10}`
/// * `{"cmd":"ptz","cam":1,"action":"pan_left"}` - actions pan_left, pan_right, tilt_up, tilt_down, zoom_in, zoom_out, home, stop; optional `"step":5`
/// * `{"cmd":"ptz","cam":1,"pan":30,"tilt":-10,"zoom":2}` - absolute
/// * `{"cmd":"zoom","cam":0,"action":"in"}` / `"out"` / `"reset"`, or `{"cmd":"zoom","cam":0,"zoom":2.5}`
/// * `{"cmd":"mode","mode":"recon"}` / `"patrol"`
/// * `{"cmd":"logs","enabled":true}` - start / stop live log lines
/// * `{"cmd":"ping"}`
#[utoipa::path(get, path = "/ws", tag = "websocket", params(WsQuery),
    responses((status = 101, description = "Switching protocols - WebSocket session (see the description for the message formats)")))]
async fn ws(State(s): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Query(q): Query<WsQuery>, up: WebSocketUpgrade) -> Response {
    let client = q.client.unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect();
    up.on_upgrade(move |sock| ws_session(s, sock, peer, client))
}

async fn ws_session(s: App, mut sock: WebSocket, peer: SocketAddr, client: String) {
    let id = s.ops.next.fetch_add(1, Ordering::Relaxed) + 1;
    let who = if client.is_empty() { peer.ip().to_string() } else { format!("{} ({client})", peer.ip()) };
    s.ops.list.lock().unwrap().insert(id, OperatorInfo { id, ip: peer.ip().to_string(), client: client.clone(), connected_ms: video::now_ms(), logs: false, commands: 0 });
    s.tel.operators.fetch_add(1, Ordering::Relaxed);
    info!(%who, "operator connected");
    let mut rx = s.tel.tx.subscribe();
    let mut log_rx: Option<tokio::sync::broadcast::Receiver<logs::LogEntry>> = None;

    // Current state straight away (no waiting for the next periodic push).
    let hello = [s.tel.control_json(), cams_json(&s.cams), json!({"type":"system","data":s.sys.snapshot()}).to_string(), s.tel.snapshot_json()];
    for m in hello {
        if sock.send(Message::Text(m.into())).await.is_err() {
            break;
        }
    }

    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(m) => { if sock.send(Message::Text(m.to_string().into())).await.is_err() { break; } }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue, // stale frames are worthless
                Err(_) => break,
            },
            l = async { match log_rx.as_mut() { Some(r) => r.recv().await, None => std::future::pending().await } } => match l {
                Ok(e) => {
                    let m = json!({"type":"log","entry":e}).to_string();
                    if sock.send(Message::Text(m.into())).await.is_err() { break; }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => log_rx = None,
            },
            inc = sock.recv() => match inc {
                Some(Ok(Message::Text(t))) => match serde_json::from_str::<Command>(&t) {
                    Ok(Command::Logs { enabled }) => {
                        log_rx = enabled.then(|| logs::hub().tx.subscribe());
                        if let Some(o) = s.ops.list.lock().unwrap().get_mut(&id) { o.logs = enabled; }
                        let ack = json!({"type":"ack","cmd":"logs","ok":true,"detail": if enabled {"live logs on"} else {"live logs off"},"control":s.tel.control()});
                        if sock.send(Message::Text(ack.to_string().into())).await.is_err() { break; }
                    }
                    Ok(cmd) => {
                        if let Some(o) = s.ops.list.lock().unwrap().get_mut(&id) { o.commands += 1; }
                        let ack = s.tel.handle_command(cmd, &who).await;
                        let txt = serde_json::to_string(&ack).unwrap_or_default();
                        if sock.send(Message::Text(txt.into())).await.is_err() { break; }
                    }
                    Err(e) => { let _ = sock.send(Message::Text(json!({"type":"error","detail":e.to_string()}).to_string().into())).await; }
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    s.ops.list.lock().unwrap().remove(&id);
    s.tel.operators.fetch_sub(1, Ordering::Relaxed);
    info!(%who, "operator disconnected");
}

// ================================================================================================

struct ApiError(StatusCode, String);
impl ApiError {
    fn not_found(m: String) -> Self {
        Self(StatusCode::NOT_FOUND, m)
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

/// Waits for a stop request and logs how the backend is being stopped.
/// (SIGKILL / `kill -9` / out-of-memory cannot be caught: the service's stop hook records those,
/// see backend/service/kavach-service-event.sh -> logs/service-events.log.)
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let sig = |k: tokio::signal::unix::SignalKind| async move {
        match tokio::signal::unix::signal(k) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(unix)]
    {
        use tokio::signal::unix::SignalKind;
        tokio::select! {
            _ = ctrl_c => warn!("STOP: SIGINT received (Ctrl+C in the terminal) - shutting down"),
            _ = sig(SignalKind::terminate()) => warn!("STOP: SIGTERM received (systemctl stop/restart, kill <pid>, or system shutdown) - shutting down"),
            _ = sig(SignalKind::hangup()) => warn!("STOP: SIGHUP received (terminal closed) - shutting down"),
            _ = sig(SignalKind::quit()) => warn!("STOP: SIGQUIT received - shutting down"),
        }
    }
    #[cfg(not(unix))]
    {
        ctrl_c.await;
        warn!("STOP: Ctrl+C received - shutting down");
    }
}
