# Geo-unlock brute force — verdict (2026-11-08)

Target: http://195.128.27.253:2095/live/cabtxNjD/a7ztYjf/8102.m3u8 (single-slot Xtream; 0 bytes direct).

Method: CFFI (curl_chrome116 full Chrome fingerprint) through EVERY proxy —
130 proxies (proxmint elite + proxyscrape http/socks4/socks5), 16-way parallel, 6s cap.

**VERDICT: pass=0 / 130.** No free proxy returned 2xx+bytes.

## Taxonomy (what the proxy-list devs miss — their checkers probe example.com)
| status | meaning | count | handling |
|---|---|---|---|
| 403 + small body | proxy ALIVE, exit country geo-BLOCKED by target | high | dynamic country filter (learn, don't blacklist) |
| 407 | proxy itself auth-gated for CONNECT | high | permanently excluded |
| 000 | proxy dead/reset | rest | standard dead filter |
| 2xx + bytes | real unlock | 0 | THE goal (targeted probe, not generic check) |

## Theory segment model (multi_route.rs) — VALIDATED
- box->proxy measured (TCP connect), proxy->xtream inferred (total − boxP),
  chained = 3 segments via CONNECT tunnel. Output shows per-segment ms.

## Next lanes (ranked)
1. Residential/whitelisted-country SOCKS pool (the allowlist is per-country; free exit geos are wrong).
2. Country-condensed probing: probe 1-2 proxies per country FIRST to learn the allowlist, then focus.
3. Mirror URLs / alternate streams ([Opc.2]/[Opc.3] variants in esencial.m3u may not share the gate).
