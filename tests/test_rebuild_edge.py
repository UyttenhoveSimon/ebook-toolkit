"""Edge cases met in real-world EPUBs: every one must give a valid, text-preserving rebuild."""
import io
import shutil
import zipfile

import pytest
from conftest import make_epub, png_bytes, read_epub_text
from lxml import etree
from PIL import Image

from ebook_toolkit.epub.check import compare
from ebook_toolkit.epub.rebuild import rebuild, valid_selector


def img(fmt, mode="RGB"):
    buf = io.BytesIO(); Image.new(mode, (20, 20), "white").save(buf, fmt); return buf.getvalue()


SVG_OK = b'<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="black"/></svg>'
SVG_BAD = b'<svg xmlns="http://www.w3.org/2000/svg"><rect></svg'

ZOO_CSS = b"""
@font-face { font-family: A; src: url("../fonts/a.ttf") format("truetype"); font-weight: bold }
@font-face { font-family: B; src: url("../fonts/missing.ttf") }
@font-face { font-family: C; src: url("../fonts/enc.ttf") }
@font-face { font-family: D; src: url("../fonts/a.woff2"); }
@media print { }
@page { margin: 0 }
p { background-image: url("../images/missing.png"); color: red !important }
h2 { }
. { color: red }
div:: { color: red }
a[href { color: red }
"""

DOC1 = """
<h2 id="dup">Title <span id="dup">dup id</span></h2>
<p id="9start" xml:lang="fr">Paragraph with <a href="mailto:me@example.com">mail</a>, <a href="ftp://ftp.example.com/x">ftp</a>,
<a href="http://bad host.example/">bad host</a>, <a href="https://">no host</a>, <a href="doc2.xhtml#target">cross link</a>,
<a href="doc2.xhtml#nope">missing fragment</a>, <a href="#dup">self link</a>, <a href="../outside.xhtml">outside</a>.</p>
<p><img src="../images/a.jpg" width="50%" height="20"/><img src="../images/b.gif"/><img src="../images/c.bmp"/>
<img src="../images/corrupt.png"/><img src="../images/ok.svg"/><img src="../images/bad.svg"/><img src="http://x/y.png"/>
<img src="../images/enc.png"/><img src="../images/notimage.txt"/></p>
<ol reversed="" start="2"><li value="x">li bad value</li><li>two</li></ol>
<div value="3">div with value</div>
<table><tr><td rowspan="z">r</td><th colspan="2">h</th></tr><tbody>text in tbody<p>block in tbody</p></tbody><thead></thead></table>
<tr><td>orphan row</td></tr>
<td>orphan cell</td>
<caption>orphan caption</caption>
<li>orphan item</li>
<dt>orphan term</dt>
<dl><dt>term</dt><dd>def</dd>text in dl<p>block in dl</p></dl>
<ul><li>a</li>tail text in ul</ul>
<ul></ul>
<p><b><div>block in bold</div></b><a href="#dup"><div>block in link in p</div></a></p>
<div><a href="#dup"><div>block in link in div</div></a></div>
<h3><p>p in heading</p></h3>
<marquee>Moving text</marquee> <iframe>frame text</iframe> <object>obj</object> <form><input/>form text</form>
<math><mi>x</mi></math><unknowntag>unknown text</unknowntag>
<svg xmlns="http://www.w3.org/2000/svg"><text>svg text no image</text></svg>
<?pi processing?>
"""

DOC2 = """<p id="target">Target paragraph in document two.</p><img src="../images/a.jpg"/>"""


