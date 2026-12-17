"""One synthetic page per layout feature of pdf2epub, each checked in the output."""
import io
import re

import pymupdf
import pytest
from conftest import PARA, read_epub_text
from PIL import Image, ImageDraw

from ebook_toolkit.pdf import convert
from ebook_toolkit.pdf.builder import Builder

W, H = 420, 600
BODY = ("the market is open every day and the traders buy and sell their stocks at the price of the hour while the "
        "reader follows the story of the book from one chapter to the next without any trouble at all ")


def body_lines(n, start=0):
    words = (BODY * 40).split()
    out, cur = [], ""
    for w in words[start:]:
        if len(cur) + len(w) + 1 > 60:
            out.append(cur); cur = w
            if len(out) == n:
                break
        else:
            cur = (cur + " " + w).strip()
    return out


def page(doc, items, head=True, pno=None):
    """items: (x, y, text, size, font, kwargs)"""
    p = doc.new_page(width=W, height=H)
    n = pno if pno is not None else doc.page_count
    if head:
        p.insert_text((60, 28), f"The Feature Book {n + 100}", fontsize=8)
        p.insert_text((205, 588), f"{n + 100}", fontsize=8)
    for it in items:
        x, y, t, size = it[:4]
        font = it[4] if len(it) > 4 else "helv"
        kw = it[5] if len(it) > 5 else {}
        p.insert_text((x, y), t, fontsize=size, fontname=font, **kw)
    return p


def paragraph(x, y, lines, size=11, font="helv", indent_first=True, gap=15):
    out = []
    for k, l in enumerate(lines):
        out.append((x + (14 if indent_first and k == 0 else 0), y + k * gap, l, size, font))
    return out


