//! WebRTC viewers (one PeerConnection per browser per camera).
//!
//! Transport is pure UDP: ICE (host candidates, no STUN/TURN - works on an isolated radio
//! network), DTLS-SRTP for media. NACK retransmission / RTCP reports come from the default
//! interceptor chain. No server-side bandwidth probing: the encoder bitrate is fixed and
//! deliberately chosen to fit the link (see config `bitrate_kbps`).

use crate::config::WebrtcCfg;
use crate::video::{is_keyframe_start, Camera};
use anyhow::{anyhow, Context, Result};
use rtc::interceptor::Registry;
use rtc::media_stream::MediaStreamTrack;
use rtc::peer_connection::configuration::interceptor_registry::register_default_interceptors;
use rtc::peer_connection::configuration::media_engine::{MediaEngine, MIME_TYPE_H264};
use rtc::peer_connection::configuration::setting_engine::SettingEngineBuilder;
use rtc::peer_connection::configuration::RTCConfigurationBuilder;
use rtc::peer_connection::sdp::RTCSessionDescription;
use rtc::peer_connection::transport::RTCIceCandidateType;
use rtc::rtp_transceiver::rtp_sender::{RTCPFeedback, RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters, RtpCodecKind};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};
use webrtc::media_stream::track_local::static_rtp::TrackLocalStaticRTP;
use webrtc::media_stream::track_local::TrackLocal;
use webrtc::peer_connection::{
    PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCIceGatheringState, RTCPeerConnectionState,
};
use webrtc::runtime::{channel, default_runtime, Sender};

/// Constrained Baseline, packetization-mode 1 - what every browser offers and hardware-decodes.
const H264_FMTP: &str = "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f";

pub struct PeerHub {
    cfg: WebrtcCfg,
    next_id: AtomicU64,
    next_port: AtomicU16,
    peers: Mutex<HashMap<u64, Session>>,
}

/// One viewer session = one WebRTC PeerConnection = one camera stream to one client.
/// Any number of clients may watch the same camera at once (each gets its own session).
struct Session {
    pc: Arc<dyn PeerConnection>,
    cam: usize,
    cam_name: String,
    client_ip: IpAddr,
    client: String,
    created_ms: u64,
    state: Arc<Mutex<String>>,
}

/// `GET /api/sessions` entry.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct SessionInfo {
    /// Session id (returned by `POST /api/cam/{id}/offer`).
    pub id: u64,
    /// Camera id.
    pub cam: usize,
    pub camera_name: String,
    /// Viewer address.
    pub client_ip: String,
    /// Viewer name given with `?client=` on the offer (e.g. "tablet-1"), else empty.
    pub client: String,
    /// Unix ms when the session was created.
    pub created_ms: u64,
    pub age_s: u64,
    /// WebRTC connection state: new | connecting | connected | disconnected | failed | closed.
    pub state: String,
}

struct Viewer {
    id: u64,
    cam: Arc<Camera>,
    track: Arc<TrackLocalStaticRTP>,
    ssrc: u32,
    /// Payload type the browser negotiated for H.264 (differs per browser; read from the answer SDP).
    pt: Arc<AtomicU8>,
    hub: Arc<PeerHub>,
    gather_tx: Sender<()>,
    fwd: Mutex<Option<JoinHandle<()>>>,
    state: Arc<Mutex<String>>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Viewer {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            let _ = self.gather_tx.try_send(());
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        info!(cam = self.cam.cfg.id, viewer = self.id, "peer state: {state}");
        *self.state.lock().unwrap() = state.to_string();
        match state {
            RTCPeerConnectionState::Connected => {
                let mut f = self.fwd.lock().unwrap();
                if f.is_none() {
                    self.cam.viewers.fetch_add(1, Ordering::Relaxed);
                    *f = Some(tokio::spawn(forward(self.cam.clone(), self.track.clone(), self.ssrc, self.pt.clone())));
                }
            }
            RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed => {
                if let Some(h) = self.fwd.lock().unwrap().take() {
                    h.abort();
                    self.cam.viewers.fetch_sub(1, Ordering::Relaxed);
                }
                let sess = self.hub.peers.lock().unwrap().remove(&self.id);
                if let Some(sess) = sess {
                    tokio::spawn(async move {
                        let _ = sess.pc.close().await;
                    });
                }
            }
            _ => {}
        }
    }
}

