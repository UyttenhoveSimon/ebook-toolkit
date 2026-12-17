"""Text-line extraction from PDF pages: fragments, drop caps, bullets, printed TOCs, caches."""
import re
import statistics
import unicodedata

import pymupdf

from .constants import CTRL, LIGS, SYMFONT


def norm_key(s):
    return re.sub(r"\d+", "#", s.strip().lower())


def _strip_leader(t):
    """Remove a trailing dot leader (+ page number) without regex backtracking."""
    u = re.sub(r"(\d{1,4}|\b[ivxlc]{1,7})\s*$", "", t.rstrip()).rstrip()
    core = u.rstrip(". ")
    return core if u[len(core):].count(".") >= 3 else t


def doc_cache(doc, name):
    """Per-document cache dict stored on the Document object itself (never shared between documents)."""
    c = getattr(doc, "_tk_" + name, None)
    if c is None:
        c = {}
        setattr(doc, "_tk_" + name, c)
    return c


def image_info(page):
    """page.get_image_info() rebuilds a full text page each call: cache it per document page."""
    c = doc_cache(page.parent, "imginfo")
    if page.number not in c:
        c[page.number] = page.get_image_info()
    return c[page.number]


def lowres(page):
    """Grayscale render at 1/4 scale (one cell = 4 pt); decoding big scans is the costly part, so do it once."""
    c = doc_cache(page.parent, "lowres")
    if page.number not in c:
        pix = page.get_pixmap(matrix=pymupdf.Matrix(0.25, 0.25), colorspace=pymupdf.csGRAY)
        c[page.number] = (pix.width, pix.height, pix.samples)
    return c[page.number]


def _render_one(doc, pno, rect, mat):
    """Render one figure clip; None when it is blank (empty box, blank scanned page)."""
    pix = doc[pno].get_pixmap(matrix=pymupdf.Matrix(*mat), clip=pymupdf.Rect(rect), colorspace=pymupdf.csGRAY)
    smp = pix.samples
    if sum(1 for v in smp[::7] if v < 170) < max(20, len(smp[::7]) * 0.002):
        return None
    return pix.tobytes("png")


def _render_chunk(jobs):
    if not jobs:
        return []
    d = pymupdf.open(jobs[0][0])
    return [((pno, r), _render_one(d, pno, r, m)) for _, pno, r, m in jobs]


def _extract_chunk(args):
    """Worker: text lines, image info and (for scanned pages) the low-res render of some pages."""
    path, pnos = args
    d = pymupdf.open(path)
    out = []
    for pno in pnos:
        pg = d[pno]
        lines = page_lines(pg)
        lr = lowres(pg) if lines and scan_images(pg, lines) else None
        out.append((pno, lines, image_info(pg), lr))
    return out


def merge_baseline(lines):
    """Re-join fragments the PDF stored separately on one baseline (drop caps, line-end words)."""
    hz = [l for l in lines if abs(l["dir"][1]) <= 0.5]
    alive = {id(l): True for l in lines}
    # sort once: a merged line keeps the x0 of its left part, so the order never changes while merging
    order = sorted(hz, key=lambda l: l["bbox"].x0)
    for l in order:
        if not alive[id(l)]:
            continue
        for o in order:
            if o is l or not alive[id(o)] or not alive[id(l)]:
                continue
            a, b = (l, o) if l["bbox"].x0 <= o["bbox"].x0 else (o, l)
            ha, hb = a["bbox"].height, b["bbox"].height
            cya, cyb = (a["bbox"].y0 + a["bbox"].y1) / 2, (b["bbox"].y0 + b["bbox"].y1) / 2
            ov = min(a["bbox"].y1, b["bbox"].y1) - max(a["bbox"].y0, b["bbox"].y0)
            if ov < 0.5 * min(ha, hb) or abs(cya - cyb) > 0.5 * max(ha, hb):
                continue
            gap = b["bbox"].x0 - a["bbox"].x1
            if gap < -2 or gap > min(0.8 * max(a["size"], b["size"]), 7):
                continue
            if min(len(a["text"].split()), len(b["text"].split())) > 3 and gap > 1.0:
                continue  # two real lines side by side = columns, not fragments
            if a["sp1"] or b["sp0"]:
                sep = " "
            elif len(a["text"]) == 1 and a["text"].isalpha() and a["text"].isupper():
                sep = ""  # drop cap
            else:
                sep = "" if gap < 0.15 * min(a["size"], b["size"]) else " "
            main = a if len(a["text"]) >= len(b["text"]) else b
            a["text"] = (a["text"] + sep + b["text"]).strip()
            a["bbox"] = a["bbox"] | b["bbox"]
            a["sp1"] = b["sp1"]
            for k in ("size", "bold", "ital", "block"):
                a[k] = main[k]
            a["mono"] = bool(a.get("mono") and b.get("mono"))
            alive[id(b)] = False
            if b is l:  # pragma: no cover - l is the leftmost part of its row; only happens after a bbox grew
                break
    return [l for l in lines if alive[id(l)]]


