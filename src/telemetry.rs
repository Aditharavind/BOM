//! Telemetry model (wire format shared with `backend/src/telemetry.rs`).
//! Every field is optional: `None` = the vehicle has never reported it -> shown as "—".
//! Nothing here is ever simulated.

use serde::Deserialize;

#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Telemetry {
    // satellite / navigation
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub alt_m: Option<f64>,
    pub fix: Option<String>,
    pub sats: Option<u32>,
    pub hdop: Option<f64>,
    pub speed_kmh: Option<f64>,
    pub yaw: Option<f64>,
    pub pitch: Option<f64>,
    pub roll: Option<f64>,
    // signal
    pub rf_dbm: Option<f64>,
    pub snr_db: Option<f64>,
    pub link_quality: Option<f64>,
    pub data_mbps: Option<f64>,
    pub latency_ms: Option<f64>,
    pub packet_loss_pct: Option<f64>,
    // power
    pub batt_main: Option<f64>,
    pub batt_v: Option<f64>,
    pub batt_a: Option<f64>,
    pub power_w: Option<f64>,
    pub runtime_min: Option<f64>,
    pub batt_gcs: Option<f64>,
    // thermal
    pub core_temp: Option<f64>,
    pub drive_temp: Option<f64>,
    pub motor_l_temp: Option<f64>,
    pub motor_r_temp: Option<f64>,
    pub batt_temp: Option<f64>,
    pub ambient_temp: Option<f64>,
    // mast / payload
    pub mast_az: Option<f64>,
    pub mast_el: Option<f64>,
    pub zoom: Option<f64>,
    pub lrf_m: Option<f64>,
    // status
    pub uptime_s: Option<u64>,
    pub total_s: Option<u64>,
    pub estop: Option<bool>,
    pub mode: Option<String>,
}

impl Telemetry {
    pub fn rf_bars(&self) -> u8 {
        match self.rf_dbm {
            None => 0,
            Some(d) if d > -55.0 => 5,
            Some(d) if d > -75.0 => 4,
            Some(d) if d > -85.0 => 3,
            Some(d) if d > -95.0 => 2,
            Some(d) if d > -105.0 => 1,
            _ => 0,
        }
    }
}

pub const DASH: &str = "\u{2014}";

/// Format an optional value, "—" when unknown.
pub fn opt<T>(v: Option<T>, f: impl FnOnce(T) -> String) -> String {
    v.map(f).unwrap_or_else(|| DASH.to_string())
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

pub fn fmt_pos(t: &Telemetry) -> String {
    match (t.lat, t.lon) {
        (Some(a), Some(b)) => fmt_latlon(a, b),
        _ => DASH.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exact shape the backend sends in `data` (nulls for fields never reported).
    #[test]
    fn parses_backend_wire_format() {
        let j = r#"{"lat":12.9718,"lon":77.5947,"alt_m":null,"fix":"RTK FLOAT","sats":14,"hdop":null,"speed_kmh":4.46,
            "yaw":48.1,"pitch":2.36,"roll":-0.37,"rf_dbm":-68.19,"snr_db":null,"link_quality":null,"data_mbps":8.3,
            "latency_ms":null,"packet_loss_pct":null,"batt_main":17.98,"batt_v":null,"batt_a":null,"power_w":null,
            "runtime_min":null,"batt_gcs":92.0,"core_temp":42.3,"drive_temp":45.2,"motor_l_temp":null,"motor_r_temp":null,
            "batt_temp":null,"ambient_temp":null,"mast_az":14.0,"mast_el":-6.0,"zoom":4.0,"lrf_m":143.0,
            "uptime_s":8200,"total_s":62827,"estop":false,"mode":"recon"}"#;
        let t: Telemetry = serde_json::from_str(j).expect("backend payload must deserialize");
        assert_eq!(t.fix.as_deref(), Some("RTK FLOAT"));
        assert_eq!(t.uptime_s, Some(8200));
        assert_eq!(t.alt_m, None);
        assert!((t.rf_dbm.unwrap() + 68.19).abs() < 1e-9);
    }

    #[test]
    fn missing_fields_are_unknown_not_invented() {
        let t: Telemetry = serde_json::from_str(r#"{"rf_dbm":-91}"#).unwrap();
        assert_eq!(t.rf_dbm, Some(-91.0));
        assert_eq!(t.sats, None);
        assert_eq!(opt(t.sats, |s| format!("{s} SV")), DASH);
    }
}