/// Feed one viewer: cached GOP first (instant start), then live. Never queue: drop + resync.
///
/// Per viewer the stream is made continuous: SSRC, payload type and sequence numbers are rewritten,
/// and when the encoder restarts (camera re-plugged -> new RTP session with a new random timestamp
/// base) the timestamps are re-based so the browser's decoder simply continues.
async fn forward(cam: Arc<Camera>, track: Arc<TrackLocalStaticRTP>, ssrc: u32, pt: Arc<AtomicU8>) {
    struct Rewriter {
        ssrc: u32,
        seq: u16,
        src_ssrc: Option<u32>,
        ts_off: u32,
        last_ts: u32,
    }
    impl Rewriter {
        /// Returns None when a source change was detected and we must wait for its keyframe.
        fn apply(&mut self, p: &rtc::rtp::packet::Packet, pt: u8, need_key: &mut bool) -> Option<rtc::rtp::packet::Packet> {
            if self.src_ssrc != Some(p.header.ssrc) {
                if self.src_ssrc.is_some() {
                    // new encoder session: continue one frame (90 kHz / 30 fps) after the last output
                    self.ts_off = self.last_ts.wrapping_add(3000).wrapping_sub(p.header.timestamp);
                    *need_key = true;
                }
                self.src_ssrc = Some(p.header.ssrc);
            }
            if *need_key {
                if !is_keyframe_start(&p.payload) {
                    return None;
                }
                *need_key = false;
            }
            let mut pk = p.clone();
            pk.header.ssrc = self.ssrc;
            pk.header.payload_type = pt;
            pk.header.sequence_number = self.seq;
            pk.header.timestamp = p.header.timestamp.wrapping_add(self.ts_off);
            self.seq = self.seq.wrapping_add(1);
            self.last_ts = pk.header.timestamp;
            Some(pk)
        }
    }

    let (gop, mut rx) = cam.subscribe_with_gop();
    let mut rw = Rewriter { ssrc, seq: rand::random(), src_ssrc: None, ts_off: 0, last_ts: 0 };
    let mut need_key = false;
    for p in gop.iter() {
        if let Some(pk) = rw.apply(p, pt.load(Ordering::Relaxed), &mut need_key) {
            let _ = track.write_rtp(pk).await;
        }
    }
    loop {
        match rx.recv().await {
            Ok(p) => {
                if let Some(pk) = rw.apply(&p, pt.load(Ordering::Relaxed), &mut need_key) {
                    if let Err(e) = track.write_rtp(pk).await {
                        debug!("write_rtp: {e}");
                    }
                }
            }
            Err(RecvError::Lagged(n)) => {
                warn!(cam = cam.cfg.id, dropped = n, "viewer too slow - dropping until next keyframe");
                need_key = true;
            }
            Err(RecvError::Closed) => break,
        }
    }
}

impl PeerHub {
    pub fn new(cfg: WebrtcCfg) -> Arc<Self> {
        Arc::new(Self {
            next_port: AtomicU16::new(cfg.udp_port_min),
            cfg,
            next_id: AtomicU64::new(1),
            peers: Mutex::new(HashMap::new()),
        })
    }

    pub fn peer_count(&self) -> usize {
        self.peers.lock().unwrap().len()
    }

    /// Every open viewer session, oldest first.
    pub fn sessions(&self) -> Vec<SessionInfo> {
        let now = crate::video::now_ms();
        let mut v: Vec<SessionInfo> = self
            .peers
            .lock()
            .unwrap()
            .iter()
            .map(|(id, s)| SessionInfo {
                id: *id,
                cam: s.cam,
                camera_name: s.cam_name.clone(),
                client_ip: s.client_ip.to_string(),
                client: s.client.clone(),
                created_ms: s.created_ms,
                age_s: now.saturating_sub(s.created_ms) / 1000,
                state: s.state.lock().unwrap().clone(),
            })
            .collect();
        v.sort_by_key(|s| s.id);
        v
    }

    /// Close one session (kick a viewer). Returns false if there is no such session.
    pub async fn close(&self, id: u64) -> bool {
        let s = self.peers.lock().unwrap().remove(&id);
        match s {
            Some(s) => {
                info!(session = id, cam = s.cam, client = %s.client_ip, "session closed by API");
                let _ = s.pc.close().await;
                true
            }
            None => false,
        }
    }

