//! Camera capture + H.264 encode, supervised by the backend.
//!
//! Built-in pipeline = `ffmpeg` (V4L2 -> libx264 / NVENC / VAAPI / QSV -> RTP over loopback UDP).
//! The encoder is tuned for latency: no B-frames, no look-ahead, sliced threading, tiny VBV,
//! SPS/PPS repeated on every keyframe, 1200-byte RTP packets (safe for radio MTU).
//!
//! Supervision (one loop per camera):
//!   * the camera's V4L2 node is re-resolved before every start (USB serial -> /dev/videoN);
//!   * not plugged in  -> state DISCONNECTED, poll every second, start as soon as it appears;
//!   * unplugged while running -> encoder killed at once, DISCONNECTED;
//!   * encoder fails / stalls -> state ERROR with ffmpeg's own last message, restart after 2 s.

use crate::config::CameraCfg;
use crate::video::{Camera, HwState};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tracing::{info, warn};

pub fn ffmpeg_args(c: &CameraCfg, device: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-hide_banner".into(), "-loglevel".into(), "error".into(), "-nostats".into(),
        "-fflags".into(), "nobuffer".into(),
        "-flags".into(), "low_delay".into(),
    ];
    let br = c.bitrate_kbps;
    let vbv = (br as u64 * c.vbv_ms as u64 / 1000).max(50);

    // ---- input ----
    match device {
        Some(dev) if !c.test_pattern => {
            a.extend(["-f", "v4l2", "-use_wallclock_as_timestamps", "1", "-thread_queue_size", "8"].map(String::from));
            a.extend(["-input_format".into(), c.input_format.clone()]);
            a.extend(["-video_size".into(), c.size.clone(), "-framerate".into(), c.fps.to_string()]);
            a.extend(["-i".into(), dev.to_string()]);
        }
        _ => {
            a.extend(["-re", "-f", "lavfi", "-i"].map(String::from));
            a.push(format!("testsrc2=size={}:rate={}", c.size, c.fps));
        }
    }

    let pre = c.filter.as_deref().map(|f| format!("{f},")).unwrap_or_default();
    a.push("-an".into());
    if c.encoder != "vaapi" {
        a.extend(["-vf".into(), format!("{pre}format=yuv420p")]);
    }

    // ---- encoder ----
    match c.encoder.as_str() {
        "nvenc" => a.extend(
            ["-c:v", "h264_nvenc", "-preset", "p1", "-tune", "ull", "-profile:v", "baseline",
             "-rc", "cbr", "-zerolatency", "1", "-bf", "0", "-forced-idr", "1"].map(String::from),
        ),
        "vaapi" => {
            a.extend(["-vaapi_device".into(), "/dev/dri/renderD128".into(), "-vf".into(), format!("{pre}format=nv12,hwupload")]);
            a.extend(["-c:v", "h264_vaapi", "-profile:v", "constrained_baseline", "-bf", "0"].map(String::from));
        }
        "qsv" => a.extend(
            ["-c:v", "h264_qsv", "-preset", "veryfast", "-profile:v", "baseline", "-bf", "0", "-look_ahead", "0"]
                .map(String::from),
        ),
        _ => {
            a.extend(["-c:v", "libx264", "-preset"].map(String::from));
            a.push(c.preset.clone());
            a.extend(["-tune", "zerolatency", "-profile:v", "baseline", "-level", "4.0", "-bf", "0", "-refs", "1",
                      "-sc_threshold", "0", "-x264-params"].map(String::from));
            a.push("repeat-headers=1:slice-max-size=1200:rc-lookahead=0:sync-lookahead=0:aud=0".into());
        }
    }
    a.extend([
        "-b:v".into(), format!("{br}k"),
        "-maxrate".into(), format!("{br}k"),
        "-bufsize".into(), format!("{vbv}k"),
        "-g".into(), c.gop.to_string(),
        "-keyint_min".into(), c.gop.to_string(),
    ]);

    // ---- output: RTP / UDP ----
    a.extend(["-f", "rtp", "-payload_type", "96"].map(String::from));
    a.push(format!("rtp://127.0.0.1:{}?pkt_size=1200", c.rtp_port()));
    a
}

/// "[video4linux2,v4l2 @ 0x55d…] Cannot open video device /dev/video8: Device or resource busy"
///   -> "Cannot open video device /dev/video8: Device or resource busy"
fn clean_ffmpeg_line(l: &str) -> String {
    let l = l.trim();
    let l = if l.starts_with('[') { l.split_once("] ").map(|x| x.1).unwrap_or(l) } else { l };
    l.chars().take(160).collect()
}

