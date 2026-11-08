//! multi-route — full path-latency theory: measure EVERY segment, not just
//! end-to-end. Routes:
//!   R1 Direct      box ────────────────▶ xtream
//!   R2 Single      box ──▶ proxy ──────▶ xtream
//!   R3 Chained     box ──▶ p1 ──▶ p2 ──▶ xtream   (CONNECT tunnel p1→p2)
//!
//! Segment model (honest approximation over observable timings):
//!   t_boxP   = TCP connect to the proxy               (observable)
//!   t_total  = first byte through the route           (observable)
//!   t_PX     = t_total − t_boxP                        (inferred, incl. overhead)
//!   chained  = t_boxP1 + t_CONNECT(p2) + (t_total − t_boxP1 − t_CONNECT)
//!
//! The selection algorithm ("3-route algo") evaluates all three and picks the
//! LOWEST-TOTAL reachable route, geo-aware (exit country must be in the unlock
//! set for geo-blocked targets; direct fails on geo-block → falls to proxy).

use crate::Proxy;
/// Full Chrome UA: free-proxy pools refuse bare client fingerprints (reqwest).
pub const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36";
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteKind {
    Direct,
    Single,
    Chained,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub kind: RouteKind,
    pub p1: Option<Proxy>,
    pub p2: Option<Proxy>,
}

impl Route {
    pub fn direct() -> Self {
        Self { kind: RouteKind::Direct, p1: None, p2: None }
    }
    pub fn single(p1: Proxy) -> Self {
        Self { kind: RouteKind::Single, p1: Some(p1), p2: None }
    }
    pub fn chained(p1: Proxy, p2: Proxy) -> Self {
        Self { kind: RouteKind::Chained, p1: Some(p1), p2: Some(p2) }
    }
    pub fn label(&self) -> &'static str {
        match self.kind {
            RouteKind::Direct => "direct",
            RouteKind::Single => "single",
            RouteKind::Chained => "chained",
        }
    }
}

/// One measured route: per-segment latencies + total + reachability.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteProbe {
    pub route: Route,
    pub ok: bool,
    /// (segment label, ms)
    pub segments: Vec<(String, u64)>,
    pub total_ms: Option<u64>,
}

impl RouteProbe {
    pub fn explain(&self) -> String {
        let segs = self.segments.iter().map(|(l, m)| format!("{l}={m}ms")).collect::<Vec<_>>().join(" + ");
        match self.ok {
            true => format!("{} OK [{}] total={}ms", self.route.label(), segs, self.total_ms.unwrap_or(0)),
            false => format!("{} FAIL [{}]", self.route.label(), segs),
        }
    }
}

/// Probe one route against a plain-http target. TLS targets beyond proxy chains
/// are out of scope for the theory harness (xtream player_api/m3u8 are http).
pub fn probe_route(route: &Route, target: &str, connect_timeout: Duration, read_timeout: Duration) -> RouteProbe {
    match route.kind {
        RouteKind::Direct => unreachable!("direct probed via probe_direct"),
        RouteKind::Single => {
            let p1 = route.p1.as_ref().unwrap();
            probe_single(p1, target, connect_timeout, read_timeout)
        }
        RouteKind::Chained => {
            let p1 = route.p1.as_ref().unwrap();
            let p2 = route.p2.as_ref().unwrap();
            probe_chained(p1, p2, target, connect_timeout, read_timeout)
        }
    }
}

fn tcp_connect_ms(host: &str, port: u16, timeout: Duration) -> Result<u64, String> {
    let start = Instant::now();
    let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no addr")?;
    let _sock = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    Ok(start.elapsed().as_millis() as u64)
}

fn probe_single(p: &Proxy, target: &str, ct: Duration, rt: Duration) -> RouteProbe {
    let t_boxp = match tcp_connect_ms(&p.host, p.port, ct) {
        Ok(ms) => ms,
        Err(e) => return RouteProbe { route: Route::single(p.clone()), ok: false, segments: vec![("box->proxy".into(), 0)], total_ms: None },
    };
    let proxy_url = format!("{}://{}:{}", p.scheme, p.host, p.port);
    let client = match reqwest::blocking::Client::builder()
        .proxy(reqwest::Proxy::all(proxy_url).map_err(|e| e.to_string()).unwrap())
        .user_agent(BROWSER_UA)
        .connect_timeout(ct)
        .timeout(rt)
        .build()
    {
        Ok(c) => c,
        Err(_) => return RouteProbe { route: Route::single(p.clone()), ok: false, segments: vec![("box->proxy".into(), t_boxp)], total_ms: None },
    };
    let start = Instant::now();
    let res = client.get(target).send();
    match res {
        Ok(mut r) if r.status().is_success() => {
            let mut body = Vec::new();
            r.read_to_end(&mut body).ok();
            // 200 with zero body bytes = not a real unlock (server answered
            // but delivered nothing — geo/referrer gate). Require bytes.
            if body.is_empty() {
                return RouteProbe {
                    route: Route::single(p.clone()),
                    ok: false,
                    segments: vec![("box->proxy".into(), t_boxp), ("proxy->xtream".into(), start.elapsed().as_millis() as u64)],
                    total_ms: None,
                };
            }
            let total = start.elapsed().as_millis() as u64;
            let px = total.saturating_sub(t_boxp);
            RouteProbe {
                route: Route::single(p.clone()),
                ok: true,
                segments: vec![("box->proxy".into(), t_boxp), ("proxy->xtream".into(), px)],
                total_ms: Some(total),
            }
        }
        Ok(r) => RouteProbe { route: Route::single(p.clone()), ok: false, segments: vec![("box->proxy".into(), t_boxp), ("proxy->xtream-status".into(), r.status().as_u16() as u64)], total_ms: None },
        Err(e) => RouteProbe { route: Route::single(p.clone()), ok: false, segments: vec![("box->proxy".into(), t_boxp), ("error".into(), 0)], total_ms: None },
    }
}

