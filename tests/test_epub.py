import json
import shutil
import zipfile

import pytest
from conftest import make_epub, png_bytes, read_epub_text
from lxml import etree

from ebook_toolkit.epub import check as check_mod
from ebook_toolkit.epub import fix as fix_mod
from ebook_toolkit.epub import rebuild as rebuild_mod
from ebook_toolkit.epub import repair as repair_mod
from ebook_toolkit.epub.check import check, compare, epubcheck
from ebook_toolkit.epub.fix import fix
from ebook_toolkit.epub.reader import spine_text
from ebook_toolkit.epub.rebuild import rebuild
from ebook_toolkit.epub.repair import reflow

HAS_EPUBCHECK = shutil.which("epubcheck") is not None

MESSY_BODY = """
<h1 id="c1">Chapter&nbsp;One</h1>
<p id="1bad id" class="calibre_1 x-1 9bad">The first paragraph with a <a href="#c1">link</a>, an
<a href="http://example.com/a path/with spaces">external link</a>, a broken
<a href="missing.xhtml#nowhere">dead link</a> and <font color="red">old markup</font>.</p>
<center>Centered text</center>
<p>A paragraph <div>with a block inside</div> that HTML forbids.</p>
<ul>stray text<li value="3">item one</li><p>not an item</p></ul>
<ol start="x"><li value="2">numbered</li></ol>
<dl><dd>definition without term</dd></dl>
<table border="1"><tr><td colspan="x">cell</td><p>junk</p></tr></table>
<table><caption>empty table</caption></table>
<span><p>block in inline</p></span>
<img src="images/pic.png"/><img src="images/missing.png" alt="x"/>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><image xlink:href="images/pic.png"/></svg>
<p lang="not a lang" dir="sideways" style="color:red">Styled paragraph.</p>
<hr>text in hr</hr>
<blockquote>Quoted text directly in blockquote.</blockquote>
<a href="#c1"><a href="#c1">nested link</a></a>
<!-- a comment that readers never see -->
<script>alert(1)</script><p>Last <span>words</span> here.</p>
"""

CSS = b"""
@import url("other.css");
@font-face { font-family: X; src: url("fonts/x.ttf"); }
@media screen { p { margin: 0 } .bad { color: = red } }
p { text-indent: 1em; direction: rtl; -webkit-hyphens: auto; background: url("images/pic.png") }
.calibre_1 { font-weight: bold }
h1 >> p { color: red }
.x { color: expression(alert(1)) }
"""


@pytest.fixture
def messy_epub(tmp_path):
    return make_epub(str(tmp_path / "messy.epub"), [
        ("text/ch 1.xhtml", MESSY_BODY, '<link rel="stylesheet" href="../style.css"/><style>p{color:blue}</style>'),
        ("text/ch2.xhtml", "<p>Second chapter text body.</p><p>More words in chapter two.</p>", ""),
    ], files={"text/images/pic.png": (png_bytes(), "image/png"), "style.css": (CSS, "text/css"),
              "fonts/x.ttf": (b"\0\1\0\0fake font", "font/ttf")})


def test_rebuild_messy_is_valid_and_keeps_text(tmp_path, messy_epub):
    out = str(tmp_path / "out.epub")
    st = rebuild(messy_epub, out)
    assert st["docs"] == 2 and st["images"] == 1
    z = zipfile.ZipFile(out)
    assert z.namelist()[0] == "mimetype"
    for n in z.namelist():
        if n.endswith(".xhtml"):
            etree.fromstring(z.read(n))  # every document well-formed
    txt = " ".join(read_epub_text(out).split())
    for w in ("The first paragraph", "Centered text", "item one", "definition without term", "cell",
              "Quoted text", "nested link", "Last words here", "Second chapter"):
        assert w in txt, w
    assert "alert(1)" not in txt
    css = z.read("OEBPS/styles/c0001.css").decode()
    assert "direction" not in css and "expression" not in css and "-webkit" not in css and ">>" not in css
    rep = compare(messy_epub, out)
    assert rep[2] == 0


@pytest.mark.skipif(not HAS_EPUBCHECK, reason="epubcheck not installed")
def test_rebuild_passes_epubcheck(tmp_path, messy_epub):
    rep = check(messy_epub, str(tmp_path / "out.epub"))
    assert rep["errors"] == [] and rep["warnings"] == [] and rep["perfect"], rep


def test_rebuild_with_meta_cover_and_kobo_quirks(tmp_path):
    kobo = ('<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>K</title>'
            '<script src="js/book.js"/></head><body><div><p>Kobo text survives the self-closing script.</p></div></body></html>')
    src = make_epub(str(tmp_path / "k.epub"), [("k.xhtml", kobo, "")], nav=False,
                    opf_extra="", files={"META-INF/encryption.xml": (b'<encryption><x URI="OEBPS/fonts/a.ttf"/></encryption>', "application/xml")})
    cover = tmp_path / "cover.jpg"
    from PIL import Image
    Image.new("RGB", (60, 80), "white").save(cover)
    meta = {"title": "Kobo Book", "authors": ["A", "B"], "language": "fr", "uuid": "1234", "cover": str(cover)}
    out = str(tmp_path / "k_out.epub")
    rebuild(src, out, meta)
    z = zipfile.ZipFile(out)
    assert "OEBPS/images/cover.jpg" in z.namelist()
    assert "Kobo text survives" in read_epub_text(out)
    opf = z.read("OEBPS/content.opf").decode()
    assert "Kobo Book" in opf and 'xml:lang="fr"' in opf and opf.count("<dc:creator") == 2


