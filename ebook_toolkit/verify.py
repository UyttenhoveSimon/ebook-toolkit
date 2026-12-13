"""Page-by-page check: every PDF page's body text must be present in the EPUB.
Prints pages whose coverage < threshold, plus stats."""
import sys, re, zipfile, html, collections
import pymupdf
sys.path.insert(0, sys.argv[3] if len(sys.argv) > 3 else __import__("os").path.dirname(__import__("os").path.abspath(__file__)))
from pdf2epub import Builder, figure_regions
pdf, epub = sys.argv[1], sys.argv[2]
def toks(s):
    s = re.sub(r"(\w)[-\u00ad]\s*(\w)", r"\1\2", s)
    return re.findall(r"\w+", s.lower())
z = zipfile.ZipFile(epub)
et = " ".join(html.unescape(re.sub(r"<[^>]+>", " ", z.read(n).decode())) for n in sorted(z.namelist()) if re.search(r"ch\d+\.xhtml$", n))
etok = toks(et)
K = 4
eshing = {tuple(etok[i:i+K]) for i in range(len(etok)-K+1)}
ewords = collections.Counter(etok)
doc = pymupdf.open(pdf); b = Builder(doc, "en"); b.analyse()
bad = []; tot_p = 0; dropped = collections.Counter()
raw_words = 0
for pno, page in enumerate(doc):
    h = page.rect.height
    for l in b.pages[pno]:
        if b.is_furniture(l, h): dropped[re.sub(r"\d+", "#", l["text"])[:70]] += 1
    raw_words += sum(len(l["text"].split()) for l in b.pages[pno])
    b.cur_pno = pno
    lines = [l for l in b.pages[pno] if not b.is_furniture(l, h)]
    figs = figure_regions(page, lines)
    body = [l for l in lines if not any((r & l["bbox"]).get_area() > 0.6 * l["bbox"].get_area() for r in figs)]
    # order-insensitive: every 4-gram inside each source line must exist in the EPUB
    pt = toks(" ".join(l["text"] for l in body))
    if len(pt) < K + 3:
        continue
    tot_p += 1
    sh = []
    for l in body:
        lt = toks(b.ocr_text(l["text"]) if b.scanned_doc else l["text"])
        if re.search(r"[-\u00ad]$", l["text"].strip()): lt = lt[:-1]
        if l["text"][:1].islower(): lt = lt[1:]
        sh += [tuple(lt[i:i+K]) for i in range(len(lt)-K+1)]
    if not sh: continue
    cov = sum(s in eshing for s in sh) / len(sh)
    if cov < 0.97:
        bad.append((pno + 1, round(cov, 3), " ".join(pt[:12])))
# leaked furniture: headings or paragraphs beginning with a page number + capitalised header
leak = re.findall(r"<h\d>(?:\d{1,4}|[ivxlc]{1,6}) [^<]{3,80}</h\d>", " ".join(z.read(n).decode() for n in z.namelist() if n.endswith(".xhtml")))
import xml.dom.minidom
xmlerr=[]
for n in z.namelist():
    if n.endswith((".xhtml",".opf",".xml")):
        try: xml.dom.minidom.parseString(z.read(n))
        except Exception as e: xmlerr.append((n,str(e)[:80]))
ctrl=sum(len(re.findall(r"[\x00-\x08\x0b\x0c\x0e-\x1f]", z.read(n).decode())) for n in z.namelist() if n.endswith(".xhtml"))
print(f"xml_errors={len(xmlerr)} ctrl_chars={ctrl}", xmlerr[:3])
print(f"raw_pdf_words={raw_words} epub_words={len(etok)}")
print("dropped_furniture:", dropped.most_common(25))
print(f"pages_checked={tot_p} below97={len(bad)} leaked_heads={len(leak)}")
for x in bad[:60]: print("  page", *x)
for x in leak[:10]: print("  leak", x)
