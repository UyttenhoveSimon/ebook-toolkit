"""Oracle check for pdf.extract.page_lines: compare the Rust `pdf-lines` dump with the Python one, page by page.
usage: compare_lines.py PDF..."""
import json, subprocess, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")


def py_dump(pdf):
    import pymupdf
    from ebook_toolkit.pdf.extract import page_lines
    out = []
    for p in pymupdf.open(pdf):
        ls = page_lines(p)
        out.append([p.number, [[l["text"], list(l["bbox"]), l["size"], l["bold"], l["ital"], l["mono"], list(l["dir"]),
                                l.get("toc", False), l.get("aside", False)] for l in ls]])
    return out


def one(pdf):
    try:
        py = py_dump(pdf)
    except Exception as e:
        py = f"crash {e}"
    r = subprocess.run([BIN, "pdf-lines", pdf], capture_output=True, text=True)
    rs = [json.loads(x) for x in r.stdout.splitlines()] if r.returncode == 0 else f"crash {r.stderr[-300:]}"
    if isinstance(py, str) or isinstance(rs, str):
        return pdf, 0, 0, (py if isinstance(py, str) else "") + " | " + (rs if isinstance(rs, str) else "")
    bad = [(a, b) for a, b in zip(py, rs) if a != b]
    nlines = sum(len(a[1]) for a in py)
    msg = None
    if len(py) != len(rs):
        msg = f"pages py={len(py)} rs={len(rs)}"
    elif bad:
        a, b = bad[0]
        k = next((i for i, (x, y) in enumerate(zip(a[1], b[1])) if x != y), min(len(a[1]), len(b[1])))
        msg = f"{len(bad)} pages differ; p{a[0]} line {k}: py={a[1][k] if k < len(a[1]) else None} rs={b[1][k] if k < len(b[1]) else None}"
    return pdf, len(py), nlines, msg


if __name__ == "__main__":
    ok = 0
    with ProcessPoolExecutor(6) as ex:
        for pdf, n, nl, msg in ex.map(one, sys.argv[1:]):
            print(f"{Path(pdf).name[:50]}: {n} pages {nl} lines " + (msg[:1500] if msg else "identical"), flush=True)
            ok += msg is None
    print(f"{ok}/{len(sys.argv) - 1} identical")