@pytest.fixture
def zoo(tmp_path):
    enc = b'<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><EncryptedData><CipherData><CipherReference URI="OEBPS/fonts/enc.ttf"/></CipherData></EncryptedData><EncryptedData><CipherData><CipherReference URI="OEBPS/images/enc.png"/></CipherData></EncryptedData></encryption>'
    p = make_epub(str(tmp_path / "zoo.epub"), [
        ("text/doc1.xhtml", DOC1, '<link rel="stylesheet" href="../css/zoo.css"/><link rel="stylesheet" href="../css/none.css"/>'),
        ("text/doc2.xhtml", DOC2, ""),
    ], files={
        "images/a.jpg": (img("JPEG"), "image/jpeg"), "images/b.gif": (img("GIF", "P"), "image/gif"),
        "images/c.bmp": (img("BMP"), "image/bmp"), "images/corrupt.png": (b"\x89PNG\r\n\x1a\nbroken", "image/png"),
        "images/ok.svg": (SVG_OK, "image/svg+xml"), "images/bad.svg": (SVG_BAD, "image/svg+xml"),
        "images/enc.png": (png_bytes(), "image/png"), "images/notimage.txt": (b"hello", "image/png"),
        "css/zoo.css": (ZOO_CSS, "text/css"), "fonts/a.ttf": (b"\0\1\0\0ttf", "font/ttf"),
        "fonts/a.woff2": (b"wOF2", "font/woff2"), "fonts/enc.ttf": (b"\0\1\0\0enc", "font/ttf"),
    })
    z = zipfile.ZipFile(p, "a"); z.writestr("META-INF/encryption.xml", enc); z.close()
    return p


def test_zoo_rebuild(tmp_path, zoo):
    out = str(tmp_path / "out.epub")
    rebuild(zoo, out, {"title": "Zoo", "authors": ["Z"], "language": "en", "cover": str(tmp_path / "nope.jpg")})
    z = zipfile.ZipFile(out)
    for n in z.namelist():
        if n.endswith((".xhtml", ".opf", ".ncx")):
            etree.fromstring(z.read(n), etree.XMLParser(huge_tree=True))
    names = z.namelist()
    assert not any("enc" in n for n in names)             # encrypted resources dropped, not copied garbled
    assert any(n.endswith(".png") for n in names) and any(n.endswith(".jpg") for n in names)
    txt = " ".join(read_epub_text(out).split())
    for w in ("orphan row", "orphan cell", "orphan item", "orphan term", "term def", "tail text in ul", "block in dl",
              "block in bold", "p in heading", "Moving text", "unknown text", "Target paragraph", "form text",
              "text in tbody", "block in tbody", "svg text no image"):
        assert w in txt, w
    assert compare(zoo, out)[2] == 0
    css = z.read([n for n in names if n.endswith(".css")][0]).decode()
    assert "font-face" in css and "missing.ttf" not in css and "@page" not in css and "!important" in css
    doc1 = z.read("OEBPS/text/x0001.xhtml").decode()
    assert 'href="x0002.xhtml#target"' in doc1 and "#nope" not in doc1 and "mailto:" in doc1
    assert 'id="dup_2"' in doc1 and 'id="id_9start"' in doc1


@pytest.mark.skipif(shutil.which("epubcheck") is None, reason="epubcheck not installed")
def test_zoo_epubcheck_clean(tmp_path, zoo):
    from ebook_toolkit.epub.check import epubcheck
    out = str(tmp_path / "out.epub")
    rebuild(zoo, out)
    errors, warnings = epubcheck(out)
    assert errors == [] and warnings == [], (errors, warnings)


def test_minimal_epubs(tmp_path):
    # no container, no itemrefs, html extension, no title/creator/language, no nav/ncx, empty body
    z = zipfile.ZipFile(tmp_path / "min.epub", "w")
    z.writestr("content.opf", '<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest/><spine/></package>')
    z.writestr("b.html", "<html><body><p>Only an html file.</p></body></html>")
    z.writestr("a.htm", "<html><head><title>T</title></head></html>")
    z.close()
    out = str(tmp_path / "min_out.epub")
    rebuild(str(tmp_path / "min.epub"), out)
    assert "Only an html file." in read_epub_text(out)
    opf = zipfile.ZipFile(out).read("OEBPS/content.opf").decode()
    assert "<dc:title>min</dc:title>" in opf and "Unknown" in opf


