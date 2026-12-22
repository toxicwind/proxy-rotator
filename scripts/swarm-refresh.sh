#!/usr/bin/env bash
# Swarm refresh (permanent, 2026-12-13): harvest https-clean proxies ->
# regenerate searxng outgoing proxies -> restart searxng. Run by cron 6-hourly.
# Log: ~/pens/var/state/swarm-refresh.log (append-only, rotated by size check).
# 2026-12-22 oddity-c: fail loud (was exit 0 with gen+restart failing 31/38
# runs); searxng is pitchfork-managed (control-plane/searxng :25263), not
# docker; restart only when settings actually regenerated.
set -u
export PATH="/home/toxic/.local/bin:$PATH"
LOG="$HOME/pens/var/state/swarm-refresh.log"
mkdir -p "$(dirname "$LOG")"
{
  echo "=== swarm-refresh $(date -Is) ==="
  cd "$HOME/pens/barn/product/proxy-rotator" || exit 1
  rc=0
  timeout 2400 python3 -u scripts/harvest.py || { echo "harvest FAILED rc=$?"; rc=1; }
  if python3 -u scripts/gen-searxng-settings.py; then
    /home/toxic/.local/bin/pitchfork restart control-plane/searxng >/dev/null 2>&1 \
      && echo "searxng restarted (pitchfork)" \
      || { echo "searxng restart FAILED"; rc=1; }
  else
    echo "gen-searxng FAILED rc=$? (settings.yml unchanged, no restart)"
    rc=1
  fi
  echo "--- https-pool head ---"
  head -5 cache/https-pool.txt 2>/dev/null || echo "pool missing"
  echo "$rc" > "$LOG.rc"
} >> "$LOG" 2>&1
# rotate at ~5MB
if [ -f "$LOG" ] && [ "$(stat -c%s "$LOG")" -gt 5242880 ]; then
  mv "$LOG" "$LOG.1"
fi
exit "$(cat "$LOG.rc" 2>/dev/null || echo 1)"
