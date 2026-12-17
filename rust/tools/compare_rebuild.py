"""Oracle check for `rebuild`: same stats and members as the Python version (dcterms:modified masked). XHTML from
the html5lib fallback is compared on words; re-encoded images on their pixels' size.
usage: compare_rebuild.py WORKDIR EPUB...   (meta from WORKDIR/qa/rebuild/<ID>.meta.json, ID = file name prefix)"""
import html, io, json, os, re, subprocess, sys, tempfile, zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from ebook_toolkit.epub.rebuild import rebuild

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")
W = sys.argv[1]


def words(b):
    t = re.sub(r"<head\b.*?</head>", " ", b.decode("utf-8", "ignore"), flags=re.S)
    return html.unescape(re.sub(r"<[^>]+>", " ", t)).split()


def one(src):
    i = os.path.basename(src).split("_")[0]
    mp = f"{W}/qa/rebuild/{i}.meta.json"
    meta = json.load(open(mp)) if os.path.exists(mp) else None
    with tempfile.TemporaryDirectory() as td:
        try:
            py = json.dumps(rebuild(src, f"{td}/py.epub", meta))
        except Exception as e:
            py = f"crash: {type(e).__name__}: {str(e)[:100]}"
        r = subprocess.run([BIN, "rebuild", src, f"{td}/rs.epub"] + ([mp] if meta else []), capture_output=True, text=True)
        rs = r.stdout.strip() or "crash: " + r.stderr.strip()[-200:]
        if py.startswith("crash") or rs.startswith("crash"):
            return src, None if py.startswith("crash") and rs.startswith("crash") else f"py={py[:200]} rs={rs[:200]}"
        if py != rs:
            return src, f"stats py={py} rs={rs}"
        zp, zr = zipfile.ZipFile(f"{td}/py.epub"), zipfile.ZipFile(f"{td}/rs.epub")
        if zp.namelist() != zr.namelist():
            a, b = zp.namelist(), zr.namelist()
            return src, f"names differ: py-only {[x for x in a if x not in b][:3]} rs-only {[x for x in b if x not in a][:3]}"
        bad, soft = [], []
        for n in zp.namelist():
            a, b = zp.read(n), zr.read(n)
            if n.endswith(".opf"):
                a, b = (re.sub(rb"<meta property=\"dcterms:modified\">[^<]*</meta>", b"", x) for x in (a, b))
            if a == b:
                continue
            if n.endswith(".png") and a[:4] == b[:4] == b"\x89PNG":
                from PIL import Image
                if Image.open(io.BytesIO(a)).size == Image.open(io.BytesIO(b)).size:
                    soft.append(n); continue
            if n.endswith(".xhtml") and words(a) == words(b):
                soft.append("~" + n); continue
            k = next((k for k, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
            bad.append(f"{n}@{k}: py={a[max(0,k-60):k+60]!r} rs={b[max(0,k-60):k+60]!r}")
        if bad:
            return src, f"{len(bad)} members differ (+{len(soft)} soft): {bad[0][:700]}"
        return src, (f"SOFT {soft[:4]}" if soft else None)


if __name__ == "__main__":
    ps = sys.argv[2:]; nb = ns = 0
    with ProcessPoolExecutor(6) as ex:
        for p, err in ex.map(one, ps):
            if err:
                if err.startswith("SOFT"): ns += 1
                else: nb += 1
                print(os.path.basename(p)[:45], err[:900], flush=True)
    print(f"{len(ps) - nb - ns}/{len(ps)} identical, {ns} equal in words/pixels, {nb} differ")
