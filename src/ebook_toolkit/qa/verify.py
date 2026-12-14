"""Page-by-page check: every PDF page's body text must be present in the EPUB.
Prints pages whose coverage < threshold, plus stats."""
import collections
import html
import re
import zipfile

import pymupdf

from ..pdf.builder import Builder
from ..pdf.layout import figure_regions


def verify(pdf, epub):
    """Check that the body text of every PDF page is present in the EPUB. Returns a report dict."""
    def toks(s):
        s = re.sub(r"(\w)[-\u00ad]\s*(\w)", r"\1\2", s)
        return re.findall(r"\w+", s.lower())
    z = zipfile.ZipFile(epub)
    et = " ".join(html.unescape(re.sub(r"<[^>]+>", " ", z.read(n).decode())) for n in sorted(z.namelist()) if re.search(r"ch\d+\.xhtml$", n))
    etok = toks(et)
    K = 4
    eshing = {tuple(etok[i:i+K]) for i in range(len(etok)-K+1)}
    collections.Counter(etok)
    doc = pymupdf.open(pdf); b = Builder(doc, "en"); b.analyse()
    bad = []; tot_p = 0; dropped = collections.Counter(); prose = []
    raw_words = 0
    heads = collections.Counter(b.head_key(l["text"]) for pno, page in enumerate(doc) for l in b.pages[pno])
    for pno, page in enumerate(doc):
        h = page.rect.height
        b.cur_pno = pno
        for l in b.pages[pno]:
            if b.is_furniture(l, h):
                dropped[re.sub(r"\d+", "#", l["text"])[:70]] += 1
                # a dropped line reading like prose, not repeated elsewhere and absent from the EPUB = lost text
                lt = toks(l["text"])
                sh = [tuple(lt[i:i+K]) for i in range(len(lt)-K+1)]
                inside = l["bbox"].y1 <= h + 1 and l["bbox"].y0 >= -1 and l["size"] >= b.body * 0.75  # not a chart label
                if (inside and len(re.findall(r"[^\W\d_]{2,}", l["text"])) >= 5 and heads[b.head_key(l["text"])] < 3 and sh
                        and sum(s in eshing for s in sh) < 0.5 * len(sh)):
                    prose.append((pno + 1, l["text"].strip()[:80]))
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

    return {"pages_checked": tot_p, "below97": bad, "dropped_prose": prose, "leaked_heads": leak, "xml_errors": xmlerr, "ctrl_chars": ctrl,
            "raw_pdf_words": raw_words, "epub_words": len(etok), "dropped_furniture": dropped.most_common(25)}


def format_report(r):
    out = [f"xml_errors={len(r['xml_errors'])} ctrl_chars={r['ctrl_chars']} {r['xml_errors'][:3]}",
           f"raw_pdf_words={r['raw_pdf_words']} epub_words={r['epub_words']}",
           f"dropped_furniture: {r['dropped_furniture']}",
           f"pages_checked={r['pages_checked']} below97={len(r['below97'])} leaked_heads={len(r['leaked_heads'])} "
           f"dropped_prose={len(r['dropped_prose'])}"]
    out += ["  lost  " + " ".join(map(str, x)) for x in r["dropped_prose"][:60]]
    out += ["  page " + " ".join(map(str, x)) for x in r["below97"][:60]]
    out += ["  leak " + x for x in r["leaked_heads"][:10]]
    return "\n".join(out)


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit verify", description="Page-by-page check of a PDF -> EPUB conversion.")
    ap.add_argument("pdf"); ap.add_argument("epub")
    a = ap.parse_args(argv)
    print(format_report(verify(a.pdf, a.epub)))
