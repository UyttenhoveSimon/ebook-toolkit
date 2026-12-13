"""Run EPUBCheck on every EPUB of a folder tree (e.g. a Calibre library) in parallel."""
import glob
import json
import os
from concurrent.futures import ThreadPoolExecutor

from ..epub.check import epubcheck


def check_all(root, jobs=4):
    files = sorted(glob.glob(os.path.join(root, "**", "*.epub"), recursive=True))
    with ThreadPoolExecutor(jobs) as ex:
        return dict(zip(files, ex.map(epubcheck, files)))


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit epubcheck", description=__doc__)
    ap.add_argument("root"); ap.add_argument("--json"); ap.add_argument("--jobs", type=int, default=4)
    a = ap.parse_args(argv)
    res = check_all(a.root, a.jobs)
    summary = {f: (None if r is None else {"errors": len(r[0]), "warnings": len(r[1])}) for f, r in res.items()}
    if a.json:
        json.dump(summary, open(a.json, "w"), ensure_ascii=False, indent=1)
    bad = {f: s for f, s in summary.items() if s and (s["errors"] or s["warnings"])}
    for f, s in bad.items():
        print(f"{s['errors']:4d} errors {s['warnings']:4d} warnings  {f}")
    print(f"{len(summary) - len(bad)}/{len(summary)} EPUBs without errors or warnings")
    return 0 if not bad else 1
