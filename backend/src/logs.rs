//! Backend logs: stdout + a daily log file (kept on disk) + an in-memory ring that the API and the
//! console's LOGS view read (`GET /api/logs`, WebSocket `{"cmd":"logs","enabled":true}`).

use serde::Serialize;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};
use utoipa::ToSchema;

/// One backend log line.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LogEntry {
    /// Increasing sequence number (use it as `after` to fetch only newer lines).
    pub seq: u64,
    /// Unix time, milliseconds.
    pub ts_ms: u64,
    /// ERROR | WARN | INFO | DEBUG | TRACE
    pub level: String,
    /// Rust module that logged it (e.g. `ugv_backend::peer`).
    pub target: String,
    pub message: String,
}

pub struct LogHub {
    ring: Mutex<VecDeque<LogEntry>>,
    cap: usize,
    seq: AtomicU64,
    pub tx: broadcast::Sender<LogEntry>,
    pub dir: String,
}

static HUB: OnceLock<Arc<LogHub>> = OnceLock::new();

pub fn hub() -> Arc<LogHub> {
    HUB.get().cloned().expect("logs::init not called")
}

impl LogHub {
    fn push(&self, level: &Level, target: &str, message: String) {
        let e = LogEntry {
            seq: self.seq.fetch_add(1, Ordering::Relaxed) + 1,
            ts_ms: crate::video::now_ms(),
            level: level.to_string(),
            target: target.to_string(),
            message,
        };
        {
            let mut r = self.ring.lock().unwrap();
            r.push_back(e.clone());
            while r.len() > self.cap {
                r.pop_front();
            }
        }
        let _ = self.tx.send(e);
    }

    /// Newest-last list of entries with `seq > after`, at most `limit`, filtered by minimum level and text.
    pub fn query(&self, after: u64, limit: usize, min_level: Option<Level>, q: Option<&str>) -> Vec<LogEntry> {
        let q = q.map(|s| s.to_lowercase());
        let r = self.ring.lock().unwrap();
        let mut out: Vec<LogEntry> = r
            .iter()
            .rev()
            .filter(|e| e.seq > after)
            .filter(|e| min_level.map_or(true, |m| e.level.parse::<Level>().map_or(true, |l| l <= m)))
            .filter(|e| q.as_ref().map_or(true, |q| e.message.to_lowercase().contains(q) || e.target.to_lowercase().contains(q)))
            .take(limit)
            .cloned()
            .collect();
        out.reverse();
        out
    }

    pub fn last_seq(&self) -> u64 {
        self.seq.load(Ordering::Relaxed)
    }

    /// Log files on disk, newest first: (name, bytes).
    pub fn files(&self) -> Vec<(String, u64)> {
        let mut v: Vec<(String, u64)> = std::fs::read_dir(&self.dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                    .map(|e| (e.file_name().to_string_lossy().into_owned(), e.metadata().map(|m| m.len()).unwrap_or(0)))
                    .collect()
            })
            .unwrap_or_default();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        v
    }
}

/// Captures every event that passes the filter into the ring.
struct RingLayer(Arc<LogHub>);

struct MsgVisitor(String);
impl Visit for MsgVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => {
                let _ = write!(self.0, "{value:?}");
            }
            // bookkeeping fields of records bridged from the `log` crate (webrtc-rs logs that way)
            n if n.starts_with("log.") => {}
            n => {
                let _ = write!(self.0, " {n}={value:?}");
            }
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "message" => self.0.push_str(value),
            n if n.starts_with("log.") => {}
            n => {
                let _ = write!(self.0, " {n}={value}");
            }
        }
    }
}

impl<S: Subscriber> Layer<S> for RingLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        use tracing_log::NormalizeEvent;
        let mut v = MsgVisitor(String::new());
        event.record(&mut v);
        let msg = v.0.trim_start().to_string();
        // the real module of a record bridged from the `log` crate, not "log"
        let meta = event.normalized_metadata();
        let meta = meta.as_ref().unwrap_or_else(|| event.metadata());
        self.0.push(meta.level(), meta.target(), msg);
    }
}

/// Sets up logging. Returns the file writer guard: keep it alive for the life of the process.
pub fn init(dir: &str, ring_cap: usize, keep_days: usize) -> tracing_appender::non_blocking::WorkerGuard {
    let _ = std::fs::create_dir_all(dir);
    let (tx, _) = broadcast::channel(512);
    let hub = Arc::new(LogHub { ring: Mutex::new(VecDeque::with_capacity(ring_cap)), cap: ring_cap.max(100), seq: AtomicU64::new(0), tx, dir: dir.to_string() });
    let _ = HUB.set(hub.clone());

    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("kavach-backend")
        .filename_suffix("log")
        .max_log_files(keep_days.max(1))
        .build(dir)
        .unwrap_or_else(|_| tracing_appender::rolling::daily(dir, "kavach-backend.log"));
    let (file_writer, guard) = tracing_appender::non_blocking(file);

    // webrtc-rs is chatty at WARN about harmless ICE events (stray VPN candidates, late STUN packets)
    let filter = || {
        EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "info,webrtc=warn,rtc=warn,rtc::peer_connection::handler=error,rtc_ice=error,rtc_dtls=error,rtc_srtp=error,webrtc_ice=error,webrtc_dtls=error".into())
    };
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(filter()))
        .with(tracing_subscriber::fmt::layer().with_ansi(false).with_writer(file_writer).with_filter(filter()))
        .with(RingLayer(hub).with_filter(filter()))
        .init();
    guard
}
