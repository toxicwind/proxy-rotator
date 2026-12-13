#!/usr/bin/env bash
# Swarm refresh (permanent, 2026-12-13): harvest https-clean proxies ->
# regenerate searxng outgoing proxies -> restart searxng. Run by cron 6-hourly.
# Log: ~/pens/var/state/swarm-refresh.log (append-only, rotated by size check).
set -u
export PATH="/home/toxic/.local/bin:$PATH"
LOG="$HOME/pens/var/state/swarm-refresh.log"
mkdir -p "$(dirname "$LOG")"
{
  echo "=== swarm-refresh $(date -Is) ==="
  cd "$HOME/pens/barn/product/proxy-rotator" || exit 1
  timeout 2400 python3 -u scripts/harvest.py || echo "harvest FAILED rc=$?"
  python3 -u scripts/gen-searxng-settings.py || echo "gen-searxng FAILED rc=$?"
  docker restart searxng >/dev/null 2>&1 && echo "searxng restarted" || echo "searxng restart FAILED"
  echo "--- https-pool head ---"
  head -5 cache/https-pool.txt 2>/dev/null || echo "pool missing"
} >> "$LOG" 2>&1
# rotate at ~5MB
if [ -f "$LOG" ] && [ "$(stat -c%s "$LOG")" -gt 5242880 ]; then
  mv "$LOG" "$LOG.1"
fi
