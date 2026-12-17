"""Oracle check for `repair` (reflow): same counts, log and member bytes as the Python version.
usage: compare_repair.py LANG DICTDIR EPUB..."""
import subprocess, sys, tempfile, zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from ebook_toolkit.epub.repair import reflow

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")
LANG, DIC = sys.argv[1], sys.argv[2]


def one(src):
    with tempfile.TemporaryDirectory() as td:
        try:
            py = " ".join(f"{k}={v}" for k, v in reflow(src, f"{td}/py.epub", DIC, LANG, f"{td}/py.log").items())
        except Exception as e:
            py = f"crash: {type(e).__name__}: {e}"
        r = subprocess.run([BIN, "repair", src, f"{td}/rs.epub", "--dict", DIC, "--lang", LANG, "--log", f"{td}/rs.log"],
                           capture_output=True, text=True)
        rs = r.stdout.strip() or "crash: " + r.stderr.strip()[-200:]
        if py.startswith("crash") or rs.startswith("crash"):
            return src, None if py.startswith("crash") and rs.startswith("crash") else f"py={py[:200]} rs={rs[:200]}"
        if py != rs:
            return src, f"result py={py!r} rs={rs!r}"
        a, b = open(f"{td}/py.log", encoding="utf-8").read().split("\n"), open(f"{td}/rs.log", encoding="utf-8").read().split("\n")
        if a != b:
            k = next((k for k, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
            return src, f"log differs at {k}: py={a[k:k+1]} rs={b[k:k+1]}"
        zp, zr = zipfile.ZipFile(f"{td}/py.epub"), zipfile.ZipFile(f"{td}/rs.epub")
        if zp.namelist() != zr.namelist():
            return src, "member names differ"
        bad = [n for n in zp.namelist() if zp.read(n) != zr.read(n)]
        return src, (f"{len(bad)} members differ: {bad[:3]}" if bad else None)


if __name__ == "__main__":
    ps = sys.argv[3:]
    n_bad = 0
    with ProcessPoolExecutor(6) as ex:
        for p, err in ex.map(one, ps):
            if err:
                n_bad += 1; print(p.rsplit("/", 1)[-1][:50], err[:700], flush=True)
    print(f"{len(ps) - n_bad}/{len(ps)} identical")
