"""Oracle check for pdf.layout.figure_regions on page_lines output (and the rotated-area map).
usage: compare_figs.py PDF..."""
import json, subprocess, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")


def py_dump(pdf):
    import pymupdf
    from ebook_toolkit.pdf.extract import page_lines
    from ebook_toolkit.pdf.layout import figure_regions
    out = []
    for p in pymupdf.open(pdf):
        figs = figure_regions(p, page_lines(p))
        rot = [[list(k), a] for k, a in getattr(p, "_rot", {}).items()]
        out.append([p.number, [list(r) for r in figs], rot])
    return out


def one(pdf):
    try:
        py = py_dump(pdf)
    except Exception as e:
        return pdf, 0, 0, f"py crash {e}"
    r = subprocess.run([BIN, "pdf-figs", pdf], capture_output=True, text=True)
    if r.returncode:
        return pdf, 0, 0, f"rs crash {r.stderr[-300:]}"
    rs = [json.loads(x) for x in r.stdout.splitlines()]
    nf = sum(len(a[1]) for a in py)
    bad = [(a, b) for a, b in zip(py, rs) if a != b]
    return pdf, len(py), nf, (f"{len(bad)} pages differ; first p{bad[0][0][0]}: py={bad[0][0][1:]} rs={bad[0][1][1:]}" if bad else None)


if __name__ == "__main__":
    ok = 0
    with ProcessPoolExecutor(6) as ex:
        for pdf, n, nf, msg in ex.map(one, sys.argv[1:]):
            print(f"{Path(pdf).name[:50]}: {n} pages {nf} figs " + (msg[:1500] if msg else "identical"), flush=True)
            ok += msg is None
    print(f"{ok}/{len(sys.argv) - 1} identical")
