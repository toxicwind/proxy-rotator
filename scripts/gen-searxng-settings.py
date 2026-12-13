"""Regenerate searxng outgoing.proxies.all from the https-clean swarm pool.
Permanent form of the 2026-12-13 manual wiring: settings.yml is generated
output (secret preserved, everything else canonical). Run after each harvest.
Usage: python3 gen-searxng-settings.py [--dry-run]
"""
import os, re, sys
HOME = os.path.expanduser("~")
POOL = os.path.join(HOME, "pens/barn/product/proxy-rotator/cache/https-pool.txt")
SP = os.path.join(HOME, "pens/control-plane/docker/searxng/settings.yml")
entries = [l.strip() for l in open(POOL, encoding="utf-8") if l.strip() and not l.strip().startswith("#")]
top = entries[:12]
print("https-pool entries", len(entries), "wiring", len(top))
for e in top:
    print(" ", e)
assert top, "empty https pool — run harvest first"
lines = open(SP, encoding="utf-8").read().splitlines()
start = next((i for i, l in enumerate(lines) if l.startswith("outgoing:")), None)
assert start is not None, "no outgoing block in settings.yml"
end = next((i for i in range(start + 1, len(lines)) if re.match(r"^[A-Za-z_]+:", lines[i])), len(lines))
block = ["outgoing:", "  proxies:", "    all:"] + [f'      - "{e}"' for e in top]
new_lines = lines[:start] + block + lines[end:]
if "--dry-run" in sys.argv:
    print("dry-run: would replace lines", start + 1, "-", end)
else:
    open(SP, "w", encoding="utf-8").write("\n".join(new_lines) + "\n")
    print("settings.yml rewritten (secret preserved, untouched lines preserved)")
