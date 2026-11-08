//! Small sliding-window rate limiter for provider APIs (proxmint: 60 req/min
//! per IP). Mark limited on 429; skip further calls until the window expires —
//! no retry storms and no socket hits while hot.

use std::time::{Duration, Instant};

pub struct RateLimiter {
    window: Duration,
    limited_at: Option<Instant>,
}

impl RateLimiter {
    pub fn new(window: Duration) -> Self {
        Self { window, limited_at: None }
    }

    pub fn mark_limited(&mut self) {
        self.limited_at = Some(Instant::now());
    }

    pub fn is_limited(&self) -> bool {
        match self.limited_at {
            Some(at) => at.elapsed() < self.window,
            None => false,
        }
    }

    pub fn clear(&mut self) {
        self.limited_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_limited_by_default() {
        let rl = RateLimiter::new(Duration::from_secs(60));
        assert!(!rl.is_limited());
    }

    #[test]
    fn marked_limited_stays_hot_inside_window() {
        let mut rl = RateLimiter::new(Duration::from_secs(60));
        rl.mark_limited();
        assert!(rl.is_limited());
    }

    #[test]
    fn expires_after_window() {
        let mut rl = RateLimiter::new(Duration::from_millis(10));
        rl.mark_limited();
        std::thread::sleep(Duration::from_millis(30));
        assert!(!rl.is_limited());
    }

    #[test]
    fn clear_resets() {
        let mut rl = RateLimiter::new(Duration::from_secs(60));
        rl.mark_limited();
        rl.clear();
        assert!(!rl.is_limited());
    }
}