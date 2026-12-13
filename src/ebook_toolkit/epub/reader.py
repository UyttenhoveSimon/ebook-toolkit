"""Read the text of an EPUB in reading (spine) order."""
import html
import os
import re
import urllib.parse
import zipfile


def spine_text(path):
    z = zipfile.ZipFile(path)
    names = z.namelist()
    opf = next((n for n in names if n.endswith(".opf")), None)
    order = []
    if opf:
        o = z.read(opf).decode("utf-8", "ignore")
        base = os.path.dirname(opf)
        items = dict(re.findall(r'<(?:\w+:)?item\b[^>]*?\bid="([^"]+)"[^>]*?href="([^"]+)"', o))
        items.update({i: h for h, i in re.findall(r'<(?:\w+:)?item\b[^>]*?href="([^"]+)"[^>]*?\bid="([^"]+)"', o)})
        for idref in re.findall(r'<(?:\w+:)?itemref\b[^>]*idref="([^"]+)"', o):
            h = items.get(idref)
            if h:
                p = os.path.normpath(os.path.join(base, urllib.parse.unquote(html.unescape(h).split("#")[0]))).replace("\\", "/")
                if p in names and p not in order:
                    order.append(p)
    if not order:
        order = sorted(n for n in names if re.search(r"\.(x?html?|xml)$", n) and "META-INF" not in n and not n.endswith(".opf"))
    blocks = []
    for n in order:
        t = z.read(n).decode("utf-8", "ignore")
        t = re.sub(r"(?is)<(script|style|head)\b.*?</\1>", " ", t)
        t = re.sub(r"(?is)<br\s*/?>", " ", t)
        # mark block boundaries, keep the tag name of the opening block
        t = re.sub(r"(?is)<(p|h[1-6]|li|blockquote|div|td|tr|section|dd|dt|pre)\b[^>]*>", lambda m: "\x01" + m.group(1).lower() + "\x02", t)
        t = re.sub(r"(?is)</(p|h[1-6]|li|blockquote|div|td|tr|section|dd|dt|pre)\s*>", "\x01", t)
        t = html.unescape(re.sub(r"<[^>]+>", "", t))
        for seg in t.split("\x01"):
            tag, _, txt = seg.partition("\x02") if "\x02" in seg else ("div", "", seg)
            txt = re.sub(r"\s+", " ", txt).strip()
            if txt:
                blocks.append((tag if tag in ("p", "li", "blockquote", "div", "td", "pre", "dd", "dt", "tr", "section") else ("h" if tag.startswith("h") else "div"), txt, n))
    return blocks
