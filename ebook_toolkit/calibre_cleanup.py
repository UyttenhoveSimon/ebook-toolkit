"""Clean every EPUB of a Calibre library: strict EPUB 3, EPUBCheck-clean, text unchanged.

usage: calibre_cleanup.py LIBRARY WORKDIR [--apply] [--backup DIR] [--ids 12 34 ...] [--jobs 3]
                                          [--reflow] [--lang-dict DIR]

Without --apply nothing in the library is touched: every book is rebuilt into WORKDIR and
a report (WORKDIR/report.json) lists what would change. With --apply, each book whose rebuilt
EPUB is perfect (no EPUBCheck error/warning, no word lost) replaces the library EPUB through
`calibredb add_format`, after the original is copied to --backup.

--reflow first runs reflow.py on books that look damaged by an old PDF conversion
(many sentences split across paragraphs); its log is kept next to the result for review.
Requires calibre's `calibredb` on PATH, and epubcheck for validation.
"""
import argparse, json, os, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
LANG = {"fra": "fr", "eng": "en", "deu": "de", "ita": "it", "spa": "es", "lat": "la", "nld": "nl", "por": "pt"}


def calibre_books(lib):
    out = subprocess.run(["calibredb", "--with-library", lib, "list", "--for-machine",
                          "-f", "title,authors,languages,uuid,formats"], capture_output=True, text=True, check=True).stdout
    return [b for b in json.loads(out) if any(f.lower().endswith(".epub") for f in (b.get("formats") or []))]


def needs_reflow(epub, lang, dictdir):
    import analyze
    analyze.D = dictdir
    _, m, _ = analyze.analyse(epub)
    if "unk_rate" not in m:
        return False
    per_k = m.get("para_break", 0) / max(1, m["words"]) * 1000
    return per_k >= 0.8


def process(book, a):
    bid = str(book["id"])
    src = next(f for f in book["formats"] if f.lower().endswith(".epub"))
    d = os.path.dirname(src)
    lang = LANG.get((book.get("languages") or ["eng"])[0], "en")
    meta = {"title": book["title"],
            "authors": book["authors"].split(" & ") if isinstance(book["authors"], str) else book["authors"],
            "language": lang, "uuid": book.get("uuid"),
            "cover": os.path.join(d, "cover.jpg") if os.path.exists(os.path.join(d, "cover.jpg")) else None}
    mf = os.path.join(a.workdir, f"{bid}.meta.json"); json.dump(meta, open(mf, "w"))
    work_src = src
    if a.reflow and needs_reflow(src, lang, a.lang_dict):
        work_src = os.path.join(a.workdir, f"{bid}.reflow.epub")
        subprocess.run([sys.executable, "-I", os.path.join(HERE, "reflow.py"), src, work_src, a.lang_dict, lang,
                        os.path.join(a.workdir, f"{bid}.reflow.log")], capture_output=True, text=True, check=True)
    import rebuild_check
    out = os.path.join(a.workdir, f"{bid}.epub")
    rep = rebuild_check.check(work_src, out, mf)
    rep.update(id=bid, title=book["title"], reflowed=work_src != src)
    if a.apply and rep.get("perfect") is True and not rep.get("error"):
        os.makedirs(a.backup, exist_ok=True)
        shutil.copy2(src, os.path.join(a.backup, f"{bid}_{os.path.basename(src)}"))
        r = subprocess.run(["calibredb", "--with-library", a.library, "add_format", bid, out], capture_output=True, text=True)
        rep["applied"] = r.returncode == 0
    return rep


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("library"); ap.add_argument("workdir")
    ap.add_argument("--apply", action="store_true")
    ap.add_argument("--backup", default=None)
    ap.add_argument("--ids", nargs="*")
    ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("--reflow", action="store_true")
    ap.add_argument("--lang-dict", default=os.environ.get("EBOOK_TOOLKIT_DICT", os.path.join(HERE, "..", "dict")))
    a = ap.parse_args()
    os.makedirs(a.workdir, exist_ok=True)
    a.backup = a.backup or os.path.join(a.workdir, "originals")
    books = calibre_books(a.library)
    if a.ids:
        books = [b for b in books if str(b["id"]) in set(a.ids)]
    report = []
    with ThreadPoolExecutor(a.jobs) as ex:
        for rep in ex.map(lambda b: process(b, a), books):
            report.append(rep)
            flag = "OK " if rep.get("perfect") else "!! "
            print(flag, rep["id"], rep["title"][:60], "errors", len(rep.get("errors", [])), "warnings",
                  len(rep.get("warnings", [])), "lost", rep.get("words_lost"), "applied" if rep.get("applied") else "", flush=True)
            json.dump(report, open(os.path.join(a.workdir, "report.json"), "w"), ensure_ascii=False, indent=1)
    perfect = sum(1 for r in report if r.get("perfect"))
    print(f"{perfect}/{len(report)} perfect" + (" (applied)" if a.apply else " (dry run: use --apply to replace)"))


if __name__ == "__main__":
    main()
