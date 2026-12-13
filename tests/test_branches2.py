"""More branch coverage: parallel paths, paragraph rules, rebuild corner cases."""
import io
import zipfile

import pymupdf
import pytest
from conftest import make_epub, make_scanned_pdf, png_bytes, read_epub_text
from PIL import Image
from test_pdf_features import body_lines, page

from ebook_toolkit.epub.rebuild import rebuild
from ebook_toolkit.pdf import convert
from ebook_toolkit.pdf.builder import Builder


def html_of(epub):
    z = zipfile.ZipFile(epub)
    return " ".join(z.read(n).decode() for n in sorted(z.namelist()) if n.endswith(".xhtml"))


def test_parallel_scanned_and_many_figures(tmp_path, dict_dir, monkeypatch):
    monkeypatch.setenv("EBOOK_TOOLKIT_JOBS", "2")
    pdf = make_scanned_pdf(str(tmp_path / "big.pdf"), pages=42)
    st = convert(pdf, str(tmp_path / "big.epub"), "B", "A", "en")
    assert st["images"] >= 16                         # one chart per odd page, rendered in parallel


def test_paragraph_rules(tmp_path, dict_dir):
    doc = pymupdf.open()
    L = body_lines(120)
    # page 1: two consecutive h2 lines (merged), lone bullet glyph line then text, no-indent paragraphs closed by short lines
    page(doc, [(60, 80, "A Heading Split", 15), (60, 100, "Over Two Lines", 15),
               (60, 140, "•", 11, "symb"), (120, 160, "item text far to the right of the bullet", 11)]
         + [(60, 190 + k * 15, l, 11) for k, l in enumerate(L[0:3])] + [(60, 235, "Short end.", 11)]
         + [(60, 250 + k * 15, (l[0].upper() + l[1:]) if k == 0 else l, 11) for k, l in enumerate(L[3:6])] + [(60, 295, "Another short end.", 11)]
         + [(60, 320 + k * 15, l, 11) for k, l in enumerate(L[6:20])]
         + [(60, 530, "and this line ends with a broken word inter-", 11)])
    # page 2: continuation after a hyphen across the page break, a word broken without hyphen, OCR-dot hyphen
    page(doc, [(60, 80, "national markets are open to the traders of the world and the", 11),
               (60, 95, "price of the stock goes up and down every day in the mar", 11),
               (60, 110, "ket of the city where the traders live and work all year round.", 11)]
         + [(60, 140 + k * 15, l, 11) for k, l in enumerate(L[20:30])])
    for _ in range(3):  # vocabulary for "market"/"international"
        page(doc, [(60, 80 + k * 15, l, 11) for k, l in enumerate(L[30:60])] + [(60, 540, "the market international market", 11)])
    path = str(tmp_path / "p.pdf"); doc.save(path)
    out = str(tmp_path / "p.epub")
    convert(path, out, "P", "A", "en")
    h = html_of(out)
    txt = " ".join(read_epub_text(out).split())
    assert "A Heading Split Over Two Lines" in txt
    assert "• item text far to the right" in txt
    assert "Short end.</p>" in h
    assert "international markets" in txt
    assert "in the market of the city" in txt


def test_split_words_doc(tmp_path, dict_dir):
    doc = pymupdf.open()
    from conftest import WORDS_EN
    longw = [w for w in WORDS_EN if len(w) >= 7][:40]
    words = " ".join(f"the {w} and the {w} and the {w[:3]} {w[3:]} of it" for w in longw) + " "
    words = words * 2
    lines = [words[i:i + 70] for i in range(0, len(words), 70)]
    for pg in range(4):
        page(doc, [(40, 70 + i * 13, l, 9) for i, l in enumerate(lines[pg * 30:(pg + 1) * 30])])
    path = str(tmp_path / "s.pdf"); doc.save(path)
    b = Builder(pymupdf.open(path), "en"); b.analyse()
    assert b.fix_split


def test_scanned_heading_isolation_and_rotation(tmp_path, dict_dir):
    pdf = make_scanned_pdf(str(tmp_path / "s.pdf"), pages=2)
    d = pymupdf.open(pdf)
    d[0].insert_text((60, 190), "Big Heading Glued To Text", fontsize=16, render_mode=3)
    d.save(str(tmp_path / "s2.pdf"))
    out = str(tmp_path / "s.epub")
    convert(str(tmp_path / "s2.pdf"), out, "S", "A", "en")
    assert "<h2>Big Heading Glued To Text</h2>" not in html_of(out)
    b = Builder(pymupdf.open(str(tmp_path / "s2.pdf")), "en"); b.analyse()
    pg = b.doc[0]
    pg._rot = {(0, 0, 100, 100): 90}
    assert b._fig_matrix(pg, pymupdf.Rect(10, 10, 50, 50)) != pymupdf.Matrix(2.2, 2.2)


