"""Oracle check for `fix`: same change list and member bytes as the Python version; members that went through
the HTML re-parse (html5ever in Rust, libxml2 in Python) are compared on their words only.
usage: compare_fix.py EPUB..."""
import html, re, subprocess, sys, tempfile, zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from ebook_toolkit.epub.fix import fix

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")


def words(b):
    t = re.sub(r"<head\b.*?</head>", " ", b.decode("utf-8", "ignore"), flags=re.S)
    return html.unescape(re.sub(r"<[^>]+>", " ", t)).split()


def one(src):
    with tempfile.TemporaryDirectory() as td:
        try:
            ch = fix(src, f"{td}/py.epub"); py = f"{len(ch)} {ch[:8]}"
        except Exception as e:
            ch, py = [], f"crash: {type(e).__name__}"
        r = subprocess.run([BIN, "fix", src, f"{td}/rs.epub"], capture_output=True, text=True)
        rs = r.stdout.strip() or "crash: " + r.stderr.strip()[-200:]
        if py.startswith("crash"):
            return src, f"python {py}; rust {rs[:200]}"
        if py != rs:
            return src, f"result py={py[:300]!r} rs={rs[:300]!r}"
        reparsed = {c.split(":", 1)[1] for c in ch if c.startswith("reparse:")}
        zp, zr = zipfile.ZipFile(f"{td}/py.epub"), zipfile.ZipFile(f"{td}/rs.epub")
        if zp.namelist() != zr.namelist():
            return src, "member names differ"
        bad, soft = [], 0
        for n in zp.namelist():
            a, b = zp.read(n), zr.read(n)
            if a == b:
                continue
            if n.rsplit("/", 1)[-1] in reparsed:
                if words(a) == words(b):
                    soft += 1; continue
                wa, wb = words(a), words(b)
                k = next((k for k, (x, y) in enumerate(zip(wa, wb)) if x != y), min(len(wa), len(wb)))
                bad.append(f"{n} words@{k} py={wa[k:k+6]} rs={wb[k:k+6]}")
            else:
                bad.append(n)
        return src, (f"{len(bad)} members differ: {bad[:3]}" if bad else None)


if __name__ == "__main__":
    ps = sys.argv[1:]
    n_bad = 0
    with ProcessPoolExecutor(6) as ex:
        for p, err in ex.map(one, ps):
            if err:
                n_bad += 1; print(p.rsplit("/", 1)[-1][:50], err[:700], flush=True)
    print(f"{len(ps) - n_bad}/{len(ps)} identical")
