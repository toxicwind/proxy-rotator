//! proxmint adapter — free proxy list API, already live-checked by the provider.

use crate::Proxy;

pub struct ProxmintProvider {
    pub limit: usize,
    pub protocol: Option<&'static str>,
    pub anonymity: Option<&'static str>,
}

impl Default for ProxmintProvider {
    fn default() -> Self {
        Self { limit: 100, protocol: None, anonymity: Some("elite") }
    }
}

#[async_trait::async_trait]
impl crate::Provider for ProxmintProvider {
    fn name(&self) -> &'static str {
        "proxmint"
    }

    async fn fetch(&self) -> Vec<Proxy> {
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
            Err(e) => {
                tracing::warn!(error = %e, provider = "proxmint", "fetch failed");
                Vec::new()
            }
        }
    }
}