# ------------------------------------------------------------------ rebuild corners
def test_rebuild_covers_and_nested_toc(tmp_path):
    nav = ('<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>'
           '<nav epub:type="toc"><ol><li><a href="a.xhtml">A</a><ol><li><a href="a.xhtml#s1">A.1</a><ol><li><a href="a.xhtml#s2">A.1.1</a></li></ol></li></ol></li>'
           '<li><a href="b.xhtml">B</a></li><li><a href="http://x">ext</a></li></ol></nav></body></html>')
    p = make_epub(str(tmp_path / "t.epub"), [("a.xhtml", "<h1 id='s1'>A</h1><p id='s2'>x</p>", ""), ("b.xhtml", "<p>b</p>", "")], nav=False)
    z = zipfile.ZipFile(p, "a"); z.writestr("OEBPS/nav.xhtml", nav); z.close()
    opf = zipfile.ZipFile(p).read("OEBPS/content.opf").decode().replace("<manifest>", '<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>')
    z = zipfile.ZipFile(p, "a"); z.writestr("OEBPS/content.opf", opf); z.close()
    for name, data in (("cover.png", png_bytes((50, 70))), ("cover2.jpg", b"not an image")):
        cov = tmp_path / name; cov.write_bytes(data)
        out = str(tmp_path / f"o_{name}.epub")
        rebuild(p, out, {"title": "T", "cover": str(cov)})
        n = zipfile.ZipFile(out).read("OEBPS/nav.xhtml").decode()
        assert n.count("<ol>") == 3
        assert ("OEBPS/images/cover.jpg" in zipfile.ZipFile(out).namelist()) == (name == "cover.png")


def test_rebuild_more_corners(tmp_path):
    body = """
    <table>tail?<tr><td>a</td></tr>after row<caption>c1</caption><caption>c2 <b>bold</b></caption><thead><tr><td>h1</td></tr></thead>
    <thead><tr><td>h2</td></tr></thead><tfoot><tr><td>f1</td></tr></tfoot><tfoot><tr><td>f2</td></tr></tfoot><tbody><tr><td>b</td></tr></tbody></table>
    <dl>text<dt>t</dt><dd>d</dd></dl>
    <table><tr>row text<span>x</span></tr></table>
    <table><tr></tr></table>
    <p><a href="">empty href</a> <a href="#">hash</a> <a>no href</a> <a href="b.xhtml#zz">bad frag</a></p>
    <img/><svg xmlns="http://www.w3.org/2000/svg"></svg>
    """
    p = make_epub(str(tmp_path / "c.epub"), [("a.xhtml", body, ""), ("b.xhtml", "<p>b</p>", "")],
                  files={"weird.png": (b"\x89PNG\r\n\x1a\n" + b"\0" * 20, "image/png")})
    out = str(tmp_path / "c_out.epub")
    rebuild(p, out)
    txt = " ".join(read_epub_text(out).split())
    for w in ("tail?", "after row", "c1", "c2 bold", "h1", "h2", "f1", "f2", "row text", "empty href", "bad frag"):
        assert w in txt, w


def test_rebuild_body_attrs_and_bad_ncx(tmp_path):
    doc = ('<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>t</title></head>'
           '<body onload="x()" class="b" id="top"><p>text</p></body></html>')
    p = make_epub(str(tmp_path / "b.epub"), [("a.xhtml", doc, "")], nav=False)
    z = zipfile.ZipFile(p, "a"); z.writestr("OEBPS/toc.ncx", "<ncx><navMap><navPoint><content/></navPoint>"); z.close()
    out = str(tmp_path / "b_out.epub")
    rebuild(p, out)
    h = zipfile.ZipFile(out).read("OEBPS/text/x0001.xhtml").decode()
    assert 'onload' not in h and 'class="b"' in h


def test_layout_filters():
    from test_branches import L

    from ebook_toolkit.pdf.layout import figure_regions
    R = pymupdf.Rect
    doc = pymupdf.open(); pg = doc.new_page(width=420, height=600)
    pg.insert_image(R(-50, -50, -10, -10), stream=png_bytes((30, 30)))          # off page
    pg.draw_rect(R(500, 500, 600, 600), fill=(0, 0, 0))                          # off page drawing
    pg.draw_rect(R(20, 20, 400, 580), fill=(0.8, 0.8, 0.8))                      # big tinted background
    pg.draw_rect(R(30, 30, 50, 50), color=None, fill=(1, 1, 1))                  # white fill
    pg.draw_rect(R(60, 200, 70, 205), fill=(0, 0, 0))                            # too small for a figure
    for k in range(3):                                                           # framed box: few paths
        pg.draw_rect(R(60, 300 + k, 360, 380 - k))
    pg.draw_rect(R(60, 420, 360, 500), fill=(0.2, 0.2, 0.2))                      # big image region with lots of text
    pg.insert_image(R(60, 420, 360, 500), stream=png_bytes((300, 80)))
    lines = [L("x" * 60, (60, 425 + k * 5, 360, 429 + k * 5)) for k in range(16)]
    lines += [L("y" * 50, (60, 305 + k * 8, 360, 312 + k * 8)) for k in range(8)]
    figs = figure_regions(pg, lines)
    assert all(f.y0 >= 400 for f in figs)


def test_repair_inline_dehyph(tmp_path, dict_dir):
    from ebook_toolkit.epub.repair import reflow
    body = ("<p>The traders of the market discussed the price with <i>the market</i> fortu-</p>"
            "<p>nate brokers of the city who came to the market every single day of the week.</p>"
            "<p>The traders of the market discussed the price with the <i>fortu-</i></p>"
            "<p>nate brokers of the city who came to the market every single day of the week.</p>"
            "<p></p><p>lower case text after an empty paragraph goes on.</p>")
    p = make_epub(str(tmp_path / "d.epub"), [("a.xhtml", body, "")])
    reflow(p, str(tmp_path / "o.epub"), dict_dir, "en", str(tmp_path / "l"))
    h = html_of(str(tmp_path / "o.epub"))
    assert "fortunate brokers" in h and "<i>fortu</i>nate brokers" in h


def test_main_module():
    import runpy
    import sys
    sys.argv = ["ebook-toolkit", "--version"]
    with pytest.raises(SystemExit) as e:
        runpy.run_module("ebook_toolkit", run_name="__main__")
    assert e.value.code == 0


def test_repeated_sentence_footer_is_dropped(tmp_path, dict_dir):
    doc = pymupdf.open()
    L = body_lines(200)
    for k in range(6):
        p = page(doc, [(60, 80 + i * 15, l, 11) for i, l in enumerate(L[k * 25:(k + 1) * 25])])
        p.insert_text((60, 560), "This document cannot be reproduced without the written permission of the publisher.", fontsize=8)
    path = str(tmp_path / "f.pdf"); doc.save(path)
    out = str(tmp_path / "f.epub"); convert(path, out, "F", "A", "en")
    assert "cannot be reproduced" not in read_epub_text(out)


def test_tinted_title_box_on_scan_stays_text(tmp_path, dict_dir):
    from PIL import ImageDraw
    doc = pymupdf.open()
    L = body_lines(80)
    for pno in range(3):
        pg = doc.new_page(width=420, height=600)
        img = Image.new("L", (840, 1200), 250)
        dr = ImageDraw.Draw(img)
        if pno == 0:
            dr.rectangle([150, 200, 690, 420], fill=195)                       # light grey title box
            dr.rectangle([260, 280, 580, 320], fill=40)                        # the printed title
        for k in range(20):
            dr.rectangle([120, 500 + k * 30, 700, 510 + k * 30], fill=40)      # body text lines
        buf = io.BytesIO(); img.save(buf, "PNG")
        pg.insert_image(pg.rect, stream=buf.getvalue())
        if pno == 0:
            pg.insert_text((130, 155), "Part One Overview", fontsize=20, render_mode=3)
        for k in range(20):
            pg.insert_text((60, 258 + k * 15), L[pno * 20 + k], fontsize=11, render_mode=3)
    path = str(tmp_path / "t.pdf"); doc.save(path)
    out = str(tmp_path / "t.epub"); convert(path, out, "T", "A", "en")
    assert "Part One Overview" in read_epub_text(out)
