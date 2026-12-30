//! Speed limits: the global one shared by every connection of every download,
//! and under it one for a single download.
//!
//! A token bucket that may go into debt: a caller takes the bytes it just
//! received and sleeps off any deficit. That keeps the hot path to one short
//! mutex hold and works for any number of concurrent connections.

use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub struct SpeedLimiter {
    /// Bytes per second; 0 means unlimited.
    rate: AtomicU64,
    bucket: Mutex<(f64, Instant)>,
    /// A wider limit this one also counts against.
    parent: Option<Arc<SpeedLimiter>>,
}

impl SpeedLimiter {
    pub fn new(bytes_per_sec: u64) -> Self {
        Self { rate: AtomicU64::new(bytes_per_sec), bucket: Mutex::new((0.0, Instant::now())), parent: None }
    }

    /// A limit of its own that still keeps within `parent`.
    pub fn under(parent: Arc<SpeedLimiter>, bytes_per_sec: u64) -> Self {
        Self { parent: Some(parent), ..Self::new(bytes_per_sec) }
    }

    pub fn set_rate(&self, bytes_per_sec: u64) {
        self.rate.store(bytes_per_sec, Ordering::Relaxed);
    }

    /// Bytes per second this download is held to, by its own limit or a wider
    /// one, whichever is lower; 0 means unlimited.
    pub fn rate(&self) -> u64 {
        let own = self.rate.load(Ordering::Relaxed);
        match self.parent.as_ref().map_or(0, |p| p.rate()) {
            0 => own,
            wider if own == 0 => wider,
            wider => own.min(wider),
        }
    }

    pub fn is_limited(&self) -> bool {
        self.rate() != 0
    }

    pub async fn take(&self, bytes: usize) {
        let mut next = Some(self);
        while let Some(limiter) = next {
            limiter.take_own(bytes).await;
            next = limiter.parent.as_deref();
        }
    }

    async fn take_own(&self, bytes: usize) {
        let rate = self.rate.load(Ordering::Relaxed);
        if rate == 0 {
            return;
        }
        let wait = {
            let mut b = self.bucket.lock().unwrap();
            let now = Instant::now();
            let refill = now.duration_since(b.1).as_secs_f64() * rate as f64;
            // Allow at most one second of burst.
            b.0 = (b.0 + refill).min(rate as f64) - bytes as f64;
            b.1 = now;
            if b.0 < 0.0 { Duration::from_secs_f64(-b.0 / rate as f64) } else { Duration::ZERO }
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lower_limit_is_the_rate() {
        for (global, own, rate) in [(0, 0, 0), (0, 5, 5), (7, 0, 7), (7, 5, 5), (3, 5, 3)] {
            let limiter = SpeedLimiter::under(Arc::new(SpeedLimiter::new(global)), own);
            assert_eq!((limiter.rate(), limiter.is_limited()), (rate, rate != 0), "{global} {own}");
        }
    }

    #[tokio::test]
    async fn a_download_keeps_within_its_own_limit_and_the_global_one() {
        for (global, own) in [(0, 1000), (1000, 0), (1_000_000, 1000)] {
            let limiter = SpeedLimiter::under(Arc::new(SpeedLimiter::new(global)), own);
            let started = Instant::now();
            limiter.take(200).await;
            assert!(started.elapsed() >= Duration::from_millis(150), "{global} {own}");
        }
    }
}
