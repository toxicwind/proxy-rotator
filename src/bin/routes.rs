//! routes — live theory tester for the 3-route latency model.
//!
//! Fetches proxies (proxmint), measures the SAME target over three routes and
//! prints every segment:
//!   direct   box ────────────────▶ xtream
//!   single   box ──▶ proxy ──────▶ xtream   (t_PX = total − box→proxy)
//!   chained  box ──▶ p1 ──▶ p2 ──▶ xtream   (CONNECT tunnel, 3 segments)
//!
//! Usage: routes --target <url> [--limit N] [--budget-ms N]

use proxy_rotator::multi_route::{best_route, probe_route, Route, RouteKind, RouteProbe};
use proxy_rotator::Provider;
use std::time::Duration;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let target = args.iter().skip(1).find(|a| !a.starts_with("--")).cloned().expect("usage: routes <target-url> [--limit N] [--budget-ms N]");
    let limit: usize = args.iter().position(|a| a == "--limit").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(20);
    let budget = Duration::from_millis(args.iter().position(|a| a == "--budget-ms").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(3000));
    let verbose = args.iter().any(|a| a == "--verbose");

    let provider = proxy_rotator::providers::proxmint::ProxmintProvider { limit, ..Default::default() };
    let fetched = provider.fetch().await;
    println!("target: {target}");
    println!("fetched: {} proxies", fetched.len());

    let (winner, direct, single, chained) = best_route(&target, &fetched, budget, None);
    println!("\n--- 3-route segment table (theory) ---");
    match &direct {
        Some(p) => println!("R1 direct  {}", p.explain()),
        None => println!("R1 direct  FAIL (blocked/error)"),
    }
    match &single {
        Some(p) => println!("R2 single  {}", p.explain()),
        None => println!("R2 single  FAIL (no proxy returned a real 2xx body)"),
    }
    match &chained {
        Some(p) => println!("R3 chained {}", p.explain()),
        None => println!("R3 chained FAIL (need >=2 working singles for a chain)"),
    }

    if winner.ok {
        println!("\n>>> WINNER: {}", winner.explain());
    } else if winner.segments.iter().any(|(l, _)| l.contains("reachable")) {
        println!("\n>>> NO ROUTE UNLOCKED THIS TARGET.");
        println!("    {} proxy(ies) REACHED the server but got a blocked status (geo/referrer gate).", winner.segments[0].1);
    } else {
        println!("\n>>> NO ROUTE UNLOCKED THIS TARGET (no route produced bytes).");
    }

    // segment insight: how much of total latency is box->proxy vs proxy->xtream?
    if let Some(s) = &single {
        if s.ok && s.segments.len() == 2 {
            let (b, t) = (s.segments[0].1, s.segments[1].1);
            println!(">>> single split: box->proxy {b}ms, proxy->xtream {t}ms (proxy is {:.0}% of path)", 100.0 * b as f64 / (b + t) as f64);
        }
    }

    if verbose {
        println!("\n--- per-proxy attempts (visible) ---");
        for p in &fetched {
            let r = probe_route(&Route::single(p.clone()), &target, Duration::from_secs(5), budget);
            println!("  {} {}", p.country.clone().unwrap_or("?-country".into()), r.explain());
        }
    }
}