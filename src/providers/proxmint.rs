//! proxmint adapter — free proxy list API, already live-checked by the provider.

use crate::Proxy;
use crate::rate_limiter::RateLimiter;
use std::sync::Mutex;
use std::time::Duration;

pub struct ProxmintProvider {
    pub limit: usize,
    pub protocol: Option<&'static str>,
    pub anonymity: Option<&'static str>,
    /// 60 req/min per IP — skip fetch while hot after a 429.
    rate_limiter: Mutex<RateLimiter>,
}

impl Default for ProxmintProvider {
    fn default() -> Self {
        Self {
            limit: 100,
            protocol: None,
            anonymity: Some("elite"),
            rate_limiter: Mutex::new(RateLimiter::new(Duration::from_secs(60))),
        }
    }
}

impl ProxmintProvider {
    pub fn new(limit: usize) -> Self {
        Self { limit, ..Default::default() }
    }
}

#[async_trait::async_trait]
impl crate::Provider for ProxmintProvider {
    fn name(&self) -> &'static str {
        "proxmint"
    }

    async fn fetch(&self) -> Vec<Proxy> {
        if self.rate_limiter.lock().unwrap().is_limited() {
            tracing::warn!(provider = "proxmint", "rate-limited; skipping fetch");
            return Vec::new();
        }
        let filters = proxmint::Filters {
            protocol: self.protocol,
            anonymity: self.anonymity,
            sort: Some("score"),
            limit: self.limit,
            ..Default::default()
        };
        match proxmint::free_proxies(&filters) {
            Ok(list) => list
                .into_iter()
                .map(|p| {
                    let mut proxy = Proxy::new(&p.protocol, &p.ip, p.port);
                    if let Some(cc) = &p.country_code {
                        proxy = proxy.with_country(cc);
                    }
                    proxy
                })
                .collect(),
            Err(proxmint::Error::RateLimited) => {
                tracing::warn!(provider = "proxmint", "429 rate-limited; cooling for 60s");
                self.rate_limiter.lock().unwrap().mark_limited();
                Vec::new()
            }
            Err(e) => {
                tracing::warn!(error = %e, provider = "proxmint", "fetch failed");
                Vec::new()
            }
        }
    }
}