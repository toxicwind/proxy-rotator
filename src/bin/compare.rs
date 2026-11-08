//! compare — VISIBLE three-provider comparison + geo-fix selection.
//!
//! `cargo run --release --bin compare -- --target <url> [--budget-ms 1500]`
//! prints a per-provider table (fetched / alive / median latency / selected)
//! and writes `fixtures/compare-<date>.json` (trio-style regenerable fixture).

use proxy_rotator::{Pool, Provider, Proxy, Select};
use std::time::{Duration, Instant};
use tokio::time::timeout;

async fn probe_through(proxy: &Proxy, target: &str) -> Result<Duration, String> {
    // reqwest 0.12 puts `proxy` on ClientBuilder only — build one per probe.
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://{}:{}", proxy.host, proxy.port)).map_err(|e| e.to_string())?)
        .build()
        .map_err(|e| e.to_string())?;
    let start = Instant::now();
    timeout(Duration::from_secs(8), client.get(target).send())
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|e| e.to_string())?;
    Ok(start.elapsed())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let target = args.iter().position(|a| a == "--target").and_then(|i| args.get(i + 1)).cloned();
    let budget_ms: u64 = args
        .iter()
        .position(|a| a == "--budget-ms")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);
    let limit: usize = args
        .iter()
        .position(|a| a == "--limit")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(40);

    let target = target.expect("usage: compare --target <url> [--budget-ms N]");
    let providers: Vec<Box<dyn Provider>> = vec![
        Box::new(proxy_rotator::providers::proxmint::ProxmintProvider { limit, ..Default::default() }),
        Box::new(proxy_rotator::providers::zuli::ZuliProvider { limit }),
        Box::new(proxy_rotator::providers::crawlex::CrawlexProvider { path: Some("fixtures/proxy-seed.list".into()) }),
    ];

    let client = reqwest::Client::builder().build().unwrap();
    let mut rows = Vec::new();
    println!("{:<10} {:>9} {:>7} {:>14} {:>12}", "provider", "fetched", "alive", "med_latency", "selected");
    for provider in &providers {
        let fetched = provider.fetch().await;
        if fetched.is_empty() {
            println!("{:<10} {:>9} {:>7} {:>14} {:>12}", provider.name(), 0, 0, "-", "NONE");
            rows.push(serde_json::json!({"provider": provider.name(), "fetched": 0, "alive": 0, "selected": null}));
            continue;
        }
        struct SimpleProber {
            client: reqwest::Client,
            target: String,
        }
        impl proxy_rotator::Prober for SimpleProber {
            fn probe(&self, p: &Proxy, _t: &str) -> Result<proxy_rotator::ProbeResult, String> {
                // sync shim: run a small block_on — acceptable for compare tooling
                let _client = self.client.clone();
                let proxy = p.clone();
                let target = self.target.clone();
                std::thread::scope(|s| {
                    let handle = s.spawn(move || {
                        let rt = tokio::runtime::Runtime::new().unwrap();
                        rt.block_on(probe_through(&proxy, &target))
                            .map(|d| proxy_rotator::ProbeResult { latency: d })
                    });
                    handle.join().unwrap()
                })
            }
        }
        let mut pool = Pool::new(SimpleProber { client: client.clone(), target: target.clone() })
            .with_max_latency(Duration::from_millis(budget_ms));
        for p in &fetched {
            pool.add(p.clone());
        }
        pool.refresh(&target);
        let alive = pool.len();
        let mut latencies: Vec<u64> = pool.alive_latencies().iter().map(|l| l.as_millis() as u64).collect();
        latencies.sort_unstable();
        let med = latencies.get(latencies.len() / 2).copied();
        let selected = match pool.select(&target) {
            Select::Ok { proxy, latency } => {
                println!("{:<10} {:>9} {:>7} {:>14} {:>12}", provider.name(), fetched.len(), alive, med.map(|m| format!("{m}ms")).unwrap_or("-".into()), format!("{proxy} {:.0}ms", latency.as_millis() as f64));
                Some(serde_json::json!({"proxy": proxy.endpoint(), "ms": latency.as_millis()}))
            }
            Select::None => {
                println!("{:<10} {:>9} {:>7} {:>14} {:>12}", provider.name(), fetched.len(), alive, med.map(|m| format!("{m}ms")).unwrap_or("-".into()), "NONE");
                None
            }
        };
        // dynamic geo detect: alive proxies grouped by country
        let geo = pool.detect_geo();
        let mut by_country: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for (cc, _) in &geo {
            *by_country.entry(if cc.is_empty() { "?".into() } else { cc.clone() }).or_insert(0) += 1;
        }
        println!("{:<10} unlock_countries: {}", provider.name(), {
            if by_country.is_empty() { "NONE".to_string() } else {
                by_country.iter().map(|(c, n)| format!("{c}x{n}")).collect::<Vec<_>>().join(" ")
            }
        });
        rows.push(serde_json::json!({"provider": provider.name(), "fetched": fetched.len(), "alive": alive, "median_ms": med, "selected": selected}));
    }

    let ts = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let out = serde_json::json!({"target": target, "budget_ms": budget_ms, "ts": ts, "runs": rows});
    let path = format!("fixtures/compare-{ts}.json");
    std::fs::create_dir_all("fixtures").ok();
    std::fs::write(&path, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    println!("\nfixture: {path}");
}