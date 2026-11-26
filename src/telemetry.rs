//! Telemetry model (wire format shared with `backend/src/telemetry.rs`).
//!
//! `Telemetry::step()` currently *simulates* the vehicle. To go live, replace
//! the body of the ticker in `main.rs` with a WebSocket / MAVLink / ROS-bridge
//! reader that fills the same struct - the UI only reads from `Telemetry`.

use serde::Deserialize;

#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(default)]
pub struct Telemetry {
    /// Local UI tick counter (not on the wire).
    #[serde(skip)]
    pub tick: u64,

    // Navigation
    pub lat: f64,
    pub lon: f64,
    pub fix: String,
    pub sats: u8,

    // Link
    pub rf_dbm: f64,
    pub data_mbps: f64,

    // Attitude (deg)
    pub pitch: f64,
    pub roll: f64,
    pub yaw: f64,

    // Thermal
    pub core_temp: f64,
    pub drive_temp: f64,

    // Time counters (seconds)
    pub uptime_s: u64,
    pub total_s: u64,

    // Power (%)
    pub batt_main: f64,
    pub batt_gcs: f64,

    // Motion
    pub speed_kmh: f64,

    // Mast / optics (operator controlled)
    pub mast_az: f64,
    pub mast_el: f64,
    pub zoom: f64,
    pub lrf_m: f64,

    // Vehicle-side flags
    pub estop: bool,
    pub mode: String,
}

impl Default for Telemetry {
    fn default() -> Self {
        Self {
            tick: 0,
            lat: 12.9718,
            lon: 77.5947,
            fix: "NAVIC + RTK FIX".to_string(),
            sats: 14,
            rf_dbm: -72.0,
            data_mbps: 8.4,
            pitch: 2.3,
            roll: -0.9,
            yaw: 50.0,
            core_temp: 42.8,
            drive_temp: 46.1,
            uptime_s: 2 * 3600 + 15 * 60 + 41,
            total_s: 17 * 3600 + 26 * 60 + 8,
            batt_main: 87.0,
            batt_gcs: 92.0,
            speed_kmh: 4.2,
            mast_az: 14.0,
            mast_el: -6.0,
            zoom: 4.0,
            lrf_m: 142.0,
            estop: false,
            mode: "recon".to_string(),
        }
    }
}

/// Cheap deterministic noise in [-1, 1] (no `rand` dependency -> tiny WASM).
fn noise(seed: u64) -> f64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    ((x % 20001) as f64 / 10000.0) - 1.0
}

impl Telemetry {
    /// Advance the simulation by one 250 ms step.
    pub fn step(&mut self) {
        self.tick += 1;
        let t = self.tick as f64 * 0.25;
        let n = |k: u64| noise(self.tick.wrapping_mul(31).wrapping_add(k));

        if self.tick % 4 == 0 {
            self.uptime_s += 1;
            self.total_s += 1;
        }

        self.lat = 12.9718 + 0.000_002 * self.tick as f64 * 0.1 + 0.000_01 * n(1);
        self.lon = 77.5947 + 0.000_003 * self.tick as f64 * 0.1 + 0.000_01 * n(2);
        self.sats = (14.0 + 1.2 * (t / 11.0).sin()).round() as u8;

        self.rf_dbm = -72.0 + 4.0 * (t / 9.0).sin() + 1.5 * n(3);
        self.data_mbps = (8.4 + 1.1 * (t / 6.0).sin() + 0.3 * n(4)).max(0.1);

        self.pitch = 2.3 + 0.6 * (t / 3.0).sin() + 0.1 * n(5);
        self.roll = -0.9 + 0.5 * (t / 4.0).cos() + 0.1 * n(6);
        self.yaw = (50.0 + 2.0 * (t / 7.0).sin() + 0.2 * n(7)).rem_euclid(360.0);

        self.core_temp = 42.8 + 0.7 * (t / 20.0).sin() + 0.05 * n(8);
        self.drive_temp = 46.1 + 0.9 * (t / 17.0).sin() + 0.05 * n(9);

        self.batt_main = (self.batt_main - 0.0002).max(0.0);
        self.batt_gcs = (self.batt_gcs - 0.00008).max(0.0);

        self.speed_kmh = (4.2 + 0.5 * (t / 5.0).sin() + 0.1 * n(10)).max(0.0);
        self.lrf_m = (142.0 + 2.0 * (t / 5.0).sin()).round();
    }

    pub fn rf_bars(&self) -> u8 {
        match self.rf_dbm {
            d if d > -55.0 => 5,
            d if d > -75.0 => 4,
            d if d > -85.0 => 3,
            d if d > -95.0 => 2,
            d if d > -105.0 => 1,
            _ => 0,
        }
    }
}

// ---------- formatting helpers ----------

pub fn fmt_hms(total: u64) -> String {
    format!("{:02}:{:02}:{:02}", total / 3600, (total / 60) % 60, total % 60)
}

pub fn cardinal(deg: f64) -> &'static str {
    const P: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    P[(((deg.rem_euclid(360.0)) + 22.5) / 45.0) as usize % 8]
}

/// Tone class for a temperature reading.
pub fn temp_tone(c: f64) -> &'static str {
    if c >= 60.0 {
        "crit"
    } else if c >= 45.0 {
        "warn"
    } else {
        "ok"
    }
}

/// 12.9718, 77.5947  ->  "12°58′18″N  077°35′41″E"
pub fn fmt_latlon(lat: f64, lon: f64) -> String {
    fn dms(v: f64) -> (u32, u32, u32) {
        let a = v.abs();
        let d = a.floor();
        let m = ((a - d) * 60.0).floor();
        let s = (((a - d) * 60.0 - m) * 60.0).round();
        (d as u32, m as u32, s as u32)
    }
    let (la, lo) = (dms(lat), dms(lon));
    format!(
        "{:02}\u{00B0}{:02}\u{2032}{:02}\u{2033}{}  {:03}\u{00B0}{:02}\u{2032}{:02}\u{2033}{}",
        la.0, la.1, la.2, if lat >= 0.0 { 'N' } else { 'S' },
        lo.0, lo.1, lo.2, if lon >= 0.0 { 'E' } else { 'W' }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exact shape the backend sends in `data`.
    #[test]
    fn parses_backend_wire_format() {
        let j = r#"{"batt_gcs":92.0,"batt_main":17.98,"core_temp":42.3,"data_mbps":8.3,"drive_temp":45.2,"estop":false,
            "fix":"RTK FLOAT","lat":12.9718,"lon":77.5947,"lrf_m":143.0,"mast_az":14.0,"mast_el":-6.0,"mode":"recon",
            "pitch":2.36,"rf_dbm":-68.19,"roll":-0.37,"sats":14,"speed_kmh":4.46,"total_s":62827,"uptime_s":8200,"yaw":48.1,"zoom":4.0}"#;
        let t: Telemetry = serde_json::from_str(j).expect("backend payload must deserialize");
        assert_eq!(t.fix, "RTK FLOAT");
        assert_eq!(t.uptime_s, 8200);
        assert!((t.rf_dbm + 68.19).abs() < 1e-9);
    }

    #[test]
    fn partial_payload_keeps_defaults() {
        let t: Telemetry = serde_json::from_str(r#"{"rf_dbm":-91}"#).unwrap();
        assert_eq!(t.rf_dbm, -91.0);
        assert_eq!(t.sats, 14);
    }
}
