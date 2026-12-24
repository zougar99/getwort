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

    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }

    pub fn set_rate(&self, rate: u64) {
        self.rate.store(rate, Ordering::Relaxed);
        let mut bucket = self.bucket.lock().unwrap();
        bucket.tokens = capacity(rate);
        bucket.last = Instant::now();
    }

    /// Wait until `bytes` may be transferred.
    ///
    /// The bucket never holds more than `capacity(rate)`, so a single network
    /// chunk bigger than that (localhost servers, HTTP/2 bursts, small limits)
    /// would wait forever. Feed such chunks in bucket-sized pieces instead, and
    /// re-read the rate every round so `set_rate` can never deadlock a waiter.
    pub async fn consume(&self, bytes: u64) {
        let mut left = bytes;
        while left > 0 {
            let rate = self.rate.load(Ordering::Relaxed);
            if rate == 0 {
                return;
            }
            let piece = left.min(capacity(rate).max(1.0) as u64);

            let wait_ms = {
                let mut bucket = self.bucket.lock().unwrap();
                let now = Instant::now();
                let elapsed = now.duration_since(bucket.last).as_secs_f64();
                if elapsed > 0.0 {
                    bucket.tokens = (bucket.tokens + elapsed * rate as f64).min(capacity(rate));
                    bucket.last = now;
                }
                if bucket.tokens >= piece as f64 {
                    bucket.tokens -= piece as f64;
                    0u64
                } else {
                    let missing = piece as f64 - bucket.tokens;
                    ((missing / rate as f64) * 1000.0).ceil() as u64
                }
            };

            if wait_ms == 0 {
                left -= piece;
                continue;
            }
            tokio::time::sleep(Duration::from_millis(wait_ms.clamp(5, 1000))).await;
        }
    }
}