    fn pick_bind(&self) -> SocketAddr {
        let (lo, hi) = (self.cfg.udp_port_min, self.cfg.udp_port_max.max(self.cfg.udp_port_min));
        let span = (hi - lo) as u32 + 1;
        let n = self.next_port.fetch_add(1, Ordering::Relaxed) as u32;
        let port = lo as u32 + (n.wrapping_sub(lo as u32) % span);
        let ip: std::net::IpAddr = self.cfg.bind_ip.parse().unwrap_or([0, 0, 0, 0].into());
        SocketAddr::new(ip, port as u16)
    }

    /// SDP offer (from the browser) -> SDP answer. Non-trickle: answer carries all candidates.
    /// Returns the session id and the answer.
    pub async fn answer(self: &Arc<Self>, cam: Arc<Camera>, mut offer: RTCSessionDescription, client_ip: IpAddr, client: String) -> Result<(u64, RTCSessionDescription)> {
        offer.sdp = unmask_mdns(&offer.sdp, client_ip);
        let make_se = || {
            let mut se = SettingEngineBuilder::new()
                .with_ice_timeouts(
                    Some(Duration::from_millis(self.cfg.ice_disconnected_ms)),
                    Some(Duration::from_millis(self.cfg.ice_failed_ms)),
                    Some(Duration::from_millis(self.cfg.ice_keepalive_ms)),
                )
                .with_include_loopback_candidate(self.cfg.allow_loopback)
                // We rewrite the browser's mDNS names to real IPs ourselves (see `unmask_mdns`).
                .with_multicast_dns_mode(rtc::ice::mdns::MulticastDnsMode::Disabled);
            if let Some(ip) = &self.cfg.advertise_ip {
                se = se.with_nat_1to1_ips(vec![ip.clone()], RTCIceCandidateType::Host);
            }
            se.build()
        };

        // No STUN/TURN on purpose: host candidates only (isolated radio network).
        let config = RTCConfigurationBuilder::new().build();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let ssrc: u32 = rand::random();

        let codec = RTCRtpCodec {
            mime_type: MIME_TYPE_H264.to_owned(),
            clock_rate: 90000,
            channels: 0,
            sdp_fmtp_line: H264_FMTP.to_owned(),
            rtcp_feedback: vec![],
        };
        let track = Arc::new(TrackLocalStaticRTP::new(MediaStreamTrack::new(
            format!("ugv-{}", cam.cfg.id),
            format!("cam-{}-{}", cam.cfg.id, id),
            format!("cam{}", cam.cfg.id),
            RtpCodecKind::Video,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters { ssrc: Some(ssrc), ..Default::default() },
                codec,
                ..Default::default()
            }],
        )));

        let pt = Arc::new(AtomicU8::new(102));
        let state = Arc::new(Mutex::new("new".to_string()));
        let (gather_tx, mut gather_rx) = channel::<()>(1);
        let handler = Arc::new(Viewer {
            id,
            cam: cam.clone(),
            track: track.clone(),
            ssrc,
            pt: pt.clone(),
            hub: self.clone(),
            gather_tx,
            fwd: Mutex::new(None),
            state: state.clone(),
        });
        let runtime = default_runtime().ok_or_else(|| anyhow!("no async runtime"))?;

        // Try a few ports from the configured window (another viewer may hold one).
        let mut built = None;
        for _ in 0..16 {
            let addr = self.pick_bind();
            // H.264 ONLY. (The default codec list puts VP8 first and the browser would negotiate it,
            // while we are feeding H.264 - packets arrive but nothing decodes.)
            let mut me = MediaEngine::default();
            me.register_codec(
                RTCRtpCodecParameters {
                    rtp_codec: RTCRtpCodec {
                        mime_type: MIME_TYPE_H264.to_owned(),
                        clock_rate: 90000,
                        channels: 0,
                        sdp_fmtp_line: H264_FMTP.to_owned(),
                        // NACK (retransmit lost packets) + PLI (keyframe request); no REMB/TWCC: fixed bitrate.
                        rtcp_feedback: vec![
                            RTCPFeedback { typ: "nack".into(), parameter: "".into() },
                            RTCPFeedback { typ: "nack".into(), parameter: "pli".into() },
                        ],
                    },
                    payload_type: 102,
                },
                RtpCodecKind::Video,
            )?;
            let registry = register_default_interceptors(Registry::new(), &mut me)?;
            let r = PeerConnectionBuilder::new()
                .with_configuration(config.clone())
                .with_media_engine(me)
                .with_setting_engine(make_se())
                .with_interceptor_registry(registry)
                .with_handler(handler.clone() as Arc<dyn PeerConnectionEventHandler>)
                .with_runtime(runtime.clone())
                .with_udp_addrs(vec![addr])
                .build()
                .await;
            match r {
                Ok(pc) => {
                    built = Some(Arc::new(pc) as Arc<dyn PeerConnection>);
                    break;
                }
                Err(e) => debug!("bind {addr} failed: {e}"),
            }
        }
        let pc = built.context("no free UDP port in webrtc window")?;

        pc.add_track(track as Arc<dyn TrackLocal>).await?;
        pc.set_remote_description(offer).await?;
        let answer = pc.create_answer(None).await?;
        pc.set_local_description(answer).await?;
        let _ = tokio::time::timeout(Duration::from_secs(2), gather_rx.recv()).await;
        let local = pc.local_description().await.context("no local description")?;
        if let Some(n) = h264_payload_type(&local.sdp) {
            pt.store(n, Ordering::Relaxed);
        } else {
            warn!("answer SDP has no H264 rtpmap - browser did not accept H.264");
        }

        info!(session = id, cam = cam.cfg.id, client = %client_ip, name = %client, "viewer session opened");
        self.peers.lock().unwrap().insert(
            id,
            Session { pc, cam: cam.cfg.id, cam_name: cam.cfg.name.clone(), client_ip, client, created_ms: crate::video::now_ms(), state },
        );
        Ok((id, local))
    }
}

