"""Convert many PDFs/DjVus to verified, EPUBCheck-clean EPUB 3.

usage: convert_batch.py books.csv OUTDIR [--jobs 3] [--force-ocr] [--render]

books.csv columns: path,title,author,lang   (lang: en, fr, de, ...)

For each book:
  1. DjVu -> PDF (ddjvu), when needed
  2. OCR with ocrmypdf when the PDF has (almost) no text layer, or always with --force-ocr
     (set TESSDATA_PREFIX to a tessdata_best folder for better accuracy, see scripts/get_tessdata_best.sh)
  3. pdf2epub.py, then verify.py (page-by-page coverage report)
  4. rebuild_check.py -> OUTDIR/<n>/book.epub (strict EPUB 3, EPUBCheck, text comparison)
  5. --render: sample pages rendered at e-reader size into montage.png (needs calibre's ebook-convert)
A summary is written to OUTDIR/summary.json.
"""
import argparse, csv, json, os, re, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
L3 = {"en": "eng", "fr": "fra", "de": "deu", "it": "ita", "es": "spa", "nl": "nld", "pt": "por", "la": "lat"}


def run(cmd, **k):
    return subprocess.run(cmd, capture_output=True, text=True, **k)


def chars_per_page(pdf):
    import pymupdf
    d = pymupdf.open(pdf)
    idx = range(0, d.page_count, max(1, d.page_count // 20))
    return sum(len(d[i].get_text().strip()) for i in idx) / max(1, len(idx))


def one(n, row, a):
    w = os.path.join(a.outdir, f"{n:03d}")
    os.makedirs(w, exist_ok=True)
    res = dict(n=n, **row)
    try:
        src = row["path"]
        if src.lower().endswith(".djvu"):
            run(["ddjvu", "-format=pdf", src, f"{w}/src.pdf"], timeout=3600, check=True)
            src = f"{w}/src.pdf"
        cpp = chars_per_page(src)
        res["chars_per_page"] = round(cpp)
        if a.force_ocr or cpp < 150:
            r = run(["ocrmypdf", "--force-ocr" if a.force_ocr else "--skip-text", "--oversample", "400",
                     "-l", L3.get(row["lang"], "eng"), "-O", "0", "--jobs", "4", src, f"{w}/ocr.pdf"], timeout=14400)
            if r.returncode not in (0, 6):
                raise RuntimeError("ocr failed: " + r.stderr[-300:])
            src = f"{w}/ocr.pdf"; res["ocr"] = True
        r = run([sys.executable, "-I", os.path.join(HERE, "pdf2epub.py"), src, f"{w}/raw.epub",
                 "--title", row["title"], "--author", row["author"], "--lang", row["lang"]], timeout=14400)
        if r.returncode:
            raise RuntimeError("pdf2epub failed: " + r.stderr[-300:])
        res["convert"] = r.stdout.strip()[-200:]
        v = run([sys.executable, "-I", os.path.join(HERE, "verify.py"), src, f"{w}/raw.epub"], timeout=14400)
        open(f"{w}/verify.txt", "w").write(v.stdout + v.stderr)
        m = re.search(r"pages_checked=(\d+) below97=(\d+)", v.stdout)
        res["pages_checked"], res["pages_below_97pct"] = (int(m.group(1)), int(m.group(2))) if m else (None, None)
        sys.path.insert(0, HERE)
        import rebuild_check
        rep = rebuild_check.check(f"{w}/raw.epub", f"{w}/book.epub")
        res["epubcheck_errors"] = len(rep.get("errors", [])); res["epubcheck_warnings"] = len(rep.get("warnings", []))
        res["perfect_structure"] = rep.get("perfect")
        if a.render and shutil.which("ebook-convert"):
            run([sys.executable, "-I", os.path.join(HERE, "mont.py"), f"{w}/book.epub", f"{w}/montage.png"], timeout=3600)
    except Exception as e:
        res["error"] = str(e)[:500]
    return res


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("csv"); ap.add_argument("outdir")
    ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("--force-ocr", action="store_true")
    ap.add_argument("--render", action="store_true")
    a = ap.parse_args()
    os.makedirs(a.outdir, exist_ok=True)
    rows = list(csv.DictReader(open(a.csv, newline="", encoding="utf-8")))
    out = []
    with ThreadPoolExecutor(a.jobs) as ex:
        for r in ex.map(lambda nr: one(nr[0], nr[1], a), enumerate(rows)):
            out.append(r)
            print(json.dumps({k: r.get(k) for k in ("n", "title", "ocr", "pages_checked", "pages_below_97pct",
                                                     "epubcheck_errors", "epubcheck_warnings", "error")}, ensure_ascii=False), flush=True)
            json.dump(out, open(os.path.join(a.outdir, "summary.json"), "w"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