def test_rebuild_dedupes_spine_and_reorders_toc(tmp_path):
    src = make_epub(str(tmp_path / "d.epub"), [("a.xhtml", "<p>Alpha</p>", ""), ("b.xhtml", "<p>Beta</p>", "")], spine_dupes=True)
    out = str(tmp_path / "d_out.epub")
    rebuild(src, out)
    assert read_epub_text(out).count("Alpha") == 1


def test_rebuild_cli(tmp_path, messy_epub, capsys):
    rebuild_mod.main([messy_epub, str(tmp_path / "c.epub")])
    assert '"docs": 2' in capsys.readouterr().out


def test_check_cli_and_json(tmp_path, messy_epub, capsys):
    code = check_mod.main([messy_epub, str(tmp_path / "c.epub"), "--json", str(tmp_path / "r.json")])
    rep = json.load(open(tmp_path / "r.json"))
    assert rep["words_lost"] == 0
    assert code in (0, 1)


def test_check_reports_rebuild_errors(tmp_path):
    bad = tmp_path / "bad.epub"; bad.write_bytes(b"not a zip")
    rep = check(str(bad), str(tmp_path / "x.epub"))
    assert "error" in rep


def test_compare_large_and_epubcheck_missing(tmp_path, messy_epub, monkeypatch):
    out = str(tmp_path / "o.epub"); rebuild(messy_epub, out)
    assert compare(messy_epub, out, limit=1)[2] == 0
    monkeypatch.setattr(shutil, "which", lambda name: None)
    assert epubcheck(out) is None
    rep = check(messy_epub, str(tmp_path / "o2.epub"))
    assert rep["epubcheck"] == "not installed" and rep["perfect"]


def test_fix_structural(tmp_path):
    broken = '<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>t</title></head><body><p>a&nbsp;b<p>unclosed &amp; & bare</body></html>'
    src = make_epub(str(tmp_path / "b.epub"), [("a.xhtml", broken, "")], mimetype_first=False,
                    files={"img.bin": (png_bytes(), "image/jpeg")})
    out = str(tmp_path / "f.epub")
    changes = fix(src, out)
    assert "mimetype" in changes and any(c.startswith("image:") for c in changes)
    z = zipfile.ZipFile(out)
    assert z.namelist()[0] == "mimetype"
    etree.fromstring(z.read("OEBPS/a.xhtml"))


def test_fix_cli(tmp_path, capsys):
    src = make_epub(str(tmp_path / "ok.epub"), [("a.xhtml", "<p>fine</p>", "")])
    fix_mod.main([src, str(tmp_path / "ok2.epub")])
    assert capsys.readouterr().out.startswith("0")


def test_reader_spine_order(tmp_path):
    src = make_epub(str(tmp_path / "r.epub"), [("b.xhtml", "<p>First in spine</p>", ""), ("a.xhtml", "<p>Second</p>", "")])
    texts = [t for _, t, _ in spine_text(src)]
    assert texts.index("First in spine") < texts.index("Second")


DAMAGED = """
<p>48 Laws of Power</p>
<p>The longer the days of rain, the more the sun is craved by the people of the city. But too many</p>
<p>appearances will cause your value to drop and you will be forgotten by everyone in the end.</p>
<p>It was a rudimen- tary design that every reader in the college would immediately recognise and</p>
<p>understand at once when reading this long paragraph of text about the market and the stocks.</p>
<p>He withdrew his savings and took the money out in $5 bil s for the col ege students.</p>
<p>T R A D E L I K E A W I Z A R D</p>
<p>T R A D E L I K E A W I Z A R D</p>
<p>T R A D E L I K E A W I Z A R D</p>
<p>c12.indd 5 1/29/10 8:19:42 AM</p>
<p>The last paragraph ends cleanly. c12.indd 6 1/29/10 8:19:42 AM</p>
<p>prices, 12–14</p>
<p>see also markets</p>
<p>a short</p>
<p>verse line</p>
""" + "<p>48 Laws of Power</p>" * 16


def test_repair_reflow(tmp_path, dict_dir):
    src = make_epub(str(tmp_path / "dam.epub"), [("a.xhtml", DAMAGED, "")], title="The 48 Laws of Power")
    out, log = str(tmp_path / "rep.epub"), str(tmp_path / "rep.log")
    st = reflow(src, out, dict_dir, "en", log)
    assert st["merged"] >= 2 and st["dropped"] >= 3
    txt = " ".join(read_epub_text(out).split())
    assert "too many appearances" in txt
    assert "rudimentary design" in txt
    assert "bills" in txt and "college" in txt
    assert "T R A D E" not in txt and ".indd" not in txt
    assert "The last paragraph ends cleanly." in txt
    assert "48 Laws of Power" not in txt
    assert "MERGE" in open(log).read()


def test_repair_cli(tmp_path, dict_dir, capsys):
    src = make_epub(str(tmp_path / "dam.epub"), [("a.xhtml", DAMAGED, "")])
    repair_mod.main([src, str(tmp_path / "o.epub"), "--dict", dict_dir, "--lang", "en"])
    assert "merged=" in capsys.readouterr().out
