//! geo-fix — resolve a (possibly geo-blocked) stream URL to a working proxy.
//!
//! `cargo run --release --bin geo-fix -- <target-url> [--budget-ms N] [--limit N]`
//! prints the selected working proxy + its country and exits 0 when a proxy
//! reaches the target within budget; exits 1 when none does. Intended as the
//! gate a player/keeper calls before opening a stream.

use proxy_rotator::{Pool, ProbeResult, Prober, Provider, Proxy, Select};
use std::time::{Duration, Instant};
use tokio::time::timeout;

async fn probe_through(proxy: &Proxy, target: &str) -> Result<Duration, String> {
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

struct CmdProber {
    target: String,
}
impl Prober for CmdProber {
    fn probe(&self, p: &Proxy, _t: &str) -> Result<ProbeResult, String> {
        let proxy = p.clone();
        let target = self.target.clone();
        std::thread::scope(|s| {
            let handle = s.spawn(move || {
                let rt = tokio::runtime::Runtime::new().unwrap();
                rt.block_on(probe_through(&proxy, &target)).map(|d| ProbeResult { latency: d })
            });
            handle.join().unwrap()
        })
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let target = args.iter().skip(1).find(|a| !a.starts_with("--")).cloned();
    let budget_ms: u64 = args.iter().position(|a| a == "--budget-ms").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(2000);
    let limit: usize = args.iter().position(|a| a == "--limit").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(25);
    let target = target.expect("usage: geo-fix <target-url> [--budget-ms N] [--limit N]");

    let provider = proxy_rotator::providers::proxmint::ProxmintProvider { limit, ..Default::default() };
    let fetched = provider.fetch().await;
    if fetched.is_empty() {
        eprintln!("geo-fix: no proxies from provider");
        std::process::exit(1);
    }
    let mut pool = Pool::new(CmdProber { target: target.clone() })
        .with_max_latency(Duration::from_millis(budget_ms));
    for p in &fetched {
        pool.add(p.clone());
    }
    pool.refresh(&target);
    match pool.select(&target) {
        Select::Ok { proxy, latency } => {
            let geo = pool.detect_geo();
            let countries: Vec<&str> = geo.iter().map(|(c, _)| c.as_str()).collect();
            println!("OK proxy={} country={:?} latency_ms={:.0} unlock_countries={}", proxy, proxy.country, latency.as_millis() as f64, countries.join(","));
        }
        Select::None => {
            eprintln!("geo-fix: no proxy reaches {target} within {budget_ms}ms");
            std::process::exit(1);
        }
    }
}