def merge_dropcaps(lines):
    caps = [l for l in lines if len(l["text"]) == 1 and l["text"].isalpha() and l["text"].isupper()
            and l["bbox"].height >= 1.6 * statistics.median([x["bbox"].height for x in lines] or [10])]
    for c in caps:
        cand = [l for l in lines if l is not c and l["text"][:1].isalpha() and not l["text"][:1].isupper()
                and 0 <= l["bbox"].x0 - c["bbox"].x1 <= 2.5 * c["size"] / 3 + 6
                and c["bbox"].y0 - 6 <= l["bbox"].y0 <= c["bbox"].y0 + c["bbox"].height * 0.5]
        if cand:
            t = min(cand, key=lambda l: l["bbox"].y0)
            t["text"] = c["text"] + t["text"]
            c["text"] = ""
    return [l for l in lines if l["text"]]


MONOFONT = re.compile(r"Mono|Courier|Consol|Code|Anonymous|Menlo|Inconsolata|Typewriter|LetterGothic|Lucida ?Console|DejaVuSansM", re.I)

MATHFONT = re.compile(r"MTSY|MTMI|CMSY|CMMI|Math|Symbol|MT ?Extra|Euclid", re.I)
TEXTFONT = re.compile(r"Times|Georgia|Helvetica|Arial|Century|Caledonia|Garamond|Minion|Palatino|Book|Roman|Regular|Serif|Sans|Calibri|Cambria|Verdana|Baskerville|Caslon|Bembo|Sabon|Utopia|Charter|Janson|Plantin", re.I)


def _family(font):
    return re.split(r"[-,+]", re.sub(r"^[A-Z]{6}\+", "", font))[0].replace("MT", "").replace("PS", "").lower()


def page_lines(page):
    """Return text lines with geometry and font info."""
    d = page.get_text("dict", sort=True, flags=pymupdf.TEXTFLAGS_DICT & ~pymupdf.TEXT_PRESERVE_IMAGES)
    out = []
    for b in d["blocks"]:
        # image blocks are not requested (flags), so every block is a text block
        for ln in b["lines"]:
            for s in ln["spans"]:
                t = CTRL.sub("", "".join(" " if unicodedata.category(c) == "Cn" else c for c in s["text"]))
                if SYMFONT.search(s["font"]) and t.strip():
                    t = "• "
                s["text"] = t
            sp = ln["spans"]
            nxt = next((s for s in sp[1:] if s["text"].strip()), None)
            ch = sp[0]["text"].strip()
            if (nxt is not None and len(ch) == 1 and sp[1]["text"][:1].isspace() and _family(sp[0]["font"]) != _family(nxt["font"])
                    and abs(sp[0]["size"] - nxt["size"]) <= 0.2 * nxt["size"] and not ch.isdigit() and ch not in ",.;:=+-–—()[]/'\"’"
                    and not MATHFONT.search(nxt["font"]) and not (ch.isalpha() and TEXTFONT.search(sp[0]["font"]))):
                sp[0]["text"] = "•"  # icon from a picture font used as a bullet
            spans = [s for s in ln["spans"] if s["text"].strip()]
            if not spans or re.fullmatch(r"\s*(\S)(?:\s*\1){5,}\s*", "".join(s["text"] for s in spans)):
                continue  # no text, or an ornament rule from a dingbat font ("33333333", "********")
            text = re.sub(r"\s+", " ", "".join(s["text"] for s in ln["spans"])).strip()
            text = re.sub(r"(ﬃ|ﬄ|ﬁ|ﬂ|ﬀ) (?=[a-zà-ÿ])", r"\1", text)
            text = text.translate(LIGS)
            text = re.sub(r"^[■□▪●◆♦➢➤✓✔·∙◦‣]\s*", "• ", text)
            size = max(s["size"] for s in spans)
            spans = [s for s in spans if not SYMFONT.search(s["font"])] or spans
            mono = all((s["flags"] & 8 or MONOFONT.search(s["font"])) for s in spans)
            bold = all(("Bold" in s["font"] or s["flags"] & 16) for s in spans)
            ital = all(("Italic" in s["font"] or s["flags"] & 2) for s in spans)
            out.append(dict(text=text, bbox=pymupdf.Rect(ln["bbox"]), size=round(size, 1),
                            bold=bold, ital=ital, mono=bool(mono), block=id(b), dir=tuple(ln.get("dir", (1, 0))),
                            sp0="".join(s["text"] for s in ln["spans"])[:1].isspace(),
                            sp1="".join(s["text"] for s in ln["spans"])[-1:].isspace()))
    out = merge_baseline(out)
    out = merge_dropcaps(out)
    # attach free-standing bullet glyphs to the text line on the same baseline
    bullets = [l for l in out if l["text"] in ("•", "• ")]
    rest = [l for l in out if l["text"] not in ("•", "• ")]
    for bl in bullets:
        cy = (bl["bbox"].y0 + bl["bbox"].y1) / 2
        cands = [l for l in rest if l["bbox"].x0 >= bl["bbox"].x0 - 1 and l["bbox"].y0 - 3 <= cy <= l["bbox"].y1 + 3]
        if cands:
            tgt = min(cands, key=lambda l: (abs((l["bbox"].y0 + l["bbox"].y1) / 2 - cy), l["bbox"].x0))
            if not tgt["text"].startswith("•"):
                tgt["text"] = "• " + tgt["text"]
        else:  # no text on its baseline: keep it in reading order, it introduces the next line
            pos = next((k for k, l in enumerate(rest) if l["bbox"].y0 > bl["bbox"].y0), len(rest))
            rest.insert(pos, bl)
    # the PDF's printed table of contents: drop dot leaders and page numbers
    toc_like = sum(bool(_strip_leader(l["text"]) != l["text"] or re.search(r"\s\d{1,4}$", l["text"])) for l in rest)
    if rest and toc_like >= max(5, len(rest) * 0.4):
        for l in rest:
            t = _strip_leader(l["text"])
            t = re.sub(r"\s+\d{1,4}$", "", t)
            l["text"] = t.strip()
            l["toc"] = True
        rest = [l for l in rest if l["text"] and not re.fullmatch(r"[\d .]+", l["text"])]
    return order_columns(rest, page.rect)


