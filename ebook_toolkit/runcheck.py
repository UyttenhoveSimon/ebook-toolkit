import subprocess, json, os, sys, glob, hashlib
from concurrent.futures import ThreadPoolExecutor
L = sys.argv[1]; out = sys.argv[2]
files = sorted(glob.glob(f"{L}/*/*/*.epub"))
def one(f):
    h = hashlib.md5(f.encode()).hexdigest()[:12]
    j = f"{out}/{h}.json"
    if not os.path.exists(j):
        subprocess.run(["epubcheck", f, "--json", j, "-q"], capture_output=True, timeout=1800)
    try:
        d = json.load(open(j))
        sev = {}
        for m in d.get("messages", []):
            sev[m["severity"]] = sev.get(m["severity"], 0) + 1
        return f, sev
    except Exception as e:
        return f, {"CRASH": 1}
res = {}
with ThreadPoolExecutor(4) as ex:
    for f, sev in ex.map(one, files):
        res[f] = sev
json.dump(res, open(f"{out}/summary.json", "w"), ensure_ascii=False, indent=0)
import collections
print(len(res), collections.Counter(k for s in res.values() for k in s if k in ("FATAL", "ERROR", "CRASH")))