/// Browsers hide their LAN IP behind a random `<uuid>.local` mDNS name unless camera/mic permission
/// was granted - and mDNS rarely works across a radio link. We already know the browser's real
/// address: it is the source of the HTTP request that carried this offer. Substitute it so the
/// media path can be set up with plain IPs. (IPv6 clients are left untouched.)
pub fn unmask_mdns(sdp: &str, client_ip: IpAddr) -> String {
    let ip = match client_ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => return sdp.to_string(),
        },
    };
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.split_inclusive('\n') {
        if line.starts_with("a=candidate:") {
            let mut parts: Vec<&str> = line.trim_end().split(' ').collect();
            if parts.len() > 5 && parts[4].ends_with(".local") {
                let ip_s = ip.to_string();
                parts[4] = &ip_s;
                out.push_str(&parts.join(" "));
                out.push_str(if line.ends_with("\r\n") { "\r\n" } else { "\n" });
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// `a=rtpmap:109 H264/90000`  ->  109
pub fn h264_payload_type(sdp: &str) -> Option<u8> {
    sdp.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("a=rtpmap:")?;
        let (pt, codec) = rest.split_once(' ')?;
        codec.to_ascii_uppercase().starts_with("H264/").then(|| pt.parse().ok()).flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmasks_only_mdns_candidates() {
        let sdp = "a=candidate:1 1 udp 2113937151 1f2e3d4c-aaaa-bbbb-cccc-0123456789ab.local 54321 typ host generation 0\r\na=candidate:2 1 udp 1 10.0.0.9 5000 typ host\r\nm=video 9 UDP/TLS/RTP/SAVPF 102\r\n";
        let out = unmask_mdns(sdp, "192.168.1.50".parse().unwrap());
        assert!(out.contains("192.168.1.50 54321 typ host"));
        assert!(!out.contains(".local"));
        assert!(out.contains("10.0.0.9 5000"));
        assert!(out.contains("\r\nm=video"));
    }

    #[test]
    fn finds_h264_payload_type() {
        let sdp = "m=video 9 UDP/TLS/RTP/SAVPF 109\r\na=rtpmap:109 H264/90000\r\na=fmtp:109 packetization-mode=1\r\n";
        assert_eq!(h264_payload_type(sdp), Some(109));
        assert_eq!(h264_payload_type("a=rtpmap:96 VP8/90000"), None);
    }
}