def test_toc_from_ncx_and_headings(tmp_path):
    # nav without toc entries -> ncx; then neither -> headings
    p = make_epub(str(tmp_path / "n.epub"), [("a.xhtml", "<h1>Head A</h1><p id='x'>a</p>", ""), ("b.xhtml", "<h2>Head B</h2>", "")], nav=False)
    out = str(tmp_path / "n_out.epub"); rebuild(p, out)
    assert "Part 0" in zipfile.ZipFile(out).read("OEBPS/nav.xhtml").decode()
    p2 = make_epub(str(tmp_path / "h.epub"), [("a.xhtml", "<h1>Head A</h1>", ""), ("b.xhtml", "<p>no heading</p>", "")], nav=False, ncx=False)
    out2 = str(tmp_path / "h_out.epub"); rebuild(p2, out2)
    nav = zipfile.ZipFile(out2).read("OEBPS/nav.xhtml").decode()
    assert "Head A" in nav
    p3 = make_epub(str(tmp_path / "e.epub"), [("a.xhtml", "<p>x</p>", "")], nav=False, ncx=False, title="")
    out3 = str(tmp_path / "e_out.epub"); rebuild(p3, out3, {"title": "Fallback"})
    assert "Fallback" in zipfile.ZipFile(out3).read("OEBPS/nav.xhtml").decode()


def test_nested_toc_depths(tmp_path):
    nav = ('<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>'
           '<nav epub:type="toc"><ol><li><a href="a.xhtml">A</a><ol><li><a href="a.xhtml#s1">A.1</a><ol><li><a href="a.xhtml#s2">A.1.1</a></li></ol></li></ol></li>'
           '<li><a href="b.xhtml">B</a></li><li><a href="b.xhtml">B</a></li><li><a href="a.xhtml">back to A</a></li></ol></nav></body></html>')
    p = make_epub(str(tmp_path / "t.epub"), [("a.xhtml", "<h1 id='s1'>A</h1><p id='s2'>x</p>", ""), ("b.xhtml", "<p>b</p>", "")], nav=False)
    z = zipfile.ZipFile(p, "a"); z.writestr("OEBPS/nav.xhtml", nav); z.close()
    opf = zipfile.ZipFile(p).read("OEBPS/content.opf").decode().replace("<manifest>", '<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>')
    z = zipfile.ZipFile(p, "a"); z.writestr("OEBPS/content.opf", opf); z.close()
    out = str(tmp_path / "t_out.epub"); rebuild(p, out)
    n = zipfile.ZipFile(out).read("OEBPS/nav.xhtml").decode()
    assert n.count("<ol>") >= 1 and "A.1" in n


@pytest.mark.parametrize("sel,ok", [("p", True), ("div > p + span ~ a", True), ("a[href]", True), ("p:first-child", True),
                                    ("", False), ("h1 >> p", False), ("> p", False), ("p >", False), ("a[href", False),
                                    ("a(", False), (". x", False), ("p::", False), ("p {x}", False), ("p;", False)])
def test_valid_selector(sel, ok):
    assert valid_selector(sel) is ok


def test_empty_block_inside_inline_keeps_words_together(tmp_path):
    body = '<p><span><span>L</span></span><span>ES<p class="x"/> PRECEDENTS</span></p><p><b>A<div></div>B</b></p>'
    p = make_epub(str(tmp_path / "s.epub"), [("a.xhtml", body, "")])
    out = str(tmp_path / "s_out.epub")
    rebuild(p, out)
    assert compare(p, out)[2] == 0
    h = zipfile.ZipFile(out).read("OEBPS/text/x0001.xhtml").decode()
    assert "<div" not in h and "<br/>" in h


def test_font_referenced_twice_is_kept_once(tmp_path):
    css = b'@font-face { font-family: A; src: url("../fonts/a.ttf") }\n@font-face { font-family: A; font-weight: bold; src: url("../fonts/a.ttf") }'
    p = make_epub(str(tmp_path / "f.epub"), [("text/a.xhtml", "<p>x</p>", '<link rel="stylesheet" href="../css/s.css"/>')],
                  files={"css/s.css": (css, "text/css"), "fonts/a.ttf": (b"\0\1\0\0ttf", "font/ttf")})
    out = str(tmp_path / "f_out.epub")
    rebuild(p, out)
    z = zipfile.ZipFile(out)
    fonts = [n for n in z.namelist() if "/fonts/" in n]
    css_out = z.read([n for n in z.namelist() if n.endswith(".css")][0]).decode()
    assert len(fonts) == 1 and css_out.count(fonts[0].rsplit("/", 1)[1]) == 2
