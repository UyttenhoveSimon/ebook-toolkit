"""Oracle check for `correct`: the Rust version must give the same result (change count or error message),
the same log and the same member bytes as the Python version.
usage: compare_correct.py WORKDIR [ID...]   (WORKDIR holds qa/manual/ID.json, qa/final/base_ID.epub, qa/rebuild/ID.epub)"""
import os, re, subprocess, sys, tempfile, zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from ebook_toolkit.epub.correct import correct, CorrectionError

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")
W = sys.argv[1]

def members(p):
    z = zipfile.ZipFile(p)
    return [(i.filename, z.read(i)) for i in z.infolist()]

def one(i):
    src = f"{W}/qa/final/base_{i}.epub"
    if not os.path.exists(src):
        src = f"{W}/qa/rebuild/{i}.epub"
    man = f"{W}/qa/manual/{i}.json"
    with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as td:
        try:
            py = f"{correct(src, f'{td}/py.epub', man, f'{td}/py.log')} changes"
        except CorrectionError as e:
            py = f"error: {e}"
        except Exception as e:
            py = f"crash: {type(e).__name__}: {e}"
        r = subprocess.run([BIN, "correct", src, f"{td}/rs.epub", man, "--log", f"{td}/rs.log"], capture_output=True, text=True)
        rs = r.stdout.strip() or r.stderr.strip()[-300:]
        if py != rs:
            return i, f"result py={py[:300]!r} rs={rs[:300]!r}"
        if py.startswith(("error", "crash")):
            return i, None
        if open(f"{td}/py.log", encoding="utf-8").read() != open(f"{td}/rs.log", encoding="utf-8").read():
            a, b = open(f"{td}/py.log", encoding="utf-8").read().split("\n"), open(f"{td}/rs.log", encoding="utf-8").read().split("\n")
            k = next((k for k, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
            return i, f"log differs at {k}: py={a[k:k+1]} rs={b[k:k+1]}"
        mp, mr = members(f"{td}/py.epub"), members(f"{td}/rs.epub")
        if [n for n, _ in mp] != [n for n, _ in mr]:
            return i, "member names differ"
        bad = [n for (n, a), (_, b) in zip(mp, mr) if a != b]
        return i, f"{len(bad)} members differ: {bad[:3]}" if bad else None

if __name__ == "__main__":
    ids = sys.argv[2:] or sorted((m.group(1) for f in os.listdir(f"{W}/qa/manual") if (m := re.fullmatch(r"(\d+)\.json", f))), key=int)
    bad = 0
    with ProcessPoolExecutor(6) as ex:
        for i, err in ex.map(one, ids):
            if err:
                bad += 1; print(i, err[:600])
    print(f"{len(ids) - bad}/{len(ids)} identical")