/// Run (and keep running) the encoder for one camera, keeping its health up to date.
pub async fn supervise(cam: Arc<Camera>) {
    let c = cam.cfg.clone();
    let port = c.rtp_port();

    if !c.has_source() && c.cmd.is_none() {
        cam.set_hw(HwState::Disconnected, "no camera assigned to this channel (config.toml)", "");
        info!(cam = c.id, "no camera assigned - channel shows DISCONNECTED");
        return;
    }

    let mut announced_missing = false;
    let mut usb2_stall = false; // last run produced no video because of a USB 2.0 link
    let mut last_warned_usb2: Option<String> = None;
    loop {
        // 1) is the camera plugged in?
        let device = if c.test_pattern { None } else { c.resolve_device() };
        if !c.test_pattern && c.cmd.is_none() && device.is_none() {
            cam.set_hw(HwState::Disconnected, format!("camera not detected ({})", c.source_label()), "");
            cam.clear_gop();
            if !announced_missing {
                warn!(cam = c.id, source = %c.source_label(), "camera not connected - waiting for it");
                announced_missing = true;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        announced_missing = false;
        let dev = device.clone().unwrap_or_default();
        // Intel RealSense (and other USB 3 cameras) enumerate on a USB 2.0 link but send no video.
        let slow_link = crate::config::usb_speed(&dev).filter(|&s| s < 5000);
        if slow_link.is_none() {
            usb2_stall = false;
        }
        if let (Some(s), false) = (slow_link, usb2_stall) {
            warn!(cam = c.id, device = %dev, "camera is on a USB 2.0 link ({s} Mbit/s) - USB 3 cameras need a USB 3 port and cable");
        }

        // 2) start the encoder
        let mut cmd = if let Some(custom) = &c.cmd {
            let line = custom
                .replace("{rtp_port}", &port.to_string())
                .replace("{id}", &c.id.to_string())
                .replace("{device}", &dev);
            let mut x = Command::new("sh");
            x.arg("-c").arg(line);
            x
        } else {
            let mut x = Command::new("ffmpeg");
            x.args(ffmpeg_args(&c, device.as_deref()));
            x
        };
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
        // Linux: if the backend dies for ANY reason (even SIGKILL), the kernel kills the encoder too,
        // so a crashed backend can never leave an orphan holding the camera.
        #[cfg(target_os = "linux")]
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        if !usb2_stall {
            // (after a USB 2.0 stall the error stays on screen while it retries)
            cam.set_hw(HwState::Starting, format!("starting encoder on {}", if dev.is_empty() { "test pattern" } else { &dev }), &dev);
            info!(cam = c.id, name = %c.name, device = %dev, port, "starting encoder");
        }

        let mut child = match cmd.spawn() {
            Ok(ch) => ch,
            Err(e) => {
                cam.set_hw(HwState::Error, format!("cannot start ffmpeg: {e}"), &dev);
                warn!(cam = c.id, "cannot start encoder ({e}) - is ffmpeg installed? retry in 2 s");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };

        // ffmpeg's own words are the best diagnosis - keep the last line.
        let last_err = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = child.stderr.take() {
            let last = last_err.clone();
            let id = c.id;
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                let mut last_log = Instant::now() - Duration::from_secs(10);
                while let Ok(Some(l)) = lines.next_line().await {
                    let l = clean_ffmpeg_line(&l);
                    if l.is_empty() {
                        continue;
                    }
                    if last_log.elapsed() > Duration::from_secs(5) {
                        warn!(cam = id, "ffmpeg: {l}");
                        last_log = Instant::now();
                    }
                    *last.lock().unwrap() = l;
                }
            });
        }

        // 3) watch it: exit, unplug, or stall
        let started = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut unplugged = false;
        let exit = loop {
            tokio::select! {
                st = child.wait() => break st.map(|s| s.to_string()).unwrap_or_else(|e| e.to_string()),
                _ = tick.tick() => {
                    if !c.test_pattern && c.cmd.is_none() && c.resolve_device().as_deref() != Some(dev.as_str()) {
                        unplugged = true;
                        let _ = child.start_kill();
                    } else if started.elapsed() > Duration::from_secs(8) && cam.ms_since_packet() > 5000 {
                        usb2_stall = slow_link.is_some();
                        *last_err.lock().unwrap() = match slow_link {
                            Some(_) => "no video: camera is on a USB 2.0 link - plug it into a USB 3 port (blue) with a USB 3 cable".into(),
                            None => "encoder running but no video for 5 s (camera stalled)".into(),
                        };
                        let _ = child.start_kill();
                    }
                }
            }
        };

        // 4) why did it stop?
        tokio::time::sleep(Duration::from_millis(200)).await; // let the stderr reader finish
        let still_there = c.test_pattern || c.cmd.is_some() || c.resolve_device().is_some();
        if unplugged || !still_there {
            cam.set_hw(HwState::Disconnected, format!("camera unplugged ({})", c.source_label()), "");
            cam.clear_gop();
            warn!(cam = c.id, "camera disconnected");
            continue; // back to waiting for it - no delay
        }
        let why = {
            let l = last_err.lock().unwrap().clone();
            if l.is_empty() { format!("encoder exited ({exit})") } else { l }
        };
        cam.set_hw(HwState::Error, why.clone(), &dev);
        if !usb2_stall || last_warned_usb2 != Some(dev.clone()) {
            warn!(cam = c.id, "encoder stopped: {why} - restarting in 2 s");
        }
        last_warned_usb2 = usb2_stall.then(|| dev.clone()); // say it once, not every retry
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
