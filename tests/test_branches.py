"""Targeted tests for the less common branches of each module."""
import zipfile

import pymupdf
from conftest import make_epub, make_scanned_pdf, make_text_pdf, png_bytes, read_epub_text

from ebook_toolkit.epub.check import compare
from ebook_toolkit.epub.fix import fix
from ebook_toolkit.epub.reader import spine_text
from ebook_toolkit.epub.repair import reflow
from ebook_toolkit.pdf.extract import _render_chunk, _render_one, merge_baseline, page_lines
from ebook_toolkit.pdf.layout import _is_white, figure_regions, is_underlay, scan_ink_regions
from ebook_toolkit.qa import analyze
from ebook_toolkit.qa import verify as verify_mod

R = pymupdf.Rect


def L(t, r, size=10, sp0=False, sp1=False, dir=(1, 0)):
    return dict(text=t, bbox=R(*r), size=size, bold=False, ital=False, block=1, dir=dir, sp0=sp0, sp1=sp1)


# ------------------------------------------------------------------ check / fix / reader
def test_compare_reports_losses(tmp_path):
    a = make_epub(str(tmp_path / "a.epub"), [("a.xhtml", "<p>one two three four five</p>", "")])
    b = make_epub(str(tmp_path / "b.epub"), [("a.xhtml", "<p>one two four five</p>", "")])
    assert compare(a, b)[2] == 1
    assert compare(a, b, limit=1)[2] == 1


def test_fix_missing_items_and_entities(tmp_path):
    ent = '<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>t</title></head><body><p>a&eacute;b</p></body></html>'
    p = make_epub(str(tmp_path / "f.epub"), [("a.xhtml", ent, "")], files={"style.css": (b"p{}", "text/css")})
    opf = zipfile.ZipFile(p).read("OEBPS/content.opf").decode().replace("<manifest>", '<manifest><item id="gone" href="gone.png" media-type="image/png"/><item href="noid.png"/>')
    z = zipfile.ZipFile(p, "a"); z.writestr("OEBPS/content.opf", opf); z.close()
    ch = fix(p, str(tmp_path / "out.epub"))
    assert any(c.startswith("drop-missing") for c in ch) and any(c.startswith("entities:") for c in ch)


def test_reader_without_opf(tmp_path):
    z = zipfile.ZipFile(tmp_path / "x.epub", "w")
    z.writestr("b.xhtml", "<html><body><p>Bravo</p></body></html>"); z.writestr("a.html", "<html><body><p>Alpha</p></body></html>")
    z.close()
    assert [t for _, t, _ in spine_text(str(tmp_path / "x.epub"))] == ["Alpha", "Bravo"]


# ------------------------------------------------------------------ repair
REPAIR = """
<p>A paragraph with <b>inline</b> markup that is cut in the middle of the sentence and goes</p>
<p>on in the next paragraph with <i>more inline</i> markup until it finally reaches the end.</p>
<p>The market makers and the traders of the stock exchange decided that the price was a fortu-</p>
<p>nate accident for everybody who was involved in the trading of the day and the night.</p>
<p>The traders of the market discussed the price of the stocks with the brokers of the maj</p>
<p>ority of the investors who came to the market every single day of the trading week.</p>
<p>the late Earl of Essex once told the queen</p><p>that her conditions were all as crooked</p><p>as her carcass and it cost him his</p><p>head in the end of the whole affair.</p>
<ul><li><p>in a list item the paragraph is not merged with</p></li></ul><p>the next one at all because it is in a list item.</p>
<table><tr><td><p>cell text that does not end</p></td></tr></table>
<div><p>first in a div that does not end with any punctuation at all here</p><img src="x.png" alt=""/><p>after the image it goes on and on for a while.</p></div>
<pre>code- block</pre>
<p>7</p><p>c12.indd 7</p>
<p>X 1 Ad Title X</p>
<p>The price is 12 THE AD TITLE BOOK of the year and the col ege is open.</p>
"""


def test_repair_branches(tmp_path, dict_dir):
    bad_doc = "<html><body><p>not well formed"
    p = make_epub(str(tmp_path / "r.epub"), [("a.xhtml", REPAIR, ""), ("broken.xhtml", bad_doc, "")], title="The Ad Title Book")
    out, log = str(tmp_path / "o.epub"), str(tmp_path / "o.log")
    st = reflow(p, out, dict_dir, "en", log)
    txt = " ".join(read_epub_text(out).split())
    assert "goes on in the next paragraph" in txt
    assert "fortunate accident" in txt
    assert "majority of the investors" in txt
    assert "told the queen that her conditions were all as crooked as her carcass" in txt   # run of short broken lines
    assert "code- block" in txt                                         # <pre> untouched
    assert "c12.indd" not in txt and " 7 " not in f" {txt} "
    assert "THE AD TITLE BOOK" not in txt and "college" in txt
    assert st["merged"] >= 4


# ------------------------------------------------------------------ analyze
ANALYZE = ("<p>The market and the traders of the stock exchange decided the price of the day for everyone in town.</p>" * 20
           + "<p>ajority of the people know it's a market and don't care.</p>"
           + "<p>The rudimen- tary design was a thebook marketplace of tradingorders and col ege students.</p>"
           + "<p>" + "very long paragraph " * 400 + "</p>"
           + "<p>THE GREAT MARKET BOOK chapter text goes here</p>" * 14)


def test_analyze_branches(tmp_path, dict_dir):
    p = make_epub(str(tmp_path / "an.epub"), [("a.xhtml", ANALYZE, "")])
    analyze.D, analyze.DIC = dict_dir, None
    _, m, rep = analyze.analyse(p)
    for k in ("missing_initial", "hyphen_split", "glued", "lig_loss", "huge_para", "repeated_head"):
        assert m.get(k), k
    assert "random_sample" in rep
    bad = tmp_path / "bad.epub"; bad.write_bytes(b"nope")
    assert "error" in analyze.analyse(str(bad))[1]


# ------------------------------------------------------------------ verify
def test_verify_branches(tmp_path, dict_dir, capsys):
    pdf = make_text_pdf(str(tmp_path / "v.pdf"), pages=2, figure=False, table=False)
    d = pymupdf.open(pdf); d.new_page().insert_text((60, 300), "few words", fontsize=11); d.save(str(tmp_path / "v2.pdf"))
    epub = make_epub(str(tmp_path / "v.epub"), [("ch000.xhtml", "<p>nothing matching at all</p>", ""), ("ch001.xhtml", "<p>x</p>", "")])
    z = zipfile.ZipFile(epub, "a"); z.writestr("OEBPS/ch002.xhtml", "<html><p>broken"); z.close()
    rep = verify_mod.verify(str(tmp_path / "v2.pdf"), epub)
    assert rep["below97"] and rep["xml_errors"]
    verify_mod.main([str(tmp_path / "v2.pdf"), epub])
    assert "below97=" in capsys.readouterr().out


# ------------------------------------------------------------------ extract
def test_extract_branches(tmp_path):
    out = merge_baseline([L("left column with many words here", (10, 10, 150, 20)),
                          L("right column with many words too", (152, 10, 300, 20)),
                          L("ab", (310, 10, 320, 20), sp1=True), L("cd", (320.5, 10, 330, 20)),
                          L("Q", (340, 10, 346, 20)), L("ueen", (346, 10, 370, 20))])
    texts = [l["text"] for l in out]
    assert "left column with many words here" in texts and "ab cd" in texts and "Queen" in texts
    doc = pymupdf.open(); pg = doc.new_page(width=300, height=300)
    pg.insert_text((50, 50), "•", fontname="symb", fontsize=11)           # lone bullet, no text next to it
    pg.insert_text((50, 100), " ", fontsize=11)
    pg.insert_text((50, 150), "text", fontsize=11)
    assert any(l["text"].startswith("•") for l in page_lines(pg))
    doc.save(str(tmp_path / "e.pdf"))
    assert _render_one(doc, 0, (0, 0, 40, 40), (1, 0, 0, 1, 0, 0)) is None     # blank clip
    assert _render_chunk([]) == []
    res = _render_chunk([(str(tmp_path / "e.pdf"), 0, (40, 130, 120, 160), (2, 0, 0, 2, 0, 0))])
    assert res[0][0] == (0, (40, 130, 120, 160))


# ------------------------------------------------------------------ layout
def test_layout_branches(tmp_path):
    doc = pymupdf.open()
    pg = doc.new_page(width=420, height=600)
    lines = [L("some real words of text here for the page", (60, 60 + k * 14, 360, 70 + k * 14), 10) for k in range(30)]
    # page background fill, white fill, tiny drawing, small image, framed text box with few paths
    pg.draw_rect(pg.rect, fill=(0.9, 0.9, 0.9))
    pg.draw_rect(R(10, 10, 30, 30), fill=(1, 1, 1))
    pg.draw_line((5, 5), (5.5, 5.2))
    pg.insert_image(R(380, 20, 390, 30), stream=png_bytes((30, 30)))
    pg.draw_rect(R(55, 55, 365, 120))
    # big image under lots of text: keep only the image part
    pg.insert_image(R(60, 400, 360, 560), stream=png_bytes((300, 160)))
    for k in range(12):
        lines.append(L("text over a picture " * 5, (60, 405 + k * 12, 360, 415 + k * 12)))
    figs = figure_regions(pg, lines)
    assert any(abs(f.y0 - 400) < 2 for f in figs)
    assert _is_white((1, 1, 1)) and not _is_white(None)
    assert not is_underlay(R(0, 0, 10, 10), lines, 420 * 600)
    assert is_underlay(R(50, 50, 370, 600), lines, 420 * 600 * 2)
    # scanned page: ink outside prose and clip union of two scan images
    spdf = make_scanned_pdf(str(tmp_path / "s.pdf"), pages=2)
    sd = pymupdf.open(spdf)
    ink = scan_ink_regions(sd[1], [], clips=(R(0, 0, 210, 600), R(210, 0, 420, 600)))
    assert ink
