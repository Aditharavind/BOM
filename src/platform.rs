//! Thin platform shims so the same code runs in the browser (WASM),
//! on desktop and on Android/iOS.

use chrono::{DateTime, FixedOffset, Utc};

/// Async sleep that works on both WASM and native targets.
pub async fn sleep_ms(ms: u32) {
    #[cfg(target_arch = "wasm32")]
    gloo_timers::future::TimeoutFuture::new(ms).await;

    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(std::time::Duration::from_millis(ms as u64)).await;
}

/// Current time in Indian Standard Time (UTC+05:30).
pub fn ist_now() -> DateTime<FixedOffset> {
    let ist = FixedOffset::east_opt(5 * 3600 + 30 * 60).expect("valid offset");
    Utc::now().with_timezone(&ist)
}

pub fn utc_now() -> DateTime<Utc> {
    Utc::now()
}