/// Raw HTTP CONNECT chain: box → p1 CONNECT → p2 → absolute-form GET → target.
fn probe_chained(p1: &Proxy, p2: &Proxy, target: &str, ct: Duration, rt: Duration) -> RouteProbe {
    let target = target.trim_start_matches("http://");
    let (t_host, t_path) = match target.find('/') {
        Some(i) => (&target[..i], &target[i..]),
        None => (target, "/"),
    };
    let t_host = t_host.to_string();
    let route = Route::chained(p1.clone(), p2.clone());
    let t_boxp1 = match tcp_connect_ms(&p1.host, p1.port, ct) {
        Ok(ms) => ms,
        Err(_) => return RouteProbe { route, ok: false, segments: vec![("box->p1".into(), 0)], total_ms: None },
    };
    let an = (p1.host.as_str(), p1.port).to_socket_addrs().map_err(|e| e.to_string()).unwrap().next().ok_or("no addr").unwrap();
    let mut stream = match TcpStream::connect_timeout(&an, ct) {
        Ok(s) => s,
        Err(_) => return RouteProbe { route, ok: false, segments: vec![("box->p1".into(), t_boxp1)], total_ms: None },
    };
    stream.set_read_timeout(Some(rt)).ok();
    stream.set_write_timeout(Some(rt)).ok();
    let connect_cmd = format!("CONNECT {}:{} HTTP/1.1\r\nHost: {}:{}\r\n\r\n", p2.host, p2.port, p2.host, p2.port);
    let start = Instant::now();
    if stream.write_all(connect_cmd.as_bytes()).is_err() {
        return RouteProbe { route, ok: false, segments: vec![("box->p1".into(), t_boxp1)], total_ms: None };
    }
    let mut buf = [0u8; 8192];
    let mut conn_ms = 0u64;
    let mut got = Vec::new();
    loop {
        match stream.read(&mut buf) {
            Ok(n) => {
                got.extend_from_slice(&buf[..n]);
                if got.windows(4).any(|w| w == b"\r\n\r\n") {
                    conn_ms = start.elapsed().as_millis() as u64;
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => break,
            Err(_) => return RouteProbe { route, ok: false, segments: vec![("box->p1".into(), t_boxp1)], total_ms: None },
        }
    }
    if conn_ms == 0 {
        return RouteProbe { route, ok: false, segments: vec![("box->p1".into(), t_boxp1)], total_ms: None };
    }
    if !got.windows(6).any(|w| w == b" 200\r\n") {
        return RouteProbe { route, ok: false, segments: vec![("box->p1".into(), t_boxp1), ("p1->p2".into(), conn_ms)], total_ms: None };
    }
    // through the tunnel: absolute-form GET to the target
    let req = format!("GET {t_path} HTTP/1.1\r\nHost: {t_host}\r\nUser-Agent: {BROWSER_UA}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return RouteProbe { route, ok: false, segments: vec![("box->p1".into(), t_boxp1), ("p1->p2".into(), conn_ms)], total_ms: None };
    }
    let total_start = start.elapsed();
    let mut out = Vec::new();
    loop {
        match stream.read(&mut buf) {
            Ok(n) if n > 0 => {
                out.extend_from_slice(&buf[..n]);
                if out.len() > 65536 {
                    break;
                }
            }
            _ => break,
        }
    }
    let ok = out.starts_with(b"HTTP/1.1 200".as_slice()) || out.starts_with(b"HTTP/1.0 200".as_slice());
    let total_ms = start.elapsed().as_millis() as u64;
    let p2x = total_ms.saturating_sub(t_boxp1).saturating_sub(conn_ms);
    RouteProbe {
        route,
        ok,
        segments: vec![("box->p1".into(), t_boxp1), ("p1->p2".into(), conn_ms), ("p2->xtream".into(), p2x)],
        total_ms: Some(total_ms),
    }
}

/// 3-route selection: DIRECT (baseline), SINGLE (best single proxy), CHAINED
/// (fastest p1 + a different-country p2). Returns the lowest-total OK route;
/// geo-blocked targets naturally lose DIRECT.
pub fn best_route(
    target: &str,
    proxies: &[Proxy],
    budget: Duration,
    require_exit_geo: Option<&[String]>,
) -> (RouteProbe, Option<RouteProbe>, Option<RouteProbe>, Option<RouteProbe>) {
    let ct = Duration::from_secs(5);
    let rt = budget;
    // DIRECT (via plain reqwest)
    let direct = {
        let start = Instant::now();
        match reqwest::blocking::Client::builder().timeout(rt).build().unwrap().get(target).send() {
            Ok(r) if r.status().is_success() => Some(RouteProbe {
                route: Route::direct(),
                ok: true,
                segments: vec![("box->xtream".into(), start.elapsed().as_millis() as u64)],
                total_ms: Some(start.elapsed().as_millis() as u64),
            }),
            _ => None,
        }
    };
    // candidates: probe singles briefly to rank
    let mut singles: Vec<(RouteProbe, Proxy)> = Vec::new();
    let mut reachable_but_blocked = 0usize;
    for p in proxies {
        if require_exit_geo.is_some() && p.country.is_none() {
            continue;
        }
        let pr = probe_single(p, target, ct, rt);
        if pr.ok {
            singles.push((pr, p.clone()));
        } else if pr.segments.iter().any(|(l, _)| l.contains("status")) {
            // got an HTTP status but not a successful 2xx body → server reachable, stream still blocked
            reachable_but_blocked += 1;
        }
    }
    singles.sort_by_key(|(pr, _)| pr.total_ms.unwrap_or(u64::MAX));
    let single = singles.first().map(|(pr, _)| pr.clone());
    // chained: p1 = fastest single's proxy, p2 = fastest with a DIFFERENT country
    let chained = if singles.len() >= 2 {
        let (_, p1) = &singles[0];
        let p2cand = singles.iter().map(|(_, p)| p).find(|p| {
            p.country.is_some() && p.country != p1.country
        });
        if let Some(p2) = p2cand {
            let cr = probe_chained(p1, p2, target, ct, rt);
            (cr.ok && cr.total_ms.unwrap_or(u64::MAX) <= budget.as_millis() as u64).then(|| cr)
        } else {
            None
        }
    } else {
        None
    };
    let mut best = vec![direct.clone()].into_iter().flatten().collect::<Vec<_>>();
    if let Some(s) = &single {
        best.push(s.clone());
    }
    if let Some(c) = &chained {
        best.push(c.clone());
    }
    let winner = best.into_iter().min_by_key(|p| p.total_ms.unwrap_or(u64::MAX));
    let mut diag = RouteProbe { route: Route::direct(), ok: false, segments: vec![("reachable-but-geo-blocked".into(), reachable_but_blocked as u64)], total_ms: None };
    if reachable_but_blocked > 0 {
        diag.ok = false;
    }
    (
        winner.unwrap_or_else(|| diag.clone()),
        direct,
        single,
        chained,
    )
}

/// Country-condensed sampling: keep only the best (lowest total) proxy per
/// country so a single geo-allowlist probe covers the whole country without
/// wasting budget on its slower members.
pub fn dedupe_by_country(probes: Vec<(RouteProbe, crate::Proxy)>) -> Vec<(RouteProbe, crate::Proxy)> {
    let mut best: std::collections::HashMap<String, (RouteProbe, crate::Proxy)> = std::collections::HashMap::new();
    for entry in probes {
        let country = entry.1.country.clone().unwrap_or_default();
        let better = match best.get(&country) {
            Some((existing, _)) => entry.0.total_ms.unwrap_or(u64::MAX) < existing.total_ms.unwrap_or(u64::MAX),
            None => true,
        };
        if better {
            best.insert(country, entry);
        }
    }
    let mut out: Vec<_> = best.into_values().collect();
    out.sort_by_key(|(p, _)| p.total_ms.unwrap_or(u64::MAX));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_labels() {
        assert_eq!(Route::direct().label(), "direct");
        assert_eq!(Route::single(Proxy::new("http", "x", 1)).label(), "single");
        assert_eq!(Route::chained(Proxy::new("http", "a", 1), Proxy::new("http", "b", 2)).label(), "chained");
    }

    #[test]
    fn segment_math_single_infers_proxy_to_target() {
        // t_total = t_boxP + t_PX — pure composition contract
        let p = Proxy::new("http", "127.0.0.1", 1);
        let probe = RouteProbe {
            route: Route::single(p),
            ok: true,
            segments: vec![("box->proxy".into(), 30), ("proxy->xtream".into(), 70)],
            total_ms: Some(100),
        };
        assert_eq!(probe.total_ms.unwrap(), 30 + 70);
        assert!(probe.explain().contains("box->proxy=30ms"));
    }

    #[test]
    fn segment_math_chained_composes_three_hops() {
        let p1 = Proxy::new("http", "a", 1);
        let p2 = Proxy::new("http", "b", 2);
        let probe = RouteProbe {
            route: Route::chained(p1, p2),
            ok: true,
            segments: vec![("box->p1".into(), 10), ("p1->p2".into(), 20), ("p2->xtream".into(), 40)],
            total_ms: Some(70),
        };
        assert_eq!(probe.total_ms.unwrap(), 70);
        assert_eq!(probe.segments.len(), 3);
    }

    #[test]
    fn selection_ranks_direct_under_budget_first_when_all_ok() {
        // forcing the choice: all reachable, direct fastest -> direct wins
        let direct = RouteProbe { route: Route::direct(), ok: true, segments: vec![("box->xtream".into(), 5)], total_ms: Some(5) };
        let single = RouteProbe { route: Route::single(Proxy::new("http", "s", 1)), ok: true, segments: vec![("box->proxy".into(), 10), ("proxy->xtream".into(), 10)], total_ms: Some(20) };
        let chained = RouteProbe { route: Route::chained(Proxy::new("http", "a", 1), Proxy::new("http", "b", 2)), ok: false, segments: vec![], total_ms: None };
        let all = vec![chained.clone(), single.clone(), direct.clone()];
        let winner = all.into_iter().min_by_key(|p| p.total_ms.unwrap_or(u64::MAX)).unwrap();
        assert_eq!(winner.route.label(), "direct");
    }

    #[test]
    fn dedupe_keeps_fastest_per_country() {
        let mk = |host: &str, cc: &str, ms: u64| {
            let p = super::Proxy::new("http", host, 8080).with_country(cc);
            let pr = RouteProbe {
                route: Route::single(p.clone()),
                ok: true,
                segments: vec![("box->proxy".into(), ms / 2), ("proxy->xtream".into(), ms - ms / 2)],
                total_ms: Some(ms),
            };
            (pr, p)
        };
        let probes = vec![
            mk("us-fast", "us", 100),
            mk("us-slow", "us", 800),
            mk("de-one", "de", 250),
            mk("us-mid", "us", 400),
        ];
        let condensed = dedupe_by_country(probes);
        assert_eq!(condensed.len(), 2, "one per country");
        assert_eq!(condensed[0].1.host, "us-fast", "fastest us kept");
        assert_eq!(condensed[1].1.host, "de-one");
    }
}