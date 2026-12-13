"""Shared fixtures: synthetic PDFs, EPUBs, word lists and fake external tools."""
import io
import os
import stat
import sys
import textwrap
import zipfile

import pymupdf
import pytest
from PIL import Image, ImageDraw

PARA = ("It was the best of times, it was the worst of times, it was the age of wisdom, it was the age of "
        "foolishness, it was the epoch of belief, it was the epoch of incredulity, it was the season of Light, "
        "it was the season of Darkness, it was the spring of hope, it was the winter of despair. ")

WORDS_EN = ("the of and to in a is was it that for with as his on be at by this had not are but from or have "
            "times best worst age wisdom foolishness epoch belief incredulity season light darkness spring hope "
            "winter despair exchanges effect effects together level market trading order orders price prices "
            "number stock stocks section chapter figure table book reader story college bills hell different "
            "office benefit people because however between before after during should would could their there "
            "these those where which while about other into over under again further then once here when why "
            "how all any both each few more most some such only own same than too very can will just don "
            "college students effective really unparalleled realistically cornwallis rudimentary investment fortunate "
            "majority important journalism advertising criteria two thirds two-thirds").split()
WORDS_FR = ("le la les de des et est un une que qui dans en du pour pas au sur il elle ne se plus par "
            "temps était avait été autre comme tout tous livre chapitre page monde homme femme jour nuit "
            "montagne vallée maison était pendant leur fait faire dire voir quelque chose par dessus par-dessus").split()


@pytest.fixture(scope="session")
def dict_dir(tmp_path_factory):
    d = tmp_path_factory.mktemp("dict")
    for lang, words in (("en", WORDS_EN), ("fr", WORDS_FR), ("de", ["der", "die", "das", "und", "ist"]),
                        ("it", ["il", "di", "che", "la"])):
        with open(d / f"{lang}.txt", "w") as f:
            for i, w in enumerate(words):
                f.write(f"{w} {100000 - i * 10}\n")
    os.environ["EBOOK_TOOLKIT_DICT"] = str(d)
    os.environ["EBOOK_TOOLKIT_SYSTEM_WORDS"] = ""  # hermetic: same results with or without /usr/share/dict
    return str(d)


def _lines(text, width=58):
    return textwrap.wrap(text, width)


def make_text_pdf(path, pages=4, head="A TALE OF TESTING", hyphenate=True, toc=True, figure=True, table=True,
                  notes=True, dropcap=True, rotated=False, bullets=True):
    """A book-like PDF exercising most layout features."""
    doc = pymupdf.open()
    body = _lines(PARA * (pages * 3))
    i = 0
    for pno in range(pages):
        page = doc.new_page(width=420, height=600)
        page.insert_text((60, 30), f"{pno + 10} {head}" if pno % 2 else f"{head} {pno + 10}", fontsize=8)
        page.insert_text((205, 585), str(pno + 1), fontsize=8)
        y = 70
        if pno == 0:
            page.insert_text((60, y), "Chapter One", fontsize=20); y += 34
            if dropcap:
                page.insert_text((60, y + 18), "I", fontsize=32)
                page.insert_text((84, y), "n the beginning there was the text of the book.", fontsize=11)
                y += 16
                page.insert_text((84, y), "It continues here for the reader to enjoy.", fontsize=11)
                y += 30
        if pno == 1 and toc:
            for k, t in enumerate(("Introduction", "The Market", "Prices and Orders", "Conclusion", "Index", "Notes")):
                page.insert_text((60, y), f"{t} {'.' * 30} {k * 10 + 1}", fontsize=11); y += 16
            y = 600  # a printed table-of-contents page holds nothing else
        if pno == 3 and bullets:
            for t in ("first point of the list", "second point of the list"):
                page.insert_text((60, y), "\u2022", fontsize=11, fontname="Symbol")
                page.insert_text((74, y), t, fontsize=11); y += 16
            y += 8
        if pno == 2 and figure:
            img = Image.new("L", (300, 160), 255)
            dr = ImageDraw.Draw(img)
            for x in range(0, 300, 6):
                dr.line([(x, 80 + (x % 37) * 2 - 30), (x + 6, 80 + ((x + 6) % 37) * 2 - 30)], fill=0, width=2)
            buf = io.BytesIO(); img.save(buf, "PNG")
            page.insert_image(pymupdf.Rect(60, y, 360, y + 160), stream=buf.getvalue())
            page.insert_text((60, y + 175), "Figure 2.1 A chart of prices", fontsize=9)
            y += 195
        if pno == 2 and table:
            for r in range(4):
                for c, v in enumerate(("Stock", "12.5", "13.1", "4%") if r == 0 else (f"S{r}", f"{r}.{r}0", f"{r + 1}.25", f"{r * 3}%")):
                    page.insert_text((60 + c * 70, y), v, fontsize=10)
                y += 14
            y += 10
        if rotated and pno == 3:
            for r in range(6):
                for c in range(4):
                    page.insert_text((250 + c * 30, 500 - r * 60), f"cell {r}{c} 12.{r}", fontsize=9, rotate=90)
        while y < 520 and i < len(body):
            line = body[i]; i += 1
            if hyphenate and y + 16 >= 520 and i < len(body):
                nxt = body[i].split(" ", 1)
                if len(nxt[0]) > 6:
                    line += " " + nxt[0][:3] + "-"
                    body[i] = nxt[0][3:] + (" " + nxt[1] if len(nxt) > 1 else "")
            page.insert_text((60, y), line, fontsize=11)
            y += 16
        if notes:
            page.insert_text((60, 560), f"{pno + 1} A small note about {['wisdom', 'hope', 'light', 'despair', 'belief'][pno % 5]} and the season of the times.", fontsize=7)
    doc.set_toc([[1, "Chapter One", 1], [1, "Chapter Two", 2], [1, "Chapter Three", 3]])
    doc.save(path)
    return path


