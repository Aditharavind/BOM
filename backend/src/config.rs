//! `config.toml` model. Everything has a sane default so a minimal file works.

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub server: ServerCfg,
    pub webrtc: WebrtcCfg,
    pub telemetry: TelemetryCfg,
    pub portal: PortalCfg,
    pub logs: LogsCfg,
    #[serde(rename = "camera")]
    pub cameras: Vec<CameraCfg>,
}

impl Config {
    pub fn load(path: &str) -> Result<Self> {
        let txt = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
        toml::from_str(&txt).with_context(|| format!("parsing {path}"))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ServerCfg {
    /// HTTP signalling + WebSocket + (optional) static UI.
    pub http_bind: String,
    /// Directory of the built web UI to serve (e.g. dx release output).
    pub static_dir: Option<String>,
}
impl Default for ServerCfg {
    fn default() -> Self {
        Self { http_bind: "0.0.0.0:8088".into(), static_dir: None }
    }
}

/// APK download page for phones/tablets on the same network.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PortalCfg {
    pub enabled: bool,
    pub bind: String,
    /// The APK to hand out (copied there by android/build_apk.sh).
    pub apk: String,
}
impl Default for PortalCfg {
    fn default() -> Self {
        Self { enabled: true, bind: "0.0.0.0:7600".into(), apk: "../dist/kavach-c2.apk".into() }
    }
}

/// Backend log files (`GET /api/logs`, console LOGS view).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct LogsCfg {
    /// Directory for the daily log files (relative to the working directory).
    pub dir: String,
    /// Lines kept in memory for the API / console.
    pub ring: usize,
    /// Daily log files are kept this many days, then deleted (by the backend at rotation; the
    /// UGV also has a nightly cron job as a backstop).
    pub keep_days: usize,
}
impl Default for LogsCfg {
    fn default() -> Self {
        Self { dir: "logs".into(), ring: 5000, keep_days: 7 }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WebrtcCfg {
    /// Local interface to bind media sockets on. `0.0.0.0` = every non-loopback interface.
    pub bind_ip: String,
    /// Fixed UDP port window for media (open this range on the radio/firewall).
    pub udp_port_min: u16,
    pub udp_port_max: u16,
    /// If set, advertise this IP instead of the interface IP (NAT / VPN / radio gateway).
    pub advertise_ip: Option<String>,
    /// Allow 127.0.0.1 candidates (same-machine testing).
    pub allow_loopback: bool,
    /// ICE liveness: media path considered *disconnected* / *failed* after this long without traffic.
    pub ice_disconnected_ms: u64,
    pub ice_failed_ms: u64,
    pub ice_keepalive_ms: u64,
}
impl Default for WebrtcCfg {
    fn default() -> Self {
        Self {
            bind_ip: "0.0.0.0".into(),
            udp_port_min: 50000,
            udp_port_max: 50200,
            advertise_ip: None,
            allow_loopback: true,
            ice_disconnected_ms: 2000,
            ice_failed_ms: 6000,
            ice_keepalive_ms: 400,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TelemetryCfg {
    /// Vehicle -> backend: JSON datagrams (full or partial state) arrive here.
    pub udp_bind: String,
    /// Backend -> vehicle: commands + heartbeat are sent here (omit to disable).
    pub vehicle_cmd_addr: Option<String>,
    /// UI push rate.
    pub hz: u32,
    /// Heartbeat rate towards the vehicle while >=1 operator is connected.
    pub heartbeat_hz: u32,
    /// Vehicle considered silent after this long (its data is then shown frozen, never simulated).
    pub stale_ms: u64,
    /// Speed limit at backend start, % (10-100).
    pub default_speed_limit: i32,
}
impl Default for TelemetryCfg {
    fn default() -> Self {
        Self {
            udp_bind: "0.0.0.0:14560".into(),
            vehicle_cmd_addr: None,
            hz: 10,
            heartbeat_hz: 5,
            stale_ms: 2000,
            default_speed_limit: 50,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CameraCfg {
    pub id: usize,
    pub name: String,
    pub role: String,
    pub enabled: bool,

    /// Select the camera by USB serial number - the robust way: survives re-plugging, USB port
    /// changes and /dev/videoN renumbering. (`v4l2-ctl --list-devices` + sysfs show serials.)
    pub usb_serial: Option<String>,
    /// USB vendor:product id (`lsusb`), e.g. `8086:0b5c` = RealSense D455. Alone it selects the
    /// first camera of that model; with `usb_serial` it is the fallback for a camera that hides its
    /// serial (Intel RealSense on a USB 2.0 link reports none).
    pub usb_id: Option<String>,
    /// USB interface of the wanted sensor on that device (Orbbec Femto Bolt: 0 = colour, 2 = depth).
    pub usb_interface: u8,
    /// Which V4L2 node of that interface (sysfs `index`): 0 for most cameras; Intel RealSense
    /// D4xx put several sensors on one interface (D405: 0 = depth, 2 = IR, 4 = colour).
    pub v4l_index: u8,
    /// Alternative: explicit V4L2 device path (e.g. `/dev/video8`).
    /// NB: /dev/v4l/by-id links are NOT reliable for multi-sensor cameras - several interfaces
    /// share one serial and the link can end up on the depth sensor after a re-plug.
    pub device: Option<String>,
    /// Camera pixel format: `mjpeg`, `yuyv422`, `uyvy422`, `h264` (camera-side encode, passthrough).
    pub input_format: String,
    pub size: String,
    pub fps: u32,
    /// Use ffmpeg `testsrc2` instead of a device (no camera needed).
    pub test_pattern: bool,

    /// Encoder: `x264` (CPU), `nvenc`, `vaapi`, `qsv`.
    pub encoder: String,
    pub bitrate_kbps: u32,
    /// x264 preset (ultrafast..medium). Faster = lower latency/CPU, lower quality per bit.
    pub preset: String,
    /// Keyframe interval in frames (1 s at 30 fps). Smaller = faster recovery after loss.
    pub gop: u32,
    /// VBV buffer in ms of video (smaller = smoother on a radio link, less quality on scene cuts).
    pub vbv_ms: u32,

    /// Loopback RTP port the encoder sends to (the backend listens here).
    pub rtp_port: u16,
    /// Launch + supervise the encoder from the backend. Set false to run your own pipeline.
    pub spawn: bool,
    /// Fully custom shell command instead of the built-in ffmpeg one.
    /// Must emit H.264 RTP (PT 96) to 127.0.0.1:{rtp_port}.
    pub cmd: Option<String>,
    /// Extra ffmpeg video filter applied before encoding, e.g. `crop=iw/2:ih:0:0` to keep the
    /// left eye of a side-by-side stereo camera (ZED).
    pub filter: Option<String>,
}
impl Default for CameraCfg {
    fn default() -> Self {
        Self {
            id: 0,
            name: "CAM".into(),
            role: "".into(),
            enabled: true,
            usb_serial: None,
            usb_id: None,
            usb_interface: 0,
            v4l_index: 0,
            device: None,
            input_format: "mjpeg".into(),
            size: "1920x1080".into(),
            fps: 30,
            test_pattern: false,
            encoder: "x264".into(),
            bitrate_kbps: 4000,
            preset: "veryfast".into(),
            gop: 30,
            vbv_ms: 130,
            rtp_port: 0,
            spawn: true,
            cmd: None,
            filter: None,
        }
    }
}

impl CameraCfg {
    pub fn rtp_port(&self) -> u16 {
        if self.rtp_port != 0 { self.rtp_port } else { 5004 + 2 * self.id as u16 }
    }

    /// Is any video source assigned to this channel?
    pub fn has_source(&self) -> bool {
        self.test_pattern || self.usb_serial.is_some() || self.usb_id.is_some() || self.device.is_some()
    }

    /// Current V4L2 node of this camera, or None if it is not plugged in (re-evaluated every start).
    pub fn resolve_device(&self) -> Option<String> {
        if self.usb_serial.is_some() || self.usb_id.is_some() {
            return find_v4l_usb(self.usb_serial.as_deref(), self.usb_id.as_deref(), self.usb_interface, self.v4l_index);
        }
        let dev = self.device.as_ref()?;
        std::path::Path::new(dev).exists().then(|| dev.clone())
    }

    /// What is plugged in where, for messages: "Orbbec CL8F25300W8 (USB if 0)" / "/dev/video8".
    pub fn source_label(&self) -> String {
        let usb = |what: String| format!("{what}, interface {}, node {}", self.usb_interface, self.v4l_index);
        match (&self.usb_serial, &self.usb_id, &self.device) {
            (Some(s), Some(i), _) => usb(format!("USB serial {s} or id {i}")),
            (Some(s), None, _) => usb(format!("USB serial {s}")),
            (None, Some(i), _) => usb(format!("USB id {i}")),
            (None, None, Some(d)) => d.clone(),
            _ if self.test_pattern => "test pattern".into(),
            _ => "no camera assigned".into(),
        }
    }
}

fn read_trim(p: std::path::PathBuf) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// sysfs walk: /sys/class/video4linux/videoN -> capture node (sysfs `index` == `index`) on USB
/// interface `iface` of the wanted device. A device matches by `serial`; or, when it reports no
/// serial at all, by `usb_id` (vendor:product); or by `usb_id` alone when no serial is configured.
/// Serial matches win over id matches, then the lowest videoN.
pub fn find_v4l_usb(serial: Option<&str>, usb_id: Option<&str>, iface: u8, index: u8) -> Option<String> {
    let want_id = usb_id.map(|i| i.trim().to_ascii_lowercase());
    let mut hits: Vec<(u8, u32, String)> = Vec::new();
    for e in std::fs::read_dir("/sys/class/video4linux").ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(num) = name.strip_prefix("video").and_then(|n| n.parse::<u32>().ok()) else { continue };
        let base = e.path();
        if read_trim(base.join("index")).and_then(|s| s.parse::<u8>().ok()) != Some(index) {
            continue; // other sensor / metadata node of the same interface
        }
        let Ok(intf) = std::fs::canonicalize(base.join("device")) else { continue };
        let ifnum = read_trim(intf.join("bInterfaceNumber")).and_then(|s| u8::from_str_radix(&s, 16).ok());
        if ifnum != Some(iface) {
            continue;
        }
        let Some(usb) = intf.parent() else { continue };
        let dev_serial = read_trim(usb.join("serial")).unwrap_or_default();
        let dev_id = format!(
            "{}:{}",
            read_trim(usb.join("idVendor")).unwrap_or_default(),
            read_trim(usb.join("idProduct")).unwrap_or_default()
        )
        .to_ascii_lowercase();
        let id_ok = want_id.as_deref() == Some(dev_id.as_str());
        let rank = match serial {
            Some(s) if dev_serial == s => 0,
            Some(_) if id_ok && dev_serial.is_empty() => 1,
            None if id_ok => 1,
            _ => continue,
        };
        hits.push((rank, num, format!("/dev/{name}")));
    }
    hits.sort();
    hits.into_iter().next().map(|h| h.2)
}

/// USB link speed in Mbit/s (480 = USB 2.0, 5000+ = USB 3) of the device behind a /dev/videoN node.
pub fn usb_speed(dev: &str) -> Option<u32> {
    let name = std::path::Path::new(dev).file_name()?.to_string_lossy().to_string();
    let intf = std::fs::canonicalize(format!("/sys/class/video4linux/{name}/device")).ok()?;
    read_trim(intf.parent()?.join("speed"))?.parse::<f32>().ok().map(|s| s as u32)
}
