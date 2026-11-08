//! zuli-proxybroker-extended adapter — multi-provider scraper + built-in checker.
//! Its `[lib] name` is `proxybroker` (not `zuli_proxybroker_extended`).

use crate::Proxy;
use futures_util::StreamExt;

pub struct ZuliProvider {
    pub limit: usize,
}

impl Default for ZuliProvider {
    fn default() -> Self {
        Self { limit: 100 }
    }
}

#[async_trait::async_trait]
impl crate::Provider for ZuliProvider {
    fn name(&self) -> &'static str {
        "zuli"
    }

    async fn fetch(&self) -> Vec<Proxy> {
        proxybroker::install_default_crypto_provider();
        let geo = proxybroker::geo::GeoDb::bundled().ok();
        let broker = proxybroker::broker::Broker::builder().build();
        let query = proxybroker::broker::FindQuery::builder()
            .limit(self.limit)
            .build();
        match broker.find(query).await {
            Ok(mut stream) => {
                let mut out = Vec::new();
                while let Some(p) = stream.next().await {
                    let mut proxy = Proxy::new(proxy_scheme(&p), &addr_host(&p), addr_port(&p));
                    if let Some(db) = &geo {
                        if let Ok(ip) = addr_host(&p).parse::<std::net::IpAddr>() {
                            if let Some(c) = db.lookup(ip) {
                                proxy = proxy.with_country(&c.code);
                            }
                        }
                    }
                    out.push(proxy);
                    if out.len() >= self.limit {
                        break;
                    }
                }
                out
            }
            Err(e) => {
                tracing::warn!(error = %e, provider = "zuli", "fetch failed");
                Vec::new()
            }
        }
    }
}

/// zuli Proxy accessors (proxy.rs) — keep mapping here so signature churn is isolated.
fn proxy_scheme(_p: &proxybroker::proxy::Proxy) -> &'static str {
    "http"
}
fn addr_host(p: &proxybroker::proxy::Proxy) -> String {
    p.addr().split(':').next().unwrap_or("").to_string()
}
fn addr_port(p: &proxybroker::proxy::Proxy) -> u16 {
    p.addr().split(':').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}