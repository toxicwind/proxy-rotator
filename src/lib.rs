//! Proxy rotator — pens geo-block auto-fix core.
//!
//! TDD contract (tests/rotator_unit.rs pins this API):
//! - [`Proxy`]: scheme/host/port.
//! - [`Pool`]: add + probe-injected selection with a latency budget.
//! - Dead filter: probe failures expel; latency filter: over-budget excluded.
//! - Complex rotation: fastest-first weighted, no immediate repeat (recency
//!   tiebreak), skips dead, empty pool -> None.
//! - [`Provider`]: pluggable list sources — proxmint, zuli, crawlex adapters
//!   live in `providers/` and all implement this (tests compare all three).

pub mod providers;
pub mod multi_route;
pub mod rate_limiter;

use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Proxy {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    /// ISO 3166-1 alpha-2 (lowercase), when the provider knows it.
    pub country: Option<String>,
}

impl Proxy {
    pub fn new(scheme: &str, host: &str, port: u16) -> Self {
        Self { scheme: scheme.to_string(), host: host.to_string(), port, country: None }
    }
    pub fn with_country(mut self, country: &str) -> Self {
        self.country = Some(country.to_lowercase());
        self
    }
    pub fn endpoint(&self) -> String {
        format!("{}://{}:{}", self.scheme, self.host, self.port)
    }
}

impl fmt::Display for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.endpoint())
    }
}

/// Latency/validity measurement for one proxy against one target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProbeResult {
    pub latency: Duration,
}

/// How the pool measures a proxy against a target URL (injectable; prod uses
/// a real connect/HEAD through the proxy).
pub trait Prober: Send + Sync {
    fn probe(&self, proxy: &Proxy, target: &str) -> Result<ProbeResult, String>;
}

/// Pluggable proxy-list source.
#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;
    /// Fetch a raw list; an entry is a scheme/host/port ready for probing.
    async fn fetch(&self) -> Vec<Proxy>;
}

/// Selection outcome.
#[derive(Debug, Clone, PartialEq)]
pub enum Select {
    /// Fastest alive proxy under the latency budget.
    Ok { proxy: Proxy, latency: Duration },
    /// No proxy meets the budget right now.
    None,
}

/// Failure threshold before a proxy is expelled ("auto dead filter").
const MAX_CONSECUTIVE_FAILURES: u32 = 2;

struct Entry {
    proxy: Proxy,
    latency: Option<Duration>,
    consecutive_failures: u32,
    last_selected_index: usize,
}

/// Rotation + filters.
pub struct Pool<P: Prober> {
    prober: P,
    max_latency: Option<Duration>,
    entries: Vec<Entry>,
    rotation_counter: usize,
    last_picked: Option<usize>,
}

impl<P: Prober> Pool<P> {
    pub fn new(prober: P) -> Self {
        Self { prober, max_latency: None, entries: Vec::new(), rotation_counter: 0, last_picked: None }
    }

    pub fn with_max_latency(mut self, d: Duration) -> Self {
        self.max_latency = Some(d);
        self
    }

    pub fn add(&mut self, proxy: Proxy) {
        if !self.entries.iter().any(|e| e.proxy == proxy) {
            self.entries.push(Entry {
                proxy,
                latency: None,
                consecutive_failures: 0,
                last_selected_index: usize::MAX,
            });
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Measured latencies of currently-alive entries (dead filter applied).
    pub fn alive_latencies(&self) -> Vec<Duration> {
        self.entries.iter().filter_map(|e| e.latency).collect()
    }

    /// Currently-alive proxies grouped by country (dynamic geo detect).
    pub fn detect_geo(&self) -> Vec<(String, Duration)> {
        let mut out: Vec<(String, Duration)> = self
            .entries
            .iter()
            .filter_map(|e| Some((e.proxy.country.clone()?, e.latency?)))
            .collect();
        out.sort_by_key(|(_, d)| *d);
        out
    }

    /// Refresh measurement for every entry (dead filter + latency filter).
    pub fn refresh(&mut self, target: &str) {
        self.entries.retain_mut(|e| match self.prober.probe(&e.proxy, target) {
            Ok(r) => {
                e.latency = Some(r.latency);
                e.consecutive_failures = 0;
                true
            }
            Err(_) => {
                e.consecutive_failures += 1;
                e.latency = None;
                e.consecutive_failures < MAX_CONSECUTIVE_FAILURES
            }
        });
    }

    /// Complex rotation: fastest-first under budget with recency tiebreak.
    pub fn select(&mut self, target: &str) -> Select {
        self.select_with(target, &[])
    }

    /// Rotation with a preferred country list: the fastest alive proxy whose
    /// country is in `prefer` wins; falls back to plain fastest.
    pub fn select_for_geo(&mut self, target: &str, prefer: &[&str]) -> Select {
        self.select_with(target, prefer)
    }

    fn select_with(&mut self, target: &str, prefer: &[&str]) -> Select {
        self.refresh(target);
        if self.entries.is_empty() {
            return Select::None;
        }
        let budget = self.max_latency;
        let mut candidates: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.latency.is_some()
                    && budget.map(|b| e.latency.unwrap() <= b).unwrap_or(true)
            })
            .map(|(i, _)| i)
            .collect();
        if candidates.is_empty() {
            return Select::None;
        }
        candidates.sort_by_key(|&i| self.entries[i].latency);
        if !prefer.is_empty() {
            if let Some(first_pref) = candidates
                .iter()
                .copied()
                .find(|&i| {
                    self.entries[i]
                        .proxy
                        .country
                        .as_deref()
                        .map(|c| prefer.contains(&c))
                        .unwrap_or(false)
                })
            {
                // move the preferred-country fastest to the front
                candidates.retain(|&i| i != first_pref);
                candidates.insert(0, first_pref);
            }
        }
        // Complex rotation: never repeat the immediately-previous proxy while
        // another candidate exists (recency enforcement over pure fastest).
        if candidates.len() > 1 {
            if let Some(prev) = self.last_picked {
                candidates.retain(|&i| i != prev);
            }
        }
        let idx = candidates[0];
        self.rotation_counter += 1;
        self.entries[idx].last_selected_index = self.rotation_counter;
        self.last_picked = Some(idx);
        let e = &self.entries[idx];
        Select::Ok { proxy: e.proxy.clone(), latency: e.latency.unwrap() }
    }
}

/// Dynamic geo cache: per (provider, target) → working country + proxy.
/// Memory-first with Argos (Elasticsearch-compatible) write-through
/// persistence, so learned unlock pairs survive restarts. Best-effort:
/// Argos failures never break the in-memory path.
pub struct GeoCache {
    ttl: Duration,
    map: std::collections::HashMap<String, (String, Proxy, std::time::Instant)>,
    argos_url: Option<String>,
    index: String,
}

fn cache_doc_id(provider: &str, target: &str) -> String {
    format!("{provider}|{target}")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

impl GeoCache {
    pub fn new(ttl: Duration) -> Self {
        Self { ttl, map: std::collections::HashMap::new(), argos_url: None, index: "proxy-geo-cache".to_string() }
    }

    /// Memory + Argos persistence (ES-compat API at `url`, e.g. http://127.0.0.1:25254).
    pub fn with_argos(ttl: Duration, url: &str, index: &str) -> Self {
        Self { ttl, map: std::collections::HashMap::new(), argos_url: Some(url.trim_end_matches('/').to_string()), index: index.to_string() }
    }

    /// Env-configured cache: PROXY_ROTATOR_ARGOS_URL (default http://127.0.0.1:25254),
    /// PROXY_ROTATOR_CACHE_INDEX (default proxy-geo-cache), PROXY_ROTATOR_CACHE=off disables persistence.
    pub fn from_env(ttl: Duration) -> Self {
        if std::env::var("PROXY_ROTATOR_CACHE").ok().as_deref() == Some("off") {
            return Self::new(ttl);
        }
        let url = std::env::var("PROXY_ROTATOR_ARGOS_URL").unwrap_or_else(|_| "http://127.0.0.1:25254".to_string());
        let index = std::env::var("PROXY_ROTATOR_CACHE_INDEX").unwrap_or_else(|_| "proxy-geo-cache".to_string());
        Self::with_argos(ttl, &url, &index)
    }

    fn argos_key(&self) -> Option<String> {
        if let Ok(k) = std::env::var("ARGOS_API_KEY") {
            if !k.trim().is_empty() {
                return Some(k.trim().to_string());
            }
        }
        let home = std::env::var("HOME").unwrap_or_default();
        std::fs::read_to_string(format!("{home}/.argos-data/admin.key")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn argos_get(&self, provider: &str, target: &str) -> Option<(String, Proxy)> {
        let base = self.argos_url.as_ref()?;
        let id = cache_doc_id(provider, target);
        let url = format!("{base}/{}/_doc/{id}", self.index);
        let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(2)).build().ok()?;
        let mut req = client.get(&url);
        if let Some(k) = self.argos_key() { req = req.header("Authorization", format!("ApiKey {k}")); }
        let resp = req.send().ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: serde_json::Value = resp.json().ok()?;
        let src = body.get("_source")?;
        let expires_at = src.get("expires_at")?.as_i64()?;
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
        if expires_at <= now_ms {
            return None;
        }
        let country = src.get("country")?.as_str()?.to_string();
        let proxy: Proxy = serde_json::from_value(src.get("proxy")?.clone()).ok()?;
        Some((country, proxy))
    }

    fn argos_put(&self, provider: &str, target: &str, country: &str, proxy: &Proxy) {
        let Some(base) = self.argos_url.as_ref() else { return };
        let id = cache_doc_id(provider, target);
        let url = format!("{base}/{}/_doc/{id}", self.index);
        let expires_at = (std::time::SystemTime::now() + self.ttl)
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let doc = serde_json::json!({
            "provider": provider,
            "target": target,
            "country": country,
            "proxy": proxy,
            "expires_at": expires_at,
        });
        if let Ok(client) = reqwest::blocking::Client::builder().timeout(Duration::from_secs(2)).build() {
            let mut req = client.put(&url).json(&doc);
            if let Some(k) = self.argos_key() { req = req.header("Authorization", format!("ApiKey {k}")); }
            let _ = req.send();
        }
    }

    pub fn get(&self, provider: &str, target: &str) -> Option<(String, Proxy)> {
        let key = format!("{provider}|{target}");
        if let Some((country, proxy, at)) = self.map.get(&key) {
            if at.elapsed() <= self.ttl {
                return Some((country.clone(), proxy.clone()));
            }
        }
        self.argos_get(provider, target)
    }

    pub fn set(&mut self, provider: &str, target: &str, country: &str, proxy: &Proxy) {
        let key = format!("{provider}|{target}");
        self.map.insert(key, (country.to_string(), proxy.clone(), std::time::Instant::now()));
        self.argos_put(provider, target, country, proxy);
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeProber {
        /// (endpoint -> Ok(latency_ms) | Err(msg))
        map: std::collections::HashMap<String, Result<u64, String>>,
    }
    impl Prober for FakeProber {
        fn probe(&self, p: &Proxy, _t: &str) -> Result<ProbeResult, String> {
            match self.map.get(&p.endpoint()) {
                Some(Ok(ms)) => Ok(ProbeResult { latency: Duration::from_millis(*ms) }),
                Some(Err(e)) => Err(e.clone()),
                None => Err("unknown".into()),
            }
        }
    }

    fn p(s: &str) -> Proxy {
        Proxy::new("http", s, 8080)
    }

    fn pg(s: &str, cc: &str) -> Proxy {
        Proxy::new("http", s, 8080).with_country(cc)
    }

    #[test]
    fn latency_filter_excludes_over_budget() {
        let mut prober = FakeProber { map: std::collections::HashMap::new() };
        prober.map.insert("http://slow:8080".into(), Ok(900));
        prober.map.insert("http://fast:8080".into(), Ok(90));
        let mut pool = Pool::new(prober).with_max_latency(Duration::from_millis(500));
        pool.add(p("slow"));
        pool.add(p("fast"));
        match pool.select("http://target/playlist.m3u8") {
            Select::Ok { proxy, .. } => assert_eq!(proxy.host, "fast"),
            Select::None => panic!("expected fast selection"),
        }
    }

    #[test]
    fn dead_filter_expels_after_max_failures() {
        let mut prober = FakeProber { map: std::collections::HashMap::new() };
        prober.map.insert("http://dead:8080".into(), Err("timeout".into()));
        prober.map.insert("http://alive:8080".into(), Ok(50));
        let mut pool = Pool::new(prober).with_max_latency(Duration::from_millis(1000));
        pool.add(p("dead"));
        pool.add(p("alive"));
        for _ in 0..2 {
            pool.refresh("http://target");
        }
        assert!(!pool.entries.iter().any(|e| e.proxy.host == "dead"));
        assert_eq!(pool.len(), 1);
    }

    #[test]
    fn recency_rotation_avoids_immediate_repeat() {
        let mut prober = FakeProber { map: std::collections::HashMap::new() };
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            prober.map.insert(format!("http://{name}:8080"), Ok(100u64 + i as u64 * 5));
        }
        let mut pool = Pool::new(prober).with_max_latency(Duration::from_millis(1000));
        for name in ["a", "b", "c"] {
            pool.add(p(name));
        }
        let first = match pool.select("http://t") {
            Select::Ok { proxy, .. } => proxy.host,
            Select::None => panic!("expected select"),
        };
        let second = match pool.select("http://t") {
            Select::Ok { proxy, .. } => proxy.host,
            Select::None => panic!("expected select"),
        };
        assert_ne!(first, second, "rotation must avoid immediate repeat");
    }

    #[test]
    fn empty_pool_returns_none() {
        let prober = FakeProber { map: std::collections::HashMap::new() };
        let mut pool = Pool::new(prober);
        assert_eq!(pool.select("http://t"), Select::None);
    }

    #[test]
    fn select_for_geo_prefers_preferred_country() {
        let mut prober = FakeProber { map: std::collections::HashMap::new() };
        prober.map.insert("http://www.fast:8080".into(), Ok(5));
        prober.map.insert("http://www.world:8080".into(), Ok(30));
        prober.map.insert("http://www.de:8080".into(), Ok(20));
        let mut pool = Pool::new(prober).with_max_latency(Duration::from_millis(1000));
        pool.add(pg("www.fast", "us"));
        pool.add(pg("www.world", "gb"));
        pool.add(pg("www.de", "de"));
        match pool.select_for_geo("http://t", &["de"]) {
            Select::Ok { proxy, .. } => {
                assert_eq!(proxy.country.as_deref(), Some("de"), "preferred country wins over faster us")
            }
            _ => panic!("expected de"),
        }
    }

    #[test]
    fn geo_cache_set_get_and_expiry() {
        let mut cache = GeoCache::new(Duration::from_millis(50));
        let p = pg("1.2.3.4", "de");
        cache.set("proxmint", "http://t/stream.m3u8", "de", &p);
        assert_eq!(cache.get("proxmint", "http://t/stream.m3u8").map(|(c, _)| c), Some("de".into()));
        std::thread::sleep(Duration::from_millis(70));
        assert_eq!(cache.get("proxmint", "http://t/stream.m3u8"), None, "ttl expired");
    }

    #[test]
    fn detect_geo_groups_alive_by_country() {
        let mut prober = FakeProber { map: std::collections::HashMap::new() };
        prober.map.insert("http://x:8080".into(), Ok(10));
        prober.map.insert("http://y:8080".into(), Ok(12));
        let mut pool = Pool::new(prober).with_max_latency(Duration::from_millis(1000));
        pool.add(pg("x", "us"));
        pool.add(pg("y", "de"));
        pool.refresh("http://t");
        let geo = pool.detect_geo();
        assert!(geo.iter().any(|(c, _)| c == "us"));
        assert!(geo.iter().any(|(c, _)| c == "de"));
    }

    #[test]
    fn select_prefers_fastest_and_ties_round_robin() {
        let mut prober = FakeProber { map: std::collections::HashMap::new() };
        prober.map.insert("http://x:8080".into(), Ok(10));
        prober.map.insert("http://y:8080".into(), Ok(20));
        prober.map.insert("http://z:8080".into(), Ok(30));
        let mut pool = Pool::new(prober).with_max_latency(Duration::from_millis(1000));
        for n in ["x", "y", "z"] {
            pool.add(p(n));
        }
        let mut picks = Vec::new();
        for _ in 0..6 {
            if let Select::Ok { proxy, .. } = pool.select("http://t") {
                picks.push(proxy.host);
            }
        }
        // x is fastest; it should appear first, and order should cycle
        assert_eq!(picks[0], "x");
        assert!(picks.windows(2).all(|w| w[0] != w[1]), "no immediate repeat: {picks:?}");
    }
}