def order_columns(lines, rect, depth=0, origin=0.0):
    """Column order per horizontal band: a magazine page often has a full-width top band above its columns."""
    if depth == 0:
        hz = sorted((l for l in lines if abs(l["dir"][1]) <= 0.5), key=lambda l: l["bbox"].y0)
        if len(hz) >= 12:
            hs = sorted(l["bbox"].height for l in hz)
            gap = 1.6 * hs[len(hs) // 2]
            bands, cur, bottom = [], [], None
            for l in hz:
                if cur and l["bbox"].y0 - bottom > gap:
                    bands.append(cur); cur = []
                cur.append(l); bottom = max(bottom, l["bbox"].y1) if cur[:-1] else l["bbox"].y1
            bands.append(cur)
            if len(bands) > 1:
                parts = [_order_band(b, rect, 0, origin) for b in bands]
                if any(pt is not b for pt, b in zip(parts, bands)):
                    return [l for pt in parts for l in pt] + [l for l in lines if abs(l["dir"][1]) > 0.5]
    return _order_band(lines, rect, depth, origin)


def _order_band(lines, rect, depth=0, origin=0.0):
    """Two text columns (indexes, glossaries, two-column pages): read the left column, then the right one.
    Lines spanning the gutter are allowed above and below the columns (a page title, prose around a box)."""
    hz = [l for l in lines if abs(l["dir"][1]) <= 0.5]
    if len(hz) < 12:
        return lines
    w = rect.width
    for x in sorted(range(int(origin + w * 0.2), int(origin + w * 0.8) + 1), key=lambda v: abs(v - origin - w / 2)):
        cross = [l for l in hz if l["bbox"].x0 < x < l["bbox"].x1]
        left = [l for l in hz if l["bbox"].x1 <= x]
        right = [l for l in hz if l["bbox"].x0 >= x]
        if min(len(left), len(right)) < 4:
            continue
        head, tail = cross, []
        if cross and max(l["bbox"].y1 for l in cross) > min(l["bbox"].y0 for l in left + right) + 1:
            # full-width prose above and/or below a box or columns (the short last lines of its paragraphs fall
            # left of the gutter): the columns are the stretch between two full-width lines holding most of
            # their lines; the text above and below it stays in reading order
            cs = sorted(cross, key=lambda l: l["bbox"].y0)
            bounds = [-1e9] + [l["bbox"].y1 for l in cs]
            ends = [l["bbox"].y0 for l in cs] + [1e9]
            cols = left + right
            k = max(range(len(ends)), key=lambda i: sum(bounds[i] - 1 <= l["bbox"].y0 and l["bbox"].y1 <= ends[i] + 1 for l in cols))
            gtop, gbot = bounds[k] - 1, ends[k] + 1
            strays = [l for l in cols if not (gtop <= l["bbox"].y0 and l["bbox"].y1 <= gbot)]
            tw = max(l["bbox"].x1 for l in hz) - min(l["bbox"].x0 for l in hz)
            if (sum(l["bbox"].width >= 0.7 * tw for l in cross) < 0.75 * len(cross) or len(cross) < 3
                    or sum(l in right for l in strays) > 1 or len(strays) > len(cross)):
                continue  # real columns (an index with a long entry), not prose around a box
            left = [l for l in left if l not in strays]
            right = [l for l in right if l not in strays]
            if min(len(left), len(right)) < 4:
                continue
            if min(max(l["bbox"].x1 for l in side) - min(l["bbox"].x0 for l in side) for side in (left, right)) < 0.3 * tw:
                continue  # a narrow label or number column (dialogue, tables): not a box beside prose
            head = [l for l in cross + strays if l["bbox"].y0 < gtop + 1]
            tail = [l for l in cross + strays if l["bbox"].y0 >= gtop + 1]
        lw = max(l["bbox"].x1 for l in left) - min(l["bbox"].x0 for l in left)
        rw = max(l["bbox"].x1 for l in right) - min(l["bbox"].x0 for l in right)
        few = min(len(left), len(right)) < 0.4 * max(len(left), len(right))
        aside = None
        if few and min(lw, rw) < 0.6 * max(lw, rw):
            # a narrow column with few lines next to the main text: a sidebar ("Guess what?", margin summaries)
            narrow, nw = (left, lw) if lw < rw else (right, rw)
            if nw < 0.1 * w or max(lw, rw) < 0.45 * w or len(narrow) < 4:
                continue
            aside = narrow
        elif few or len(left) < 6 or len(right) < 6 or min(lw, rw) < 0.1 * w or not (_texty(left) and _texty(right)):
            continue
        # the two columns must overlap vertically (side by side, not stacked)
        lo = max(min(l["bbox"].y0 for l in left), min(l["bbox"].y0 for l in right))
        hi = min(max(l["bbox"].y1 for l in left), max(l["bbox"].y1 for l in right))
        if aside is not None:
            ah = max(l["bbox"].y1 for l in aside) - min(l["bbox"].y0 for l in aside)
            if hi - lo < 0.8 * ah:
                continue
        elif hi - lo < 0.5 * (max(l["bbox"].y1 for l in left + right) - min(l["bbox"].y0 for l in left + right)):
            continue  # measured on the columns themselves: full-width text above them (cross) does not count
        others = [l for l in lines if l not in hz]
        if aside is not None:
            for l in aside:
                l["aside"] = True
            main = right if aside is left else left
            return _rows(head) + _sub_columns(main, depth) + _rows(aside) + _rows(tail) + others
        return _rows(head) + _sub_columns(left, depth) + _sub_columns(right, depth) + _rows(tail) + others
    return lines


def _texty(lines):
    """Prose or index entries, not the cells of a numeric table."""
    t = " ".join(l["text"] for l in lines)
    letters = sum(c.isalpha() for c in t); digits = sum(c.isdigit() for c in t)
    return sum(len(l["text"].split()) for l in lines) / len(lines) >= 1.8 and letters > digits


def _rows(lines):
    """Reading order of lines that share no column: top to bottom, and left to right inside a row (the words of
    a widely justified line come as separate pieces whose tops differ by a point or two)."""
    out, row = [], []
    for l in sorted(lines, key=lambda l: (l["bbox"].y0 + l["bbox"].y1) / 2):
        cy = (l["bbox"].y0 + l["bbox"].y1) / 2
        if row and abs(cy - (row[0]["bbox"].y0 + row[0]["bbox"].y1) / 2) > 0.5 * min(l["bbox"].height, row[0]["bbox"].height):
            out += sorted(row, key=lambda r: r["bbox"].x0); row = []
        row.append(l)
    return out + sorted(row, key=lambda r: r["bbox"].x0)


def _sub_columns(lines, depth):
    """Order one side of a gutter, looking for further columns inside it (three-column magazines)."""
    lines = _rows(lines)
    if depth >= 2 or len(lines) < 12:
        return lines
    x0 = min(l["bbox"].x0 for l in lines); x1 = max(l["bbox"].x1 for l in lines)
    return _order_band(lines, pymupdf.Rect(x0, 0, x1, 1), depth + 1, origin=x0)


from .layout import scan_images  # noqa: E402  (used by _extract_chunk)
