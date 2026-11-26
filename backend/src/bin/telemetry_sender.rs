//! Example *vehicle-side* sender: pushes telemetry values to the backend over UDP.
//!
//!   cargo run --release --bin telemetry_sender                       # full demo profile @ 10 Hz
//!   cargo run --release --bin telemetry_sender -- --target 192.168.1.20:14560 --hz 20
//!   cargo run --release --bin telemetry_sender -- --set rf_dbm=-91 --set batt_main=18 --once
//!
//! Wire format = one UDP datagram holding one JSON object. Any subset of fields is fine; the
//! backend merges it into the current state. Fields: lat lon fix sats rf_dbm data_mbps pitch roll
//! yaw core_temp drive_temp uptime_s total_s batt_main batt_gcs speed_kmh mast_az mast_el zoom
//! lrf_m estop mode.
//!
//! Any language works - e.g. from a shell:
//!   echo '{"rf_dbm":-80,"lat":12.97}' | nc -u -w0 192.168.1.20 14560

use serde_json::{json, Map, Value};
use std::time::{Duration, Instant};

fn main() -> std::io::Result<()> {
    let mut target = "127.0.0.1:14560".to_string();
    let mut hz = 10.0f64;
    let mut once = false;
    let mut sets: Map<String, Value> = Map::new();

    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--target" => target = it.next().expect("--target ADDR:PORT"),
            "--hz" => hz = it.next().and_then(|v| v.parse().ok()).expect("--hz N"),
            "--once" => once = true,
            "--set" => {
                let kv = it.next().expect("--set key=value");
                let (k, v) = kv.split_once('=').expect("key=value");
                let val = serde_json::from_str(v).unwrap_or_else(|_| Value::String(v.to_string()));
                sets.insert(k.to_string(), val);
            }
            "-h" | "--help" => {
                println!("telemetry_sender [--target ADDR:PORT] [--hz N] [--set key=value]... [--once]");
                return Ok(());
            }
            other => eprintln!("ignoring unknown arg {other}"),
        }
    }

    let sock = std::net::UdpSocket::bind("0.0.0.0:0")?;
    let t0 = Instant::now();
    let mut n = 0u64;
    println!("sending to {target} @ {hz} Hz{}", if sets.is_empty() { " (demo profile)" } else { " (custom --set values)" });
    loop {
        let t = t0.elapsed().as_secs_f64();
        let msg: Value = if sets.is_empty() {
            json!({
                "lat": 12.9718 + 0.000_002 * t,
                "lon": 77.5947 + 0.000_003 * t,
                "fix": "NAVIC + RTK FIX",
                "sats": 14,
                "rf_dbm": -68.0 + 6.0 * (t / 15.0).sin(),
                "data_mbps": 8.0 + 1.5 * (t / 7.0).sin(),
                "pitch": 2.0 * (t / 3.0).sin(),
                "roll": 1.5 * (t / 4.0).cos(),
                "yaw": (50.0 + 10.0 * (t / 20.0).sin()).rem_euclid(360.0),
                "core_temp": 42.0 + 0.1 * t.min(60.0),
                "drive_temp": 40.0 + 0.2 * t.min(60.0),
                "speed_kmh": 5.0 + (t / 5.0).sin(),
                "batt_main": (87.0 - 0.01 * t).max(0.0),
            })
        } else {
            Value::Object(sets.clone())
        };
        sock.send_to(msg.to_string().as_bytes(), &target)?;
        n += 1;
        if once {
            println!("sent 1 datagram: {msg}");
            return Ok(());
        }
        if n % (hz as u64 * 5).max(1) == 0 {
            println!("{n} datagrams sent");
        }
        std::thread::sleep(Duration::from_secs_f64(1.0 / hz));
    }
}
