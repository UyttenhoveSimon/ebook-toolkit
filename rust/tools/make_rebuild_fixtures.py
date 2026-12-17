"""Write the EPUBs of tests/test_rebuild_edge.py (and a few more from the Python suite) to a directory, so the
Rust tests can use them and tools/compare_rebuild.py can compare both versions on them.
usage: make_rebuild_fixtures.py OUTDIR"""
import os, sys, zipfile
from pathlib import Path

TESTS = Path(__file__).resolve().parents[2] / "tests"
sys.path.insert(0, str(TESTS))
import conftest  # noqa: E402
import test_rebuild_edge as t  # noqa: E402

out = Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)


# zoo (the fixture function body)
enc = b'<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><EncryptedData><CipherData><CipherReference URI="OEBPS/fonts/enc.ttf"/></CipherData></EncryptedData><EncryptedData><CipherData><CipherReference URI="OEBPS/images/enc.png"/></CipherData></EncryptedData></encryption>'
p = conftest.make_epub(str(out / "zoo.epub"), [
    ("text/doc1.xhtml", t.DOC1, '<link rel="stylesheet" href="../css/zoo.css"/><link rel="stylesheet" href="../css/none.css"/>'),
    ("text/doc2.xhtml", t.DOC2, ""),
], files={
    "images/a.jpg": (t.img("JPEG"), "image/jpeg"), "images/b.gif": (t.img("GIF", "P"), "image/gif"),
    "images/c.bmp": (t.img("BMP"), "image/bmp"), "images/corrupt.png": (b"\x89PNG\r\n\x1a\nbroken", "image/png"),
    "images/ok.svg": (t.SVG_OK, "image/svg+xml"), "images/bad.svg": (t.SVG_BAD, "image/svg+xml"),
    "images/enc.png": (conftest.png_bytes(), "image/png"), "images/notimage.txt": (b"hello", "image/png"),
    "css/zoo.css": (t.ZOO_CSS, "text/css"), "fonts/a.ttf": (b"\0\1\0\0ttf", "font/ttf"),
    "fonts/a.woff2": (b"wOF2", "font/woff2"), "fonts/enc.ttf": (b"\0\1\0\0enc", "font/ttf"),
})
z = zipfile.ZipFile(p, "a"); z.writestr("META-INF/encryption.xml", enc); z.close()

z = zipfile.ZipFile(out / "min.epub", "w")
z.writestr("content.opf", '<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest/><spine/></package>')
z.writestr("b.html", "<html><body><p>Only an html file.</p></body></html>")
z.writestr("a.htm", "<html><head><title>T</title></head></html>")
z.close()

conftest.make_epub(str(out / "ncx.epub"), [("a.xhtml", "<h1>Head A</h1><p id='x'>a</p>", ""), ("b.xhtml", "<h2>Head B</h2>", "")], nav=False)
conftest.make_epub(str(out / "headings.epub"), [("a.xhtml", "<h1>Head A</h1>", ""), ("b.xhtml", "<p>no heading</p>", "")], nav=False, ncx=False)
conftest.make_epub(str(out / "notitle.epub"), [("a.xhtml", "<p>x</p>", "")], nav=False, ncx=False, title="")

nav = ('<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>'
       '<nav epub:type="toc"><ol><li><a href="a.xhtml">A</a><ol><li><a href="a.xhtml#s1">A.1</a><ol><li><a href="a.xhtml#s2">A.1.1</a></li></ol></li></ol></li>'
       '<li><a href="b.xhtml">B</a></li><li><a href="b.xhtml">B</a></li><li><a href="a.xhtml">back to A</a></li></ol></nav></body></html>')
p = conftest.make_epub(str(out / "nested_toc.epub"), [("a.xhtml", "<h1 id='s1'>A</h1><p id='s2'>x</p>", ""), ("b.xhtml", "<p>b</p>", "")], nav=False)
z = zipfile.ZipFile(p, "a"); z.writestr("OEBPS/nav.xhtml", nav); z.close()
opf = zipfile.ZipFile(p).read("OEBPS/content.opf").decode().replace("<manifest>", '<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>')
z = zipfile.ZipFile(p, "a"); z.writestr("OEBPS/content.opf", opf); z.close()

body = '<p><span><span>L</span></span><span>ES<p class="x"/> PRECEDENTS</span></p><p><b>A<div></div>B</b></p>'
conftest.make_epub(str(out / "empty_block.epub"), [("a.xhtml", body, "")])
css = b'@font-face { font-family: A; src: url("../fonts/a.ttf") }\n@font-face { font-family: A; font-weight: bold; src: url("../fonts/a.ttf") }'
conftest.make_epub(str(out / "font_twice.epub"), [("text/a.xhtml", "<p>x</p>", '<link rel="stylesheet" href="../css/s.css"/>')],
                   files={"css/s.css": (css, "text/css"), "fonts/a.ttf": (b"\0\1\0\0ttf", "font/ttf")})
print("\n".join(sorted(os.listdir(out))))
