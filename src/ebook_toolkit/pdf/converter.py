"""High-level PDF -> EPUB conversion API and CLI.

    from ebook_toolkit.pdf import convert
    convert("in.pdf", "out.epub", title="T", author="A", lang="fr")
"""
import argparse
import os
import re
import tempfile

import pymupdf

from .builder import Builder
from .writer import write_epub


def spread_gutter(page, strict=True):
    """x of the gutter when a landscape page holds two book pages side by side, else None.
    The gutter must cross no line of text, so splitting never cuts a line; stray 1-2 character OCR specks are ignored.
    strict: both halves must hold text (used to recognise a spread document); else one side may be empty."""
    w, h = page.rect.width, page.rect.height
    if w < h * 1.15:
        return None
    lines = []
    for b in page.get_text("dict", flags=0)["blocks"]:
        if b["type"] != 0:
            continue
        for l in b["lines"]:
            t = "".join(s["text"] for s in l["spans"]).strip()
            if len(t) > 2:
                lines.append(l["bbox"])
    free = [x for x in range(int(w * 0.3), int(w * 0.7) + 1) if not any(r[0] < x < r[2] for r in lines)]
    if not free:
        return None
    x = min(free, key=lambda v: abs(v - w / 2))
    left = sum(1 for r in lines if r[2] <= x)
    right = sum(1 for r in lines if r[0] >= x)
    if strict and (left < 3 or right < 3):
        return None
    return float(x)


def split_spreads(pdf):
    """Path of a copy of PDF with two-page spreads split into single pages (and the page map), or None."""
    src = pymupdf.open(pdf)
    gut = [spread_gutter(p) for p in src]
    text_pages = sum(1 for p in src if p.get_text("text").strip())
    if sum(g is not None for g in gut) < max(3, 0.3 * text_pages):
        return None
    out, first = pymupdf.open(), []
    for pno, p in enumerate(src):
        first.append(len(out))
        w, h = p.rect.width, p.rect.height
        g = gut[pno] if gut[pno] is not None else spread_gutter(p, strict=False)
        off = (p.cropbox.x0, p.cropbox.y0, p.cropbox.x0, p.cropbox.y0)
        clips = [(r + off) & p.mediabox for r in (pymupdf.Rect(0, 0, g, h), pymupdf.Rect(g, 0, w, h))] if g and not p.rotation else []
        if any(c.is_empty for c in clips):
            clips = []  # rotated pages or odd page boxes: keep the page whole rather than guess
        for clip in clips or (None,):
            out.insert_pdf(src, from_page=pno, to_page=pno)
            if clip:
                out[-1].set_cropbox(clip)
    out.set_toc([[lvl, t, first[pg - 1] + 1 if 1 <= pg <= len(first) else pg] for lvl, t, pg, *_ in src.get_toc(simple=False)])
    fd, path = tempfile.mkstemp(suffix=".pdf"); os.close(fd)
    out.save(path)
    return path


def convert(pdf, out, title, author, lang="en"):
    """Convert one PDF into an EPUB 3 file; returns a small stats dict."""
    split = split_spreads(pdf)
    try:
        return _convert(split or pdf, out, title, author, lang)
    finally:
        if split:
            os.remove(split)


def _convert(pdf, out, title, author, lang):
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
