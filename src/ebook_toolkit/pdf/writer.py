"""EPUB 3 writer for converted PDFs."""
import html
import uuid
import zipfile

from .constants import CTRL

CSS = """body{margin:0 2%;font-family:serif;line-height:1.35}
p{margin:0;text-indent:1.2em;text-align:justify}
h1,h2,h3{text-align:left;page-break-after:avoid;margin:1.2em 0 .5em}
h1{font-size:1.5em}h2{font-size:1.25em}h3{font-size:1.05em}
h1+p,h2+p,h3+p,div.fig+p{text-indent:0}\np.cap{text-indent:0;text-align:center;font-size:.85em;margin:.2em 0 .8em}\np.note{text-indent:0;text-align:left;font-size:.8em;margin:.15em 0 .15em 1em}\np.toc{text-indent:0;text-align:left;margin:.1em 0}\np.li{text-indent:-1em;margin:.15em 0 .15em 1.4em;text-align:justify}\ndiv.aside{margin:.8em 0;padding:.3em .6em;border:1px solid #999;font-size:.9em}\ndiv.aside p{text-indent:0;margin:.2em 0}\npre.code{font-family:monospace;font-size:.8em;white-space:pre-wrap;text-align:left;margin:.6em 0;padding-left:.5em;border-left:2px solid #999}
div.fig{margin:.8em 0;text-align:center;page-break-inside:avoid}
div.fig img{max-width:100%;height:auto}
"""


def write_epub(out, title, author, lang, chapters, images, cover_png):
    clean = lambda x: CTRL.sub("", x) if x else x
    title, author = clean(title), clean(author)
    chapters = [(clean(t), [clean(b) for b in c]) for t, c in chapters]
    uid = str(uuid.uuid4())
    z = zipfile.ZipFile(out, "w")
    z.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
    zc = zipfile.ZIP_DEFLATED
    z.writestr("META-INF/container.xml", '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>', zc)
    z.writestr("OEBPS/style.css", CSS, zc)
    z.writestr("OEBPS/images/cover.png", cover_png, zc)
    for name, data in images:
        z.writestr(f"OEBPS/images/{name}", data, zc)
    manifest, spine, nav = [], [], []
    z.writestr("OEBPS/cover.xhtml", f'<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>{html.escape(title)}</title><style>body{{margin:0;text-align:center}}img{{max-width:100%;max-height:100%}}</style></head><body epub:type="cover"><img src="images/cover.png" alt="cover"/></body></html>', zc)
    for i, (ct, body) in enumerate(chapters):
        fn = f"ch{i:03d}.xhtml"
        label = ct or (f"Partie {i+1}" if lang == "fr" else f"Part {i+1}")
        doc = (f'<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xml:lang="{lang}">'
               f'<head><title>{html.escape(label)}</title><link rel="stylesheet" href="style.css"/></head><body>'
               + "\n".join(body) + "</body></html>")
        z.writestr(f"OEBPS/{fn}", doc, zc)
        manifest.append(f'<item id="c{i}" href="{fn}" media-type="application/xhtml+xml"/>')
        spine.append(f'<itemref idref="c{i}"/>')
        nav.append(f'<li><a href="{fn}">{html.escape(label)}</a></li>')
    z.writestr("OEBPS/nav.xhtml", '<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>TOC</title></head><body><nav epub:type="toc"><ol>' + "".join(nav) + "</ol></nav></body></html>", zc)
    imgs = "".join(f'<item id="i{k}" href="images/{n}" media-type="image/png"/>' for k, (n, _) in enumerate(images))
    opf = f'''<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="uid">urn:uuid:{uid}</dc:identifier><dc:title>{html.escape(title)}</dc:title>
<dc:creator>{html.escape(author)}</dc:creator><dc:language>{lang}</dc:language>
<meta property="dcterms:modified">2026-12-12T00:00:00Z</meta><meta name="cover" content="cover-img"/></metadata>
<manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="css" href="style.css" media-type="text/css"/>
<item id="cover-img" href="images/cover.png" media-type="image/png" properties="cover-image"/>
<item id="cover" href="cover.xhtml" media-type="application/xhtml+xml"/>
{"".join(manifest)}{imgs}</manifest>
<spine><itemref idref="cover"/>{"".join(spine)}</spine></package>'''
    z.writestr("OEBPS/content.opf", opf, zc)
    z.close()
