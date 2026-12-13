import re
import zipfile

import pymupdf
from conftest import make_scanned_pdf, make_text_pdf, read_epub_text

from ebook_toolkit.pdf import convert
from ebook_toolkit.pdf import converter as convert_mod
from ebook_toolkit.pdf.builder import Builder
from ebook_toolkit.pdf.extract import _strip_leader, merge_baseline, merge_dropcaps, norm_key, page_lines
from ebook_toolkit.pdf.layout import merge_rects, table_regions
from ebook_toolkit.pdf.text import wordy
from ebook_toolkit.qa.verify import format_report, verify


def text_of(epub):
    return " ".join(read_epub_text(epub).split())


def test_convert_text_book(tmp_path, dict_dir):
    pdf = make_text_pdf(str(tmp_path / "b.pdf"))
    st = convert(pdf, str(tmp_path / "b.epub"), "A Tale", "Anon", "en")
    assert st["chapters"] >= 1 and st["images"] >= 1
    txt = text_of(str(tmp_path / "b.epub"))
    assert "A TALE OF TESTING" not in txt                  # running head (number left and right) removed
    assert "season of Darkness" in txt
    assert not re.search(r"\b\w{2,4}- \w", txt)            # hyphenation across lines/pages repaired
    assert "In the beginning" in txt                        # drop cap rejoined
    assert "....." not in txt                               # printed TOC leaders stripped
    assert "small note about hope" in txt                   # footnotes kept
    z = zipfile.ZipFile(tmp_path / "b.epub")
    assert z.namelist()[0] == "mimetype"
    assert any(n.startswith("OEBPS/images/img") for n in z.namelist())


def test_verify_report(tmp_path, dict_dir):
    pdf = make_text_pdf(str(tmp_path / "b.pdf"))
    convert(pdf, str(tmp_path / "b.epub"), "A Tale", "Anon", "en")
    rep = verify(pdf, str(tmp_path / "b.epub"))
    assert rep["pages_checked"] >= 3 and rep["below97"] == [] and rep["xml_errors"] == []
    out = format_report(rep)
    assert "pages_checked=" in out and "below97=0" in out


def test_scanned_book_and_ocr_fix(tmp_path, dict_dir):
    pdf = make_scanned_pdf(str(tmp_path / "s.pdf"))
    doc = pymupdf.open(pdf)
    b = Builder(doc, "en"); b.analyse()
    assert b.scanned_doc
    assert b.ocr_text("the seasou of Light") == "the season of Light"   # OCR confusion (u/n) fixed
    convert(pdf, str(tmp_path / "s.epub"), "Scan", "Anon", "en")
    txt = text_of(str(tmp_path / "s.epub"))
    assert "best of times" in txt and "seasou" not in txt


def test_parallel_extraction_matches_serial(tmp_path, dict_dir, monkeypatch):
    pdf = make_text_pdf(str(tmp_path / "big.pdf"), pages=44, figure=True)
    monkeypatch.setenv("EBOOK_TOOLKIT_JOBS", "1")
    convert(pdf, str(tmp_path / "serial.epub"), "T", "A", "en")
    monkeypatch.setenv("EBOOK_TOOLKIT_JOBS", "2")
    convert(pdf, str(tmp_path / "par.epub"), "T", "A", "en")
    a, b = zipfile.ZipFile(tmp_path / "serial.epub"), zipfile.ZipFile(tmp_path / "par.epub")
    for n in a.namelist():
        if n != "OEBPS/content.opf":
            assert a.read(n) == b.read(n), n


def test_rotated_table_becomes_image(tmp_path, dict_dir):
    pdf = make_text_pdf(str(tmp_path / "r.pdf"), rotated=True)
    st = convert(pdf, str(tmp_path / "r.epub"), "T", "A", "en")
    assert st["images"] >= 2
    assert "cell 00" not in text_of(str(tmp_path / "r.epub"))


def test_helpers():
    assert norm_key(" Page 12 ") == "page #"
    assert _strip_leader("Introduction ........ 12") == "Introduction"
    assert _strip_leader("No leader here 12") == "No leader here 12"
    assert wordy("This is a real sentence") and not wordy("12 ~~ 34 |") and not wordy("")
    rs = merge_rects([pymupdf.Rect(0, 0, 10, 10), pymupdf.Rect(12, 0, 20, 10), pymupdf.Rect(100, 100, 110, 110)])
    assert len(rs) == 2
    R = pymupdf.Rect
    L = lambda t, r, size=10: dict(text=t, bbox=R(*r), size=size, bold=False, ital=False, block=1, dir=(1, 0), sp0=False, sp1=False)
    merged = merge_baseline([L("our", (10, 10, 30, 20)), L("the", (32, 10, 45, 20)), L("far away column text here", (200, 10, 400, 20))])
    assert [m["text"] for m in merged] == ["our the", "far away column text here"]
    dc = merge_dropcaps([L("I", (10, 10, 30, 50), 32), L("n the start", (34, 12, 200, 22)), L("next line", (34, 26, 200, 36)),
                         L("more", (34, 40, 200, 50)), L("x", (10, 60, 20, 70))])
    assert dc[0]["text"] == "In the start"
    rows = [L(v, (10 + c * 60, 10 + r * 14, 40 + c * 60, 20 + r * 14)) for r in range(4) for c, v in enumerate(("a1", "1.0", "2.0"))]
    assert table_regions(rows)


def test_page_lines_bullets_and_toc(tmp_path):
    pdf = make_text_pdf(str(tmp_path / "t.pdf"))
    d = pymupdf.open(pdf)
    texts = [l["text"] for l in page_lines(d[3])]
    assert any(t.startswith("• first point") for t in texts)
    assert any(l.get("toc") for l in page_lines(d[1]))


def test_convert_cli(tmp_path, dict_dir, capsys):
    pdf = make_text_pdf(str(tmp_path / "c.pdf"), pages=2, figure=False, table=False)
    convert_mod.main([pdf, str(tmp_path / "c.epub"), "--title", "T", "--author", "A", "--lang", "en"])
    assert capsys.readouterr().out.startswith("ok chapters=")


def test_no_outline_falls_back_to_chunks(tmp_path, dict_dir):
    pdf = make_text_pdf(str(tmp_path / "n.pdf"), pages=3)
    d = pymupdf.open(pdf); d.set_toc([]); d.save(str(tmp_path / "n2.pdf"))
    st = convert(str(tmp_path / "n2.pdf"), str(tmp_path / "n.epub"), "T", "A", "fr")
    assert st["chapters"] == 1