def make_scanned_pdf(path, pages=3, text=PARA):
    """Image of a page with an invisible OCR text layer on top (what ocrmypdf produces)."""
    doc = pymupdf.open()
    lines = _lines(text * 4)
    for pno in range(pages):
        page = doc.new_page(width=420, height=600)
        img = Image.new("L", (840, 1200), 250)
        dr = ImageDraw.Draw(img)
        for k in range(18):
            dr.rectangle([120, 160 + k * 32, 700, 170 + k * 32], fill=40)  # fake text lines
        if pno % 2 == 1:
            for x in range(150, 650, 5):
                dr.line([(x, 820 + (x % 97) * 2), (x + 5, 820 + ((x + 5) % 97) * 2)], fill=0, width=3)  # a chart
        buf = io.BytesIO(); img.save(buf, "PNG")
        page.insert_image(page.rect, stream=buf.getvalue())
        y = 85
        for k in range(18):
            if k < len(lines):
                t = lines[(pno * 18 + k) % len(lines)].replace("season", "seasou", 1) if k == 3 and pno == 0 else lines[(pno * 18 + k) % len(lines)]
                page.insert_text((60, y), t, fontsize=11, render_mode=3)
            y += 16
        if pno == 1:
            page.insert_text((80, 455), "xx 1 2 |", fontsize=9, render_mode=3)
    doc.save(path)
    return path


XHTML = '<?xml version="1.0" encoding="utf-8"?>\n<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{t}</title>{h}</head><body>{b}</body></html>'


def make_epub(path, docs, opf_extra="", files=None, title="Test Book", creator="Ann Author", lang="en", nav=True,
              ncx=True, mimetype_first=True, spine_dupes=False):
    """docs: list of (filename, body_html, head_html)."""
    z = zipfile.ZipFile(path, "w")
    if mimetype_first:
        z.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
    z.writestr("META-INF/container.xml", '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
    items, refs = [], []
    for k, (fn, body, head) in enumerate(docs):
        z.writestr(f"OEBPS/{fn}", body if body.lstrip().startswith("<?xml") or body.lstrip().startswith("<html") else XHTML.format(t=f"Doc {k}", h=head, b=body))
        items.append(f'<item id="d{k}" href="{fn}" media-type="application/xhtml+xml"/>')
        refs.append(f'<itemref idref="d{k}"/>')
        if spine_dupes:
            refs.append(f'<itemref idref="d{k}"/>')
    for fn, (data, mt) in (files or {}).items():
        z.writestr(f"OEBPS/{fn}", data)
        items.append(f'<item id="f{abs(hash(fn))}" href="{fn}" media-type="{mt}"/>')
    if nav:
        lis = "".join(f'<li><a href="{fn}">{fn}</a></li>' for fn, _, _ in docs)
        z.writestr("OEBPS/nav.xhtml", f'<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol>{lis}</ol></nav></body></html>')
        items.append('<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>')
    if ncx:
        pts = "".join(f'<navPoint id="n{k}" playOrder="{k + 1}"><navLabel><text>Part {k}</text></navLabel><content src="{fn}"/></navPoint>' for k, (fn, _, _) in enumerate(docs))
        z.writestr("OEBPS/toc.ncx", f'<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><head/><docTitle><text>t</text></docTitle><navMap>{pts}</navMap></ncx>')
        items.append('<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>')
    opf = (f'<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">'
           f'<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">x</dc:identifier><dc:title>{title}</dc:title>'
           f'<dc:creator>{creator}</dc:creator><dc:language>{lang}</dc:language></metadata>'
           f'<manifest>{"".join(items)}</manifest><spine{" toc=\"ncx\"" if ncx else ""}>{"".join(refs)}</spine>{opf_extra}</package>')
    z.writestr("OEBPS/content.opf", opf)
    if not mimetype_first:
        z.writestr("mimetype", "application/epub+zip")
    z.close()
    return path


def png_bytes(size=(80, 60), color=0):
    img = Image.new("L", size, 255)
    ImageDraw.Draw(img).rectangle([10, 10, size[0] - 10, size[1] - 10], fill=color)
    buf = io.BytesIO(); img.save(buf, "PNG")
    return buf.getvalue()


@pytest.fixture
def fake_bin(tmp_path, monkeypatch):
    """Create fake executables (calibredb, curl, ebook-convert, ocrmypdf, ddjvu, epubcheck) on PATH."""
    bindir = tmp_path / "bin"
    bindir.mkdir()

    def make(name, script):
        p = bindir / name
        p.write_text(f"#!{sys.executable}\n" + textwrap.dedent(script))
        p.chmod(p.stat().st_mode | stat.S_IEXEC)
        return p

    monkeypatch.setenv("PATH", f"{bindir}{os.pathsep}{os.environ['PATH']}")
    return make


def read_epub_text(path):
    import html
    import re
    z = zipfile.ZipFile(path)
    return " ".join(html.unescape(re.sub(r"<[^>]+>", " ", z.read(n).decode("utf-8", "ignore"))) for n in sorted(z.namelist()) if n.endswith(".xhtml"))
