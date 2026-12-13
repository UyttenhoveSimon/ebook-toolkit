"""High-level PDF -> EPUB conversion API and CLI.

    from ebook_toolkit.pdf import convert
    convert("in.pdf", "out.epub", title="T", author="A", lang="fr")
"""
import argparse
import re

import pymupdf

from .builder import Builder
from .writer import write_epub


def convert(pdf, out, title, author, lang="en"):
    """Convert one PDF into an EPUB 3 file; returns a small stats dict."""
    doc = pymupdf.open(pdf)
    b = Builder(doc, lang)
    b.analyse()
    toc = doc.get_toc()
    top = min((t[0] for t in toc), default=1)
    toc_pages = {}
    for lvl, t, pg in toc:
        if lvl == top and 1 <= pg <= len(doc) and (pg - 1) not in toc_pages:
            toc_pages[pg - 1] = t.strip()
    junk = sum(bool(re.search(r"\.(pdf|tif+|jpe?g|png|html?)$|^[\w-]*\d{3,}[\w-]*$", t or "", re.I)) for t in toc_pages.values())
    if len(toc_pages) < 3 or len(toc_pages) > 0.5 * len(doc) or junk > 0.3 * len(toc_pages):
        toc_pages = {p: None for p in range(0, len(doc), 25)}
    chapters = b.build(toc_pages)
    b.render_all()
    cover = doc[0].get_pixmap(matrix=pymupdf.Matrix(2, 2), colorspace=pymupdf.csGRAY).tobytes("png")
    write_epub(out, title, author, lang, chapters, b.images, cover)
    words = sum(len(re.sub("<[^>]+>", "", "".join(c)).split()) for _, c in chapters)
    return {"chapters": len(chapters), "images": len(b.images), "words": words, "body": b.body, "running": len(b.running)}


def main(argv=None):
    ap = argparse.ArgumentParser(prog="ebook-toolkit convert", description="Convert a PDF to a reflowable EPUB 3.")
    ap.add_argument("pdf"); ap.add_argument("out")
    ap.add_argument("--title", required=True); ap.add_argument("--author", required=True)
    ap.add_argument("--lang", default="en")
    a = ap.parse_args(argv)
    st = convert(a.pdf, a.out, a.title, a.author, a.lang)
    print("ok " + " ".join(f"{k}={v}" for k, v in st.items()))
