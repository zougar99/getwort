//! Token bucket used for the global speed limit. `0` means unlimited.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Bucket {
    tokens: f64,
    last: Instant,
}

pub struct SpeedLimiter {
    rate: AtomicU64,
    bucket: Mutex<Bucket>,
}

fn capacity(rate: u64) -> f64 {
    if rate == 0 {
        0.0
    } else {
        (rate as f64 / 4.0).max(65_536.0)
    }
}

impl SpeedLimiter {
    pub fn new(rate: u64) -> Self {
        Self {
            rate: AtomicU64::new(rate),
            bucket: Mutex::new(Bucket {
                tokens: capacity(rate),
                last: Instant::now(),
            }),
        }
    }

    pub fn set_rate(&self, rate: u64) {
        self.rate.store(rate, Ordering::Relaxed);
        let mut bucket = self.bucket.lock().unwrap();
        bucket.tokens = capacity(rate);
        bucket.last = Instant::now();
    }

    /// Wait until `bytes` may be transferred.
    pub async fn consume(&self, bytes: u64) {
        let rate = self.rate.load(Ordering::Relaxed);
        if rate == 0 || bytes == 0 {
            return;
        }
        loop {
            let wait_ms = {
                let mut bucket = self.bucket.lock().unwrap();
                let now = Instant::now();
                let elapsed = now.duration_since(bucket.last).as_secs_f64();
                if elapsed > 0.0 {
                    bucket.tokens = (bucket.tokens + elapsed * rate as f64).min(capacity(rate));
                    bucket.last = now;
                }
                if bucket.tokens >= bytes as f64 {
                    bucket.tokens -= bytes as f64;
                    0u64
                } else {
                    let missing = bytes as f64 - bucket.tokens;
                    ((missing / rate as f64) * 1000.0) as u64
                }
            };
            if wait_ms == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(wait_ms.clamp(5, 1000))).await;
        }
    }
}