def png(w=300, h=150):
    img = Image.new("L", (w, h), 255)
    d = ImageDraw.Draw(img)
    for x in range(0, w, 4):
        d.line([(x, h // 2 + (x * 7 % 50) - 25), (x + 4, h // 2 + ((x + 4) * 7 % 50) - 25)], fill=0, width=2)
    b = io.BytesIO(); img.save(b, "PNG"); return b.getvalue()


@pytest.fixture
def features_pdf(tmp_path):
    doc = pymupdf.open()
    L = body_lines(200)
    # 1. headings of 3 levels, bold run-in text, italics, caption
    page(doc, [(60, 80, "Part One", 24, "hebo"), (60, 120, "A Section Title", 15), (60, 150, "A bold subheading", 11, "hebo")]
         + paragraph(60, 175, L[0:6]) + [(60, 270, "Bold start of a sentence", 11, "hebo"), (205, 270, " continues in regular text.", 11)]
         + paragraph(60, 300, L[6:10], font="heit") + [(60, 370, "Figure 1.2 A caption under nothing", 9)]
         + paragraph(60, 400, L[10:14]))
    # 2. lists: separate bullet glyphs, numbered, continuation lines, then a paragraph
    page(doc, [(60, 80, "•", 11, "symb"), (74, 80, "first bullet item that is long enough to wrap onto", 11),
               (74, 95, "a second line of the same bullet item", 11), (60, 115, "•", 11, "symb"), (74, 115, "second bullet", 11),
               (60, 140, "1. numbered item one", 11), (60, 155, "2. numbered item two", 11)] + paragraph(60, 185, L[14:20]))
    # 3. figure in the middle of a sentence, then the sentence continues
    p = page(doc, paragraph(60, 80, L[20:24]) + [(60, 140, "and this sentence goes on below the chart that interrupts", 11)])
    p.insert_image(pymupdf.Rect(60, 150, 360, 300), stream=png())
    p.insert_text((60, 320), "the text of the paragraph, before it finally ends here.", fontsize=11)
    # 4. small-print notes: wrapped note + glossary entries + margin line numbers
    page(doc, paragraph(60, 80, L[24:32]) + [
        (40, 140, "10", 6), (40, 200, "20", 6),
        (60, 470, "1 A long footnote that wraps because it explains a detail of the market and the", 7),
        (60, 479, "traders in more words than fit on one line of the page.", 7),
        (60, 500, "die Krug, der Behälter für das Wasser", 7), (60, 509, "flüssig, nicht fest", 7)])
    # 5. no-indent layout where only a short last line ends a paragraph; compound hyphen; word split w/o hyphen
    page(doc, [(60, 80 + k * 15, l, 11) for k, l in enumerate(L[32:36])] + [(60, 140, "That is the end.", 11)]
         + [(60, 155 + k * 15, l, 11) for k, l in enumerate(L[36:39])]
         + [(60, 200, "the Stop-", 11), (60, 215, "Loss order is a tool of the traders and the market makers.", 11)])
    # 6. page with a vector chart (many drawn paths) and a framed text box (few paths)
    p = page(doc, paragraph(60, 80, L[40:44]))
    for k in range(40):
        p.draw_line((60 + k * 7, 260 - (k * 13 % 60)), (67 + k * 7, 260 - ((k + 1) * 13 % 60)))
    p.draw_rect(pymupdf.Rect(55, 300, 365, 360))
    p.insert_text((60, 320), "A framed box with a lot of real text inside it for the reader.", fontsize=10)
    p.draw_rect(pymupdf.Rect(0, 0, W, H), fill=(0.97, 0.97, 0.97), overlay=False)
    # 7. two columns of tabular numbers (table) and a printed table of contents with roman numerals
    page(doc, [(60, 80 + r * 14, f"{v}", 10) for r in range(5) for v in [f"S{r}"]] +
         [(130 + c * 60, 80 + r * 14, f"{r}.{c}5", 10) for r in range(5) for c in range(3)] + paragraph(60, 180, L[44:48]))
    page(doc, [(60, 80 + k * 16, f"{t} ........................ {p_}", 11) for k, (t, p_) in
               enumerate((("Preface", "vii"), ("One", "1"), ("Two", "17"), ("Three", "33"), ("Four", "51"), ("Index", "77")))])
    doc.set_toc([[1, "Part One", 1], [1, "Lists", 2], [1, "Figures", 3], [1, "End", 6]])
    path = str(tmp_path / "features.pdf")
    doc.save(path)
    return path


def test_features(tmp_path, dict_dir, features_pdf):
    out = str(tmp_path / "f.epub")
    convert(features_pdf, out, "Features", "Tester", "en")
    raw = read_epub_text(out)
    import zipfile
    html = " ".join(zipfile.ZipFile(out).read(n).decode() for n in zipfile.ZipFile(out).namelist() if n.endswith(".xhtml"))
    txt = " ".join(raw.split())
    assert "The Feature Book" not in txt                       # running heads with changing page numbers
    assert re.search(r"<h1>Part One</h1>", html) and "<h2>A Section Title</h2>" in html
    assert "<h3>A bold subheading</h3>" in html
    assert "<i>" in html                                       # italics kept
    assert 'class="cap"' in html                               # caption
    assert 'class="li"' in html and "• first bullet item that is long enough to wrap onto a second line" in txt
    assert "goes on below the chart that interrupts the text of the paragraph" in txt
    assert 'class="note"' in html and "wraps because it explains" in txt
    assert "Stop-Loss" in txt
    assert "That is the end." in txt
    assert " 10 " not in f" {txt} "                            # margin line numbers dropped
    assert "........" not in txt


def test_doc_level_repairs(tmp_path, dict_dir):
    """Broken ligatures, spaced apostrophes/punctuation, words split by stray spaces, unassigned chars."""
    doc = pymupdf.open()
    lines = []
    for k in range(40):
        lines.append(f"the effi cient traffi c and the offi ce and the fi rst fi le and the benefi t of it ' s market ( at {k} ) .")
    for pg in range(4):
        page(doc, [(40, 70 + i * 12, l, 8) for i, l in enumerate(lines[pg * 10:(pg + 1) * 10])])
    path = str(tmp_path / "lig.pdf"); doc.save(path)
    out = str(tmp_path / "lig.epub")
    convert(path, out, "L", "A", "en")
    txt = " ".join(read_epub_text(out).split())
    assert "efficient traffic" in txt and "office" in txt and "first file" in txt and "benefit" in txt
    assert "it's market (at" in txt


def test_scanned_headings_and_notes(tmp_path, dict_dir):
    from conftest import make_scanned_pdf
    pdf = make_scanned_pdf(str(tmp_path / "s.pdf"), pages=2)
    d = pymupdf.open(pdf)
    p = d[0]
    p.insert_text((60, 70), "A Big Scanned Heading", fontsize=20, render_mode=3)
    p.insert_text((60, 520), "1 a small scanned note at the bottom of the page for the reader.", fontsize=7, render_mode=3)
    d.save(str(tmp_path / "s2.pdf"))
    out = str(tmp_path / "s.epub")
    convert(str(tmp_path / "s2.pdf"), out, "S", "A", "en")
    html = " ".join(__import__("zipfile").ZipFile(out).read(n).decode() for n in __import__("zipfile").ZipFile(out).namelist() if n.endswith(".xhtml"))
    assert "A Big Scanned Heading" in html


def test_builder_units(tmp_path, dict_dir):
    doc = pymupdf.open(); doc.new_page()
    b = Builder(doc, "en")
    b.body = 10.0
    L = lambda t, size=10, bold=False: dict(text=t, size=size, bold=bold, bbox=pymupdf.Rect(0, 0, 10, 10))
    assert b.heading_level(L("Big Title", 17)) == 1
    assert b.heading_level(L("Smaller Title", 13)) == 2
    assert b.heading_level(L("Bold Heading", 10, True)) == 3
    assert b.heading_level(L("lowercase start", 17)) == 0           # not a heading
    assert b.heading_level(L("12 ~~ 34", 17)) == 0                  # chart label noise
    assert b.heading_level(L("Ends with comma,", 17)) == 0
    assert b.heading_level(L("Two. Sentences here", 17)) == 0
    assert Builder.head_key("xii Preface") == "preface"
    b.lang = "xx"
    assert b.ocr_text("unchanged text") == "unchanged text"         # no dictionary for this language


def test_page_number_above_printer_slug(tmp_path, dict_dir):
    doc = pymupdf.open()
    L = body_lines(120)
    for k in range(6):
        p = doc.new_page(width=W, height=H)
        for j, l in enumerate(L[k * 20:(k + 1) * 20]):
            p.insert_text((60, 60 + j * 22), l, fontsize=11)
        p.insert_text((205, 535), str(k + 40), fontsize=11)                      # page number at 89 % of the height
        p.insert_text((20, 590), f"Book EP3.indd   {k + 40}", fontsize=5)        # printer's slug below it
        p.insert_text((330, 590), "21/09/2016   17:36", fontsize=5)
    path = str(tmp_path / "slug.pdf"); doc.save(path)
    out = str(tmp_path / "slug.epub")
    convert(path, out, "S", "A", "en")
    txt = " ".join(read_epub_text(out).split())
    assert not re.search(r"\b4[0-5]\b", txt) and "indd" not in txt and "17:36" not in txt


def test_two_page_spreads_are_split(tmp_path, dict_dir):
    doc = pymupdf.open()
    import random
    rnd = random.Random(7)
    words = BODY.split()
    L = [" ".join(rnd.choice(words) for _ in range(10)) for _ in range(96)]
    k = 0
    for s in range(4):
        p = doc.new_page(width=2 * W, height=H)
        for side in (0, 1):
            for j in range(12):
                p.insert_text((60 + side * W, 60 + j * 22), L[k], fontsize=11); k += 1
            p.insert_text((205 + side * W, 560), str(2 * s + side + 10), fontsize=9)
    doc.set_toc([[1, "Start", 1], [1, "Middle", 3]])
    path = str(tmp_path / "spread.pdf"); doc.save(path)
    from ebook_toolkit.pdf.converter import split_spreads
    split = split_spreads(path)
    assert pymupdf.open(split).page_count == 8 and pymupdf.open(split).get_toc()[1][2] == 5
    out = str(tmp_path / "spread.epub")
    convert(path, out, "S", "A", "en")
    txt = " ".join(read_epub_text(out).split())
    assert " ".join(L) in txt                      # left page, then right page, never interleaved


def test_portrait_pdf_is_not_split(tmp_path, features_pdf):
    from ebook_toolkit.pdf.converter import split_spreads
    assert split_spreads(features_pdf) is None


def test_scanned_notes_found_by_gap_and_marker(tmp_path, dict_dir):
    """OCR'd notes barely smaller than the text, numbered '|' or '?', at the foot of a page the sentence runs across."""
    from conftest import PARA, _lines, make_scanned_pdf
    pdf = make_scanned_pdf(str(tmp_path / "s.pdf"), pages=3)
    d = pymupdf.open(pdf)
    for pno in range(3):
        d[pno].insert_text((60, 530), "| Miklos Molnar wrote the first note on this page.", fontsize=10.2, render_mode=3)
        d[pno].insert_text((60, 544), "? Ibidem, p. 81.", fontsize=10.2, render_mode=3)
    d.save(str(tmp_path / "n.pdf"))
    out = str(tmp_path / "n.epub")
    convert(str(tmp_path / "n.pdf"), out, "S", "A", "en")
    import zipfile
    html = " ".join(zipfile.ZipFile(out).read(n).decode() for n in zipfile.ZipFile(out).namelist() if n.endswith(".xhtml"))
    assert html.count('<p class="note">| Miklos Molnar') == 3 and html.count('<p class="note">? Ibidem, p. 81.</p>') == 3
    lines = _lines(PARA * 4)
    txt = " ".join(re.sub(r"<p class=\"note\">.*?</p>", "", html).split())
    assert f"{lines[17]} {lines[18]}" in re.sub(r"<[^>]+>", "", txt)   # the sentence runs on across the page break


def test_bracketed_page_numbers_in_running_heads(tmp_path, dict_dir):
    doc = pymupdf.open()
    L = body_lines(140)
    for k in range(7):
        p = doc.new_page(width=W, height=H)
        num = ["vii", "viii", "ix"][k] if k < 3 else str(k)
        head = f"[{num}] F O R E W O R D" if k % 2 == 0 else f"T H E B O O K [{num}]"
        p.insert_text((60, 58), head, fontsize=8)                       # ends just below the 9 % band
        if k == 4:
            p.insert_text((60, 570), "document that yields help, as shown by Fama and French [1988]", fontsize=11)
        for j, l in enumerate(L[k * 20:(k + 1) * 20]):
            p.insert_text((60, 90 + j * 22), l, fontsize=11)
    path = str(tmp_path / "br.pdf"); doc.save(path)
    out = str(tmp_path / "br.epub")
    convert(path, out, "B", "A", "en")
    txt = " ".join(read_epub_text(out).split())
    assert "F O R E W O R D" not in txt and "T H E B O O K" not in txt and "[" not in txt.replace("[1988]", "")
    assert "Fama and French [1988]" in txt                           # a citation at the foot of a page is text


def test_spread_split_never_cuts_a_line(tmp_path, dict_dir):
    import random

    from ebook_toolkit.pdf.converter import split_spreads
    rnd = random.Random(3)
    words = BODY.split()
    doc = pymupdf.open()
    for s in range(4):
        p = doc.new_page(width=2 * W, height=H)
        for j in range(12):
            if s != 3:   # last spread: left page left blank (chapter opening on the right)
                p.insert_text((60, 60 + j * 22), " ".join(rnd.choice(words) for _ in range(8)), fontsize=11)
            p.insert_text((W + 70, 60 + j * 22), " ".join(rnd.choice(words) for _ in range(7)), fontsize=11)
        p.insert_text((60, 340), "Sixteenth printing in the month of April 2001", fontsize=11)   # runs past the middle
        p.insert_text((W - 1, 380), ";", fontsize=11)                                             # OCR speck on the gutter
    path = str(tmp_path / "wide.pdf"); doc.save(path)
    split = pymupdf.open(split_spreads(path))
    assert split.page_count == 8
    assert "Sixteenth printing in the month of April 2001" in split[0].get_text().replace("\n", " ")
    assert split[6].get_text().strip().startswith("Sixteenth")        # blank left page: only the long line


def test_code_listings_keep_indentation(tmp_path, dict_dir):
    from ebook_toolkit.epub.rebuild import rebuild
    code = ["class Encoder(Module):", None, "  def forward(self, x):", "    x = self.rnn(x)", None, "    return x"]
    doc = pymupdf.open()
    L = body_lines(60)
    for k in range(3):
        p = doc.new_page(width=W, height=H)
        y = 60
        for l in L[k * 12:k * 12 + 8]:
            p.insert_text((60, y), l, fontsize=11); y += 15
        y += 10
        for n, c in enumerate(code, 1):
            p.insert_text((40, y), str(n), fontsize=8, fontname="cour")                  # line-number gutter
            if c:
                p.insert_text((60 + 6 * (len(c) - len(c.lstrip())), y), c.strip(), fontsize=10, fontname="cour")
            y += 14
        y += 10
        for l in L[k * 12 + 8:k * 12 + 12]:
            p.insert_text((60, y), l, fontsize=11); y += 15
    path = str(tmp_path / "code.pdf"); doc.save(path)
    out = str(tmp_path / "code.epub")
    st = convert(path, out, "C", "A", "en")
    assert st["body"] == 11
    import zipfile
    html = "".join(zipfile.ZipFile(out).read(n).decode() for n in zipfile.ZipFile(out).namelist() if n.endswith(".xhtml"))
    listing = "class Encoder(Module):\n\n  def forward(self, x):\n    x = self.rnn(x)\n\n    return x"
    assert html.count(f'<pre class="code">{listing}</pre>') == 3
    rb = str(tmp_path / "code_rb.epub"); rebuild(out, rb)
    html2 = "".join(zipfile.ZipFile(rb).read(n).decode() for n in zipfile.ZipFile(rb).namelist() if n.endswith(".xhtml"))
    assert html2.count(listing) == 3


def test_typewritten_book_is_not_one_code_block(tmp_path, dict_dir):
    doc = pymupdf.open()
    L = body_lines(60)
    for k in range(3):
        p = doc.new_page(width=W, height=H)
        for j, l in enumerate(L[k * 20:(k + 1) * 20]):
            p.insert_text((60, 60 + j * 22), l, fontsize=10, fontname="cour")
    path = str(tmp_path / "tw.pdf"); doc.save(path)
    out = str(tmp_path / "tw.epub")
    convert(path, out, "T", "A", "en")
    import zipfile
    html = "".join(zipfile.ZipFile(out).read(n).decode() for n in zipfile.ZipFile(out).namelist() if n.endswith(".xhtml"))
    assert "<pre" not in html and "<p>" in html


def test_rotated_spreads_are_left_whole(tmp_path):
    from ebook_toolkit.pdf.converter import split_spreads
    doc = pymupdf.open()
    for s in range(4):
        p = doc.new_page(width=H, height=2 * W)        # portrait in the file, shown landscape
        p.set_rotation(270)
        for side in (0, 1):
            for j in range(5):
                p.insert_text((60 + j * 22, 60 + side * W), "words on a rotated page", fontsize=11, rotate=270)
    path = str(tmp_path / "rot.pdf"); doc.save(path)
    out = split_spreads(path)
    assert out is None or pymupdf.open(out).page_count == 4


def test_two_column_index_reads_column_by_column(tmp_path, dict_dir):
    from ebook_toolkit.pdf.extract import order_columns, page_lines
    doc = pymupdf.open()
    p = doc.new_page(width=W, height=H)
    p.insert_text((60, 50), "Index", fontsize=14)
    left = [f"Alpha entry number {chr(97 + k)} see also" for k in range(14)]
    right = [f"Omega entry number {chr(97 + k)} see also" for k in range(14)]
    for k in range(14):
        p.insert_text((40, 90 + k * 14), left[k], fontsize=9)
        p.insert_text((230, 90 + k * 14), right[k], fontsize=9)
    texts = [l["text"] for l in page_lines(p)]
    assert texts == ["Index"] + left + right
    q = doc.new_page(width=W, height=H)                     # one column: order untouched
    for k, l in enumerate(body_lines(20)):
        q.insert_text((60, 60 + k * 15), l, fontsize=11)
    lines = page_lines(q)
    assert order_columns(lines, q.rect) == lines


def test_sidebar_becomes_an_aside_after_the_paragraph(tmp_path, dict_dir):
    import random
    rnd = random.Random(11)
    words = BODY.split()
    L = []
    while len(L) < 60:                                   # main column lines 200-240 pt wide, the sidebar starts at 300
        line = " ".join(rnd.choice(words) for _ in range(12))
        if 200 < pymupdf.get_text_length(line, fontsize=10) < 240:
            L.append(line)
    doc = pymupdf.open()
    k = 0
    for pno in range(2):
        p = doc.new_page(width=W, height=H)
        p.insert_text((150, 50), "33333333", fontsize=11)                        # ornament from a dingbat font
        for j in range(25):
            p.insert_text((40, 80 + j * 18), L[k], fontsize=10); k += 1
        p.insert_text((300, 120), "Guess what?", fontsize=12, fontname="hebo")
        for j, t in enumerate(["The robber barons", "cut costs and prices.", "Free market mergers", "promote efficiency."]):
            y = 140 + j * 14
            if j % 2 == 0:
                p.insert_text((300, y), "l", fontsize=10, fontname="zadb")
                p.insert_text((308, y), " ", fontsize=10)
            p.insert_text((314, y), t, fontsize=10)
    path = str(tmp_path / "side.pdf"); doc.save(path)
    out = str(tmp_path / "side.epub")
    convert(path, out, "S", "A", "en")
    import zipfile
    html = "".join(zipfile.ZipFile(out).read(n).decode() for n in zipfile.ZipFile(out).namelist() if n.endswith(".xhtml"))
    txt = re.sub(r"<div class=\"aside\">.*?</div>", " ", html, flags=re.S)
    assert " ".join(L[20:30]) in " ".join(re.sub(r"<[^>]+>", " ", txt).split())   # main text unbroken across the page
    assert html.count('<div class="aside">') == 2 and "<p>• The robber barons cut costs and prices.</p>" in html
    assert "33333333" not in html


def test_magazine_page_band_then_three_columns(tmp_path):
    from ebook_toolkit.pdf.extract import page_lines
    doc = pymupdf.open()
    p = doc.new_page(width=600, height=800)
    top = [f"Intro line {chr(97 + k)} spans two thirds of the page" for k in range(5)]
    for k, t in enumerate(top):
        p.insert_text((40, 60 + k * 12), t, fontsize=10)
    p.insert_text((420, 120), "Photo caption", fontsize=8)                  # beside the intro, under a photo
    top = top + ["Photo caption"]
    cols = [[f"Column {c} line {chr(97 + k)} text" for k in range(12)] for c in "ABC"]
    for c, col in enumerate(cols):
        for k, t in enumerate(col):
            p.insert_text((40 + c * 185, 160 + k * 12), t, fontsize=9)
    assert [l["text"] for l in page_lines(p)] == top + cols[0] + cols[1] + cols[2]


def test_numeric_table_keeps_row_order(tmp_path):
    from ebook_toolkit.pdf.extract import page_lines
    doc = pymupdf.open()
    p = doc.new_page(width=W, height=H)
    for k in range(14):
        p.insert_text((40, 80 + k * 14), f"{2000 + k}", fontsize=10)
        p.insert_text((250, 80 + k * 14), f"{k * 37 % 101}.{k}", fontsize=10)
    texts = [l["text"] for l in page_lines(p)]
    assert texts[:4] == ["2000", f"{0}.0", "2001", "37.1"]


def test_page_top_continuation_kept_and_lost_prose_reported(tmp_path, dict_dir):
    """A full-width lowercase first line continuing the previous page is body text, not a running head;
    verify reports a prose line dropped as furniture that the EPUB lacks."""
    from ebook_toolkit.qa.verify import verify
    doc = pymupdf.open()
    words = PARA.split()
    for n in range(4):
        p = doc.new_page(width=420, height=600)
        y = 40
        if n == 2:
            p.insert_text((60, y), "generations of readers, with these wonderful books for", fontsize=11); y += 16
        for k in range(20):
            p.insert_text((60, y), " ".join(words[(k * 9) % 60:(k * 9) % 60 + 9]).lower(), fontsize=11); y += 16
        if n == 3:
            p.insert_text((60, 585), "7 Then The Story Went On Alone", fontsize=11)
    pdf = str(tmp_path / "top.pdf"); doc.save(pdf)
    out = str(tmp_path / "top.epub")
    convert(pdf, out, "Top", "Tester", "en")
    txt = " ".join(read_epub_text(out).split())
    assert "generations of readers, with these wonderful books for" in txt
    r = verify(pdf, out)
    assert any("Story Went On" in t for _, t in r["dropped_prose"])
    assert not any("generations" in t for _, t in r["dropped_prose"])


def test_edge_lines_starting_with_i_or_ending_with_a_number_are_prose(tmp_path, dict_dir):
    """'I hope ...', 'Il y a ...' or '... around 4' at a page edge are body lines, not running heads with a folio."""
    doc = pymupdf.open()
    words = PARA.split()
    for n in range(8):
        p = doc.new_page(width=420, height=600)
        p.insert_text((205, 585), str(n + 11), fontsize=8)          # folio: page index + 11
        y = 30 if n == 3 else 60
        if n == 3:
            p.insert_text((60, y), "Il y a une hiérarchie des ratés qui les situe au plus bas", fontsize=11); y += 16
        for k in range(30):
            p.insert_text((60, y), " ".join(words[(k * 9) % 60:(k * 9) % 60 + 9]).lower(), fontsize=11); y += 16
        if n == 5:
            p.insert_text((60, 565), "I hope the inflation of the age of wisdom ended around 4", fontsize=11)
    pdf = str(tmp_path / "edge.pdf"); doc.save(pdf)
    out = str(tmp_path / "edge.epub")
    convert(pdf, out, "Edge", "Tester", "en")
    txt = " ".join(read_epub_text(out).split())
    assert "Il y a une hiérarchie des ratés" in txt and "ended around 4" in txt
    assert " 16 " not in f" {txt} "                                   # the folios themselves are still dropped


def test_edge_line_continued_by_next_line_is_kept(tmp_path, dict_dir):
    """'... crosses above a 100' at a page top, continued by 'day moving average, ...', is prose, not a folio head."""
    doc = pymupdf.open()
    words = PARA.split()
    for n in range(4):
        p = doc.new_page(width=420, height=600)
        y = 30 if n == 2 else 60
        if n == 2:
            p.insert_text((60, y), "the fast average crosses above a 100", fontsize=11); y += 16
            p.insert_text((60, y), "day moving average, and the trade closes", fontsize=11); y += 16
        for k in range(20):
            p.insert_text((60, y), " ".join(words[(k * 9) % 60:(k * 9) % 60 + 9]).lower(), fontsize=11); y += 16
    pdf = str(tmp_path / "cont.pdf"); doc.save(pdf)
    out = str(tmp_path / "cont.epub")
    convert(pdf, out, "Cont", "Tester", "en")
    assert "crosses above a 100 day moving average" in " ".join(read_epub_text(out).split())


def test_headlike():
    from ebook_toolkit.pdf.builder import headlike
    assert headlike("228 PART 5: Title")
    assert headlike("The Feature Book 104") and headlike("12 Chapter Three")
    assert not headlike("speculation. Other publications were listed in Chapter 1")
    assert not headlike("9 Adapted from James Maccaro, “The Early Chartists:")
    assert not headlike("[1] The following declarations about the")
    assert not headlike("Translated into English by Hadding Scott, 2012")



def test_box_below_full_width_prose_is_not_woven_into_it():
    """Full-width prose above a quotation box (line geometry of a scanned page): the short last lines of its
    paragraphs fall left of the gutter, the box lines share heights with the main column beside it. The main
    column must stay in one piece (not 'to pro- / an awful track record, so / liferate')."""
    import pymupdf as pm

    from ebook_toolkit.pdf.extract import order_columns
    def L(x0, x1, y, t):
        return {"bbox": pm.Rect(x0, y, x1, y + 12), "dir": (1, 0), "text": f"{t} some words here", "size": 10}
    top = [L(19, 357, 72, "t0"), L(19, 140, 90, "t1"), L(31, 357, 107, "t2"), L(18, 357, 124, "t3"),
           L(18, 357, 140, "t4"), L(19, 357, 158, "t5"), L(19, 246, 175, "t6"), L(19, 179, 195, "t7"),
           L(31, 357, 212, "t8"), L(18, 357, 229, "t9"), L(18, 357, 245, "t10"), L(18, 236, 264, "t11"),
           L(31, 357, 280, "t12"), L(18, 357, 299, "t13"), L(18, 357, 316, "t14")]
    main = [L(18, 213, 335 + 17 * k, f"m{k}") for k in range(16)]
    box = [L(242, 420, 372 + 17 * k, f"b{k}") for k in range(9)]
    lines = sorted(top + main + box, key=lambda l: l["bbox"].y0)  # raw extraction order: by height
    out = [l["text"] for l in order_columns(lines, pm.Rect(0, 0, 498, 655))]
    assert out[:15] == [l["text"] for l in top]
    i = out.index(main[0]["text"]); assert out[i:i + 16] == [l["text"] for l in main]
