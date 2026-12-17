"""Oracle check for `polish`: same fix counts, log and member bytes as the Python version.
usage: compare_polish.py WORKDIR [ID...]   — input as in the pipeline: qa/final/cor_ID, base_ID, else qa/rebuild/ID;
language from qa/rebuild/ID.meta.json (fr/en/de, else en); dictionary WORKDIR/qa/dict.
compare_polish.py --files LANG EPUB...      — any EPUBs, one language"""
import json, os, re, subprocess, sys, tempfile, zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from ebook_toolkit.epub.polish import polish

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")


def members(p):
    z = zipfile.ZipFile(p)
    return [(i.filename, z.read(i)) for i in z.infolist()]


def one(job):
    key, src, lang, dic = job
    with tempfile.TemporaryDirectory() as td:
        try:
            fx = polish(src, f"{td}/py.epub", dic, lang, f"{td}/py.log")
            py = " ".join(f"{k}={v}" for k, v in sorted(fx.items())) or "no changes"
        except Exception as e:
            py = f"crash: {type(e).__name__}: {e}"
        r = subprocess.run([BIN, "polish", src, f"{td}/rs.epub", "--dict", dic, "--lang", lang, "--log", f"{td}/rs.log"],
                           capture_output=True, text=True)
        rs = r.stdout.strip() or r.stderr.strip()[-300:]
        if py != rs:
            return key, f"result py={py[:200]!r} rs={rs[:200]!r}"
        if py.startswith("crash"):
            return key, None
        a, b = open(f"{td}/py.log", encoding="utf-8").read().split("\n"), open(f"{td}/rs.log", encoding="utf-8").read().split("\n")
        if a != b:
            k = next((k for k, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
            return key, f"log differs at {k}: py={a[k:k+1]} rs={b[k:k+1]}"
        mp, mr = members(f"{td}/py.epub"), members(f"{td}/rs.epub")
        if [n for n, _ in mp] != [n for n, _ in mr]:
            return key, "member names differ"
        bad = [n for (n, x), (_, y) in zip(mp, mr) if x != y]
        return key, f"{len(bad)} members differ: {bad[:3]}" if bad else None


def jobs(argv):
    if argv[0] == "--files":
        dic = os.environ.get("EBOOK_TOOLKIT_DICT", "")
        return [(p, p, argv[1], dic) for p in argv[2:]]
    w, out = argv[0], []
    ids = argv[1:] or sorted((m.group(1) for f in os.listdir(f"{w}/qa/rebuild") if (m := re.fullmatch(r"(\d+)\.meta\.json", f))), key=int)
    for i in ids:
        src = next(p for p in (f"{w}/qa/final/cor_{i}.epub", f"{w}/qa/final/base_{i}.epub", f"{w}/qa/rebuild/{i}.epub") if os.path.exists(p) or p.endswith(f"rebuild/{i}.epub"))
        lang = json.load(open(f"{w}/qa/rebuild/{i}.meta.json")).get("language", "en")
        out.append((i, src, lang if lang in ("fr", "en", "de") else "en", f"{w}/qa/dict"))
    return out


if __name__ == "__main__":
    js = [j for j in jobs(sys.argv[1:]) if os.path.exists(j[1])]
    bad = 0
    with ProcessPoolExecutor(6) as ex:
        for k, err in ex.map(one, js):
            if err:
                bad += 1; print(k, err[:600], flush=True)
    print(f"{len(js) - bad}/{len(js)} identical")
