import os, json, time, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor
HOME = os.path.expanduser("~")
ROOT = os.path.join(HOME, "pens/barn/product/proxy-rotator")
UA = {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36"}
candidates = []
seed = os.path.join(ROOT, "fixtures/proxy-seed.list")
if os.path.exists(seed):
    for l in open(seed, encoding="utf-8", errors="replace"):
        l = l.strip()
        if l and not l.startswith("#"):
            candidates.append(l)
print("seed candidates", len(candidates))
try:
    req = urllib.request.Request(
        "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies.json", headers=UA)
    with urllib.request.urlopen(req, timeout=25) as r:
        data = json.loads(r.read().decode("utf-8", "replace"))
    added = 0
    items = data if isinstance(data, list) else data.get("proxies", [])
    for it in items:
        if isinstance(it, str):
            u = it
        elif isinstance(it, dict):
            proto = it.get("protocol") or it.get("scheme") or "http"
            ip = it.get("ip") or it.get("host") or it.get("address") or ""
            port = it.get("port") or ""
            if not ip or not port:
                continue
            u = f"{proto}://{ip}:{port}"
        else:
            continue
        if u not in candidates:
            candidates.append(u)
            added += 1
    print("monosans items", len(items), "added", added, "total", len(candidates))
except Exception as e:
    print("monosans fetch ERR", type(e).__name__, str(e)[:200])

def probe(p):
    t0 = time.time()
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({"http": p, "https": p}))
    for target in ["https://example.com/", "http://example.com/"]:
        try:
            req = urllib.request.Request(target, headers=UA)
            with opener.open(req, timeout=6) as r:
                body = r.read(65536).decode("utf-8", "replace")
                if r.status == 200 and "Example Domain" in body:
                    return (p, round((time.time() - t0) * 1000), target)
                return None
        except Exception:
            continue
    return None

alive = []
candidates = candidates[:300]
print("probing candidates", len(candidates), flush=True)
with ThreadPoolExecutor(max_workers=24) as ex:
    for res in ex.map(probe, candidates):
        if res:
            alive.append(res)
            print(f"ALIVE {res[1]}ms {res[2]} {res[0]}", flush=True)
alive.sort(key=lambda x: x[1])
print(f"alive {len(alive)} of {len(candidates)} attempted")
for p, ms, target in alive:
    print(f"ALIVE {ms}ms {target} {p}")
cache = os.path.join(ROOT, "cache")
os.makedirs(cache, exist_ok=True)
poolpath = os.path.join(cache, "alive-pool.txt")
with open(poolpath, "w", encoding="utf-8") as f:
    f.write("# proxy-rotator alive pool — harvest.py parallel probe, 2xx Example Domain required\n")
    for p, ms, target in alive:
        f.write(p + "\n")
print("pool written", poolpath, "lines", len(alive))
