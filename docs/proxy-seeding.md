# Proxy-list seeding via blackbird (2026-11-08)

Sources curated through blackbird (flux code-patterns borrow → github_repos,
the sanctioned engine), NOT hand-picked:

1. `monosans/proxy-list` — HTTP/SOCKS4/SOCKS5, re-checked hourly, fastest-first,
   includes exit IP + ASN + geolocation. **Seed source** for fixtures/proxy-seed.list.
2. `proxifly/free-proxy-list` — updated every 5 min + rotating proxy API (100+ countries).
3. `oxylabs/free-proxy-list` — US IPs.
4. `clarketm/proxy-list` — updated daily.

Reseed:
```bash
curl -s "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies.json" -o /tmp/monosans.json
python3 /home/toxic/tmp/seed_monosans.py
```

Rotator consumption: `CrawlexProvider { path: "fixtures/proxy-seed.list" }` (compare includes it).

## Live verdict on the geo-blocked Xtream target (same session)
- proxmint elite 15/15 "alive" (reachability) but 0 unlock (403-country / 407-auth).
- 130-proxy CFFI brute force: pass=0.
- seeded monosans top-30: pass=0 (000 dead-here + 407 + 503).
- Conclusion: free pools do not unlock this allowlist; next lanes = residential /
  country-condensed probing / stream mirrors ([Opc.x] variants).

## Country-condensed geo probing lane (2026-11-09)
`dedupe_by_country(probes)`: keep the fastest per country before probing, so a
single probe learns the country's allowlist verdict without wasting budget on
its slower peers (allowlist-learning lane for 2xx-but-blocked targets).