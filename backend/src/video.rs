//! Per-camera RTP hub.
//!
//! encoder --RTP/UDP(loopback)--> [ingest] --> broadcast --> one forwarder per WebRTC viewer
//!
//! Low-latency rules baked in here:
//!   * a late/slow viewer never builds a queue: on overflow it *drops* and waits for the next keyframe;
//!   * the most recent GOP (from the last SPS) is cached, so a new viewer starts decoding immediately
//!     instead of waiting up to one GOP for a keyframe;
//!   * sequence numbers are rewritten per viewer so cached + live packets form one continuous stream.

use crate::config::CameraCfg;
use bytes::Bytes;
use rtc::rtp::packet::Packet;
use rtc::shared::marshal::Unmarshal;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::broadcast;
use tracing::{info, warn};

pub const MAX_GOP_PACKETS: usize = 4000;

/// Hardware / encoder state as last reported by the supervisor. "live" is derived from packets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HwState {
    Starting,
    Disconnected,
    Error,
}

#[derive(Clone, Debug)]
pub struct Hw {
    pub state: HwState,
    pub detail: String,
    /// V4L2 node in use ("" when none).
    pub device: String,
}

pub struct Camera {
    pub cfg: CameraCfg,
    pub tx: broadcast::Sender<Arc<Packet>>,
    /// Packets from the most recent SPS (keyframe start) to now.
    gop: Mutex<Vec<Arc<Packet>>>,
    pub packets: AtomicU64,
    pub bytes: AtomicU64,
    pub last_pkt_ms: AtomicU64,
    pub kbps: AtomicU64,
    pub viewers: AtomicUsize,
    pub hw: Mutex<Hw>,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// H.264 over RTP (RFC 6184): does this packet carry an SPS NAL (start of a keyframe access unit)?
pub fn is_keyframe_start(payload: &[u8]) -> bool {
    if payload.is_empty() {
        return false;
    }
    match payload[0] & 0x1f {
        7 => true,
        24 => {
            // STAP-A: [hdr][size16][nal]...
            let mut off = 1;
            while off + 3 <= payload.len() {
                let size = u16::from_be_bytes([payload[off], payload[off + 1]]) as usize;
                if payload[off + 2] & 0x1f == 7 {
                    return true;
                }
                off += 2 + size;
            }
            false
        }
        28 => payload.len() > 1 && payload[1] & 0x80 != 0 && payload[1] & 0x1f == 7,
        _ => false,
    }
}

impl Camera {
    pub fn new(cfg: CameraCfg) -> Arc<Self> {
        // ~0.5 s of 5 Mbit/s video; deliberately small - see module docs.
        let (tx, _) = broadcast::channel(512);
        Arc::new(Self {
            cfg,
            tx,
            gop: Mutex::new(Vec::new()),
            packets: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            last_pkt_ms: AtomicU64::new(0),
            kbps: AtomicU64::new(0),
            viewers: AtomicUsize::new(0),
            hw: Mutex::new(Hw { state: HwState::Starting, detail: "waiting for video".into(), device: String::new() }),
        })
    }

    pub fn set_hw(&self, state: HwState, detail: impl Into<String>, device: &str) {
        let mut h = self.hw.lock().unwrap();
        h.state = state;
        h.detail = detail.into();
        h.device = device.to_string();
    }

    /// ("live" | "starting" | "disconnected" | "error", human detail, device)
    pub fn status(&self) -> (&'static str, String, String) {
        let h = self.hw.lock().unwrap().clone();
        // An unplug reported by the supervisor wins at once (packets may still be in flight).
        if self.is_live() && h.state != HwState::Disconnected {
            return ("live", String::new(), h.device);
        }
        let s = match h.state {
            HwState::Starting => "starting",
            HwState::Disconnected => "disconnected",
            HwState::Error => "error",
        };
        (s, h.detail, h.device)
    }

    /// Forget the cached keyframe group (camera gone: never replay a stale picture to new viewers).
    pub fn clear_gop(&self) {
        self.gop.lock().unwrap().clear();
    }

    /// Milliseconds since the last RTP packet (u64::MAX if never).
    pub fn ms_since_packet(&self) -> u64 {
        match self.last_pkt_ms.load(Ordering::Relaxed) {
            0 => u64::MAX,
            t => now_ms().saturating_sub(t),
        }
    }

    pub fn is_live(&self) -> bool {
        let last = self.last_pkt_ms.load(Ordering::Relaxed);
        last != 0 && now_ms().saturating_sub(last) < 1500
    }

    /// Atomically take the cached GOP and a live receiver (no gap, no duplicate).
    pub fn subscribe_with_gop(&self) -> (Vec<Arc<Packet>>, broadcast::Receiver<Arc<Packet>>) {
        let g = self.gop.lock().unwrap();
        let rx = self.tx.subscribe();
        (g.clone(), rx)
    }

    /// Receive RTP from the local encoder forever.
    pub async fn run_ingest(self: Arc<Self>) -> anyhow::Result<()> {
        let port = self.cfg.rtp_port();
        let sock = {
            let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None)?;
            let _ = s.set_recv_buffer_size(4 * 1024 * 1024);
            s.set_reuse_address(true)?;
            s.bind(&std::net::SocketAddr::from(([127, 0, 0, 1], port)).into())?;
            s.set_nonblocking(true)?;
            UdpSocket::from_std(s.into())?
        };
        // ffmpeg's RTP muxer also sends RTCP SR to port+1; swallow it (avoids ICMP refusals).
        if let Ok(rtcp) = UdpSocket::bind(("127.0.0.1", port + 1)).await {
            tokio::spawn(async move {
                let mut b = [0u8; 1500];
                while rtcp.recv_from(&mut b).await.is_ok() {}
            });
        }
        info!(cam = self.cfg.id, port, "RTP ingest listening");

        // bitrate meter
        {
            let me = self.clone();
            tokio::spawn(async move {
                let mut last = 0u64;
                let mut t = tokio::time::interval(Duration::from_secs(1));
                loop {
                    t.tick().await;
                    let b = me.bytes.load(Ordering::Relaxed);
                    me.kbps.store((b - last) * 8 / 1000, Ordering::Relaxed);
                    last = b;
                }
            });
        }

        let mut buf = vec![0u8; 2048];
        loop {
            let (n, _) = sock.recv_from(&mut buf).await?;
            let mut b = Bytes::copy_from_slice(&buf[..n]);
            let pkt = match Packet::unmarshal(&mut b) {
                Ok(p) => Arc::new(p),
                Err(e) => {
                    warn!(cam = self.cfg.id, "bad RTP: {e}");
                    continue;
                }
            };
            self.packets.fetch_add(1, Ordering::Relaxed);
            self.bytes.fetch_add(n as u64, Ordering::Relaxed);
            self.last_pkt_ms.store(now_ms(), Ordering::Relaxed);

            let mut g = self.gop.lock().unwrap();
            if is_keyframe_start(&pkt.payload) {
                g.clear();
            }
            if g.len() < MAX_GOP_PACKETS {
                g.push(pkt.clone());
            }
            let _ = self.tx.send(pkt); // Err = nobody watching; fine
            drop(g);
        }
    }
}

