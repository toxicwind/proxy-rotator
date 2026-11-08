//! crawlex adapter — file/stream-driven proxy list consumer (crawlex bundles no
//! remote list fetch; its lane is stealth crawling THROUGH proxies, so this
//! adapter surfaces the configured list as the pool source).

use crate::Proxy;
use std::path::Path;

pub struct CrawlexProvider {
    /// Path to a proxy list file (one URL per line). `None` = read stdin-derived
    /// config or return an empty list (valid module-state, shown in compare).
    pub path: Option<String>,
}

impl Default for CrawlexProvider {
    fn default() -> Self {
        Self { path: None }
    }
}

#[async_trait::async_trait]
impl crate::Provider for CrawlexProvider {
    fn name(&self) -> &'static str {
        "crawlex"
    }

    async fn fetch(&self) -> Vec<Proxy> {
        let Some(path) = &self.path else {
            tracing::info!(provider = "crawlex", "no list file configured — empty pool");
            return Vec::new();
        };
        match crawlex::proxy::list::load_from_file(Path::new(path)) {
            Ok(urls) => urls
                .into_iter()
                .filter_map(|u| {
                    let scheme = u.scheme();
                    let host = u.host_str()?.to_string();
                    let port = u.port().unwrap_or(match scheme {
                        "http" | "https" => 80,
                        "socks4" | "socks5" => 1080,
                        _ => 8080,
                    });
                    Some(Proxy::new(scheme, &host, port))
                })
                .collect(),
            Err(e) => {
                tracing::warn!(error = %e, provider = "crawlex", "list load failed");
                Vec::new()
            }
        }
    }
}