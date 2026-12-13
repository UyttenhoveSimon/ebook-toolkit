"""PDF -> reflowable EPUB3 tuned for e-ink (Kobo Libra 2).

usage: pdf2epub.py in.pdf out.epub --title T --author A --lang xx

Optional word-frequency lists (for OCR correction) are read from $EBOOK_TOOLKIT_DICT or ../dict
(see scripts/get_dicts.sh).
"""
import os, argparse, unicodedata, collections, html, io, re, uuid, zipfile, statistics
import pymupdf

LIGS = str.maketrans({"ﬁ": "fi", "ﬂ": "fl", "ﬀ": "ff", "ﬃ": "ffi", "ﬄ": "ffl", "ﬅ": "st", "ﬆ": "st"})
TERMINAL = tuple('.!?:;»"”’)…')
CTRL = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\ufffd\ufeff\ufffe\uffff\ud800-\udfff]")
SYMFONT = re.compile(r"Dingbat|Symbol|Wingding|Webding|ZapfD", re.I)
CAPTION = re.compile(r"^(FIGURE|Figure|Fig\.|TABLE|Table|EXHIBIT|Exhibit|CHART|Chart|Abbildung|Abb\.|Tableau)\s+[\w.\-–]+")
GLOSS = re.compile(r"^[^,.;:!?]{1,40}, \S")  # vocabulary gloss "word, explanation"
LISTSTART = re.compile(r"^(•|\d{1,2}[.)]\s|[a-z][.)]\s|[A-Z]\)\s|[-–—]\s)")


def norm_key(s):
    return re.sub(r"\d+", "#", s.strip().lower())


def _strip_leader(t):
    """Remove a trailing dot leader (+ page number) without regex backtracking."""
    u = re.sub(r"\d{1,4}\s*$", "", t.rstrip()).rstrip()
    core = u.rstrip(". ")
    return core if u[len(core):].count(".") >= 3 else t


_IMGINFO = {}


def image_info(page):
    """page.get_image_info() rebuilds a full text page each call: cache it per document page."""
    k = (id(page.parent), page.number)
    if k not in _IMGINFO:
        _IMGINFO[k] = page.get_image_info()
    return _IMGINFO[k]


_LOWRES = {}


def lowres(page):
    """Grayscale render at 1/4 scale (one cell = 4 pt); decoding big scans is the costly part, so do it once."""
    k = (id(page.parent), page.number)
    if k not in _LOWRES:
        pix = page.get_pixmap(matrix=pymupdf.Matrix(0.25, 0.25), colorspace=pymupdf.csGRAY)
        _LOWRES[k] = (pix.width, pix.height, pix.samples)
    return _LOWRES[k]


def _render_one(doc, pno, rect, mat):
    pix = doc[pno].get_pixmap(matrix=pymupdf.Matrix(*mat), clip=pymupdf.Rect(rect), colorspace=pymupdf.csGRAY)
    return pix.tobytes("png")


def _render_chunk(jobs):
    if not jobs:
        return []
    d = pymupdf.open(jobs[0][0])
    return [(idx, _render_one(d, pno, r, m)) for _, idx, pno, r, m in jobs]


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
    buckets = collections.defaultdict(list)
    for l in sorted(hz, key=lambda l: l["bbox"].x0):
        buckets[int((l["bbox"].y0 + l["bbox"].y1) / 8)].append(l)
    for l in sorted(hz, key=lambda l: l["bbox"].x0):
        if not alive[id(l)]:
            continue
        kb = int((l["bbox"].y0 + l["bbox"].y1) / 8)
        near = [o for k in range(kb - 3, kb + 4) for o in buckets.get(k, ())]
        for o in sorted(near, key=lambda o: o["bbox"].x0):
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
            alive[id(b)] = False
            if b is l:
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


def page_lines(page):
    """Return text lines with geometry and font info."""
    d = page.get_text("dict", sort=True, flags=pymupdf.TEXTFLAGS_DICT & ~pymupdf.TEXT_PRESERVE_IMAGES)
    out = []
    for b in d["blocks"]:
        if b["type"] != 0:
            continue
        for ln in b["lines"]:
            for s in ln["spans"]:
                t = CTRL.sub("", "".join(" " if unicodedata.category(c) == "Cn" else c for c in s["text"]))
                if SYMFONT.search(s["font"]) and t.strip():
                    t = "• "
                s["text"] = t
            spans = [s for s in ln["spans"] if s["text"].strip()]
            if not spans:
                continue
            text = re.sub(r"\s+", " ", "".join(s["text"] for s in ln["spans"])).strip()
            text = re.sub(r"(ﬃ|ﬄ|ﬁ|ﬂ|ﬀ) (?=[a-zà-ÿ])", r"\1", text)
            text = text.translate(LIGS)
            text = re.sub(r"^[■□▪●◆♦➢➤✓✔]\s*", "• ", text)
            size = max(s["size"] for s in spans)
            spans = [s for s in spans if not SYMFONT.search(s["font"])] or spans
            bold = all(("Bold" in s["font"] or s["flags"] & 16) for s in spans)
            ital = all(("Italic" in s["font"] or s["flags"] & 2) for s in spans)
            out.append(dict(text=text, bbox=pymupdf.Rect(ln["bbox"]), size=round(size, 1),
                            bold=bold, ital=ital, block=id(b), dir=tuple(ln.get("dir", (1, 0))),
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
        else:
            rest.append(bl)
    # the PDF's printed table of contents: drop dot leaders and page numbers
    toc_like = sum(bool(_strip_leader(l["text"]) != l["text"] or re.search(r"\s\d{1,4}$", l["text"])) for l in rest)
    if rest and toc_like >= max(5, len(rest) * 0.4):
        for l in rest:
            t = _strip_leader(l["text"])
            t = re.sub(r"\s+\d{1,4}$", "", t)
            l["text"] = t.strip()
            l["toc"] = True
        rest = [l for l in rest if l["text"] and not re.fullmatch(r"[\d .]+", l["text"])]
    return rest


def merge_rects(rects, pad=6):
    rects = [pymupdf.Rect(r) for r in rects]
    changed = True
    while changed:
        changed = False
        out = []
        while rects:
            r = rects.pop()
            grown = pymupdf.Rect(r.x0 - pad, r.y0 - pad, r.x1 + pad, r.y1 + pad)
            i = 0
            while i < len(rects):
                if grown.intersects(rects[i]):
                    r |= rects.pop(i)
                    grown = pymupdf.Rect(r.x0 - pad, r.y0 - pad, r.x1 + pad, r.y1 + pad)
                    changed = True
                else:
                    i += 1
            out.append(r)
        rects = out
    return rects


def scan_ink_regions(page, prose, clips=()):
    """On a scanned page, find ink (charts, diagrams, photos) not covered by prose lines."""
    cell = 4.0  # points per cell
    w, h, buf = lowres(page)
    mask = bytearray(w * h)
    for l in prose:
        b = l["bbox"]
        for y in range(max(0, int(b.y0 / cell) - 1), min(h, int(b.y1 / cell) + 2)):
            for x in range(max(0, int(b.x0 / cell) - 1), min(w, int(b.x1 / cell) + 2)):
                mask[y * w + x] = 1
    # ignore the outer 4% (scan borders)
    mx, my = int(w * 0.04), int(h * 0.04)
    x0s, y0s, x1s, y1s = mx, my, w - mx, h - my
    if clips:
        c = clips[0]
        for o in clips[1:]:
            c = c | o
        dx, dy = c.width * 0.04, c.height * 0.04
        x0s, y0s = max(x0s, int((c.x0 + dx) / cell)), max(y0s, int((c.y0 + dy) / cell))
        x1s, y1s = min(x1s, int((c.x1 - dx) / cell)), min(y1s, int((c.y1 - dy) / cell))
    ink = [False] * (w * h)
    for y in range(y0s, y1s):
        for x in range(x0s, x1s):
            i = y * w + x
            if buf[i] < 160 and not mask[i]:
                ink[i] = True
    seen = [False] * (w * h)
    out = []
    for i0 in range(w * h):
        if not ink[i0] or seen[i0]:
            continue
        stack, cells = [i0], 0
        seen[i0] = True
        x0 = x1 = i0 % w; y0 = y1 = i0 // w
        while stack:
            i = stack.pop(); cells += 1
            x, y = i % w, i // w
            x0, x1, y0, y1 = min(x0, x), max(x1, x), min(y0, y), max(y1, y)
            for dy in (-2, -1, 0, 1, 2):
                for dx in (-2, -1, 0, 1, 2):
                    xx, yy = x + dx, y + dy
                    if 0 <= xx < w and 0 <= yy < h:
                        j = yy * w + xx
                        if ink[j] and not seen[j]:
                            seen[j] = True; stack.append(j)
        r = pymupdf.Rect(x0 * cell, y0 * cell, (x1 + 1) * cell, (y1 + 1) * cell)
        if r.width >= 60 and r.height >= 40 and cells >= 40:
            out.append(r)
    return out


def _is_white(c):
    return c is not None and all(x > 0.92 for x in c)


def is_underlay(r, lines, area):
    """A scanned page image (possibly with margins) carrying an OCR text layer."""
    if r.get_area() > 0.85 * area and lines:
        return True
    if r.get_area() < 0.3 * area or len(lines) < 3:
        return False
    inside = sum(1 for l in lines if r.contains(pymupdf.Point((l["bbox"].x0 + l["bbox"].x1) / 2, (l["bbox"].y0 + l["bbox"].y1) / 2)))
    return inside >= 0.6 * len(lines)


def scan_images(page, lines):
    pr = page.rect; area = pr.width * pr.height
    return [pymupdf.Rect(i["bbox"]) & pr for i in image_info(page) if is_underlay(pymupdf.Rect(i["bbox"]) & pr, lines, area)]


def figure_regions(page, lines):
    pr = page.rect
    area = pr.width * pr.height
    imgs = []
    for info in image_info(page):
        r = pymupdf.Rect(info["bbox"]) & pr
        if r.is_empty or r.width < 4 or r.height < 4:
            continue
        if is_underlay(r, lines, area):
            continue  # page background / scanned underlay behind real text
        imgs.append(r)
    draws = []
    for dr in page.get_drawings():
        r = pymupdf.Rect(dr["rect"]) & pr
        if r.is_empty:
            continue
        fill, stroke = dr.get("fill"), dr.get("color")
        if dr.get("type") == "f" and (fill is None or _is_white(fill)):
            continue  # white/no-op fills (page backgrounds, masks)
        if r.get_area() > 0.5 * area and dr.get("type") == "f":
            continue  # big tinted background
        if r.width < 1 and r.height < 1:
            continue
        draws.append(r)
    scans = scan_images(page, lines) if lines else []
    scanned = bool(scans)
    if scanned:
        draws += scan_ink_regions(page, [l for l in lines if Builder.wordy(l["text"])], scans)
    regs = merge_rects(imgs + draws)
    figs = []
    for r in regs:
        if r.width < 60 or r.height < 40:
            continue
        has_img = any(r.intersects(i) for i in imgs)
        n_draw = sum(1 for d in draws if r.contains(d))
        inside = [l for l in lines if r.contains(l["bbox"])]
        txt = sum(len(l["text"]) for l in inside)
        if scanned and not has_img:
            # ink blob on a scan: a chart/diagram unless it is mostly prose
            prose = sum(len(l["text"]) for l in inside if Builder.wordy(l["text"]))
            if r.height < 50 or prose > 0.5 * max(txt, 1) and txt > 120:
                continue
            figs.append(r)
            continue
        if not has_img:
            # vector-only: a chart has many paths; a framed/shaded text box has few paths and lots of text
            if n_draw < 6 or txt > 40 * n_draw or txt > 900:
                continue
        else:
            # a small icon next to lots of text, keep only the image part
            if txt > 900:
                for i in imgs:
                    if r.intersects(i) and i.width >= 60 and i.height >= 40:
                        figs.append(i)
                continue
        figs.append(r)
    # rotated (landscape) tables/figures: vertical text lines
    rot = [l for l in lines if abs(l.get("dir", (1, 0))[1]) > 0.5]
    page_rot = getattr(page, "_rot", {})
    if len(rot) >= 5:
        u = pymupdf.Rect(rot[0]["bbox"])
        for l in rot:
            u |= l["bbox"]
        for r in [u]:
            if r.width >= 40 and r.height >= 60:
                r = pymupdf.Rect(r.x0 - 4, r.y0 - 4, r.x1 + 4, r.y1 + 4) & pr
                figs = [f for f in figs if not f.intersects(r)] + [r]
                cnt = collections.Counter(1 if l["dir"][1] < 0 else -1 for l in rot if r.intersects(l["bbox"]))
                d = cnt.most_common(1)[0][0] if cnt else 1
                page_rot[tuple(round(x) for x in r)] = -90 if d > 0 else 90
    try:
        page._rot = page_rot
    except Exception:
        pass
    for t in table_regions([l for l in lines if abs(l.get("dir", (1, 0))[1]) <= 0.5]):
        if not any((t & f).get_area() > 0.5 * t.get_area() for f in figs):
            figs.append(t)
    return merge_rects(figs, pad=2) if figs else figs


def table_regions(lines):
    """Runs of >=3 tabular rows (several short cells on one baseline, or mostly numbers) -> table bbox."""
    ls = sorted((l for l in lines if not l.get("toc")), key=lambda l: l["bbox"].y0)
    rows = []
    for l in ls:
        cy = (l["bbox"].y0 + l["bbox"].y1) / 2
        if rows and abs(rows[-1]["cy"] - cy) < l["bbox"].height * 0.5:
            rows[-1]["ls"].append(l)
        else:
            rows.append(dict(cy=cy, ls=[l]))

    def tabular(row):
        cells = sorted(row["ls"], key=lambda l: l["bbox"].x0)
        if len(cells) >= 2 and all(len(c["text"]) <= 35 for c in cells) and \
                all(b["bbox"].x0 - a["bbox"].x1 > 8 for a, b in zip(cells, cells[1:])):
            return True
        toks = " ".join(c["text"] for c in cells).split()
        return len(toks) >= 3 and sum(bool(re.search(r"\d", t)) for t in toks) >= 0.6 * len(toks)

    out, run = [], []
    for r in rows:
        if tabular(r) and (not run or r["cy"] - run[-1]["cy"] < 3 * max(l["bbox"].height for l in r["ls"])):
            run.append(r)
            continue
        if len(run) >= 3:
            out.append(run)
        run = [r] if tabular(r) else []
    if len(run) >= 3:
        out.append(run)
    regs = []
    for run in out:
        rect = pymupdf.Rect(run[0]["ls"][0]["bbox"])
        for r in run:
            for l in r["ls"]:
                rect |= l["bbox"]
        if rect.width >= 60:
            regs.append(pymupdf.Rect(rect.x0 - 4, rect.y0 - 4, rect.x1 + 4, rect.y1 + 4))
    return regs


DICTDIR = os.environ.get("EBOOK_TOOLKIT_DICT", os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "dict"))
_DICT = {}


def load_dict(lang):
    if lang not in _DICT:
        d = {}
        f = os.path.join(DICTDIR, f"{lang}.txt")
        if os.path.exists(f):
            for line in open(f, encoding="utf-8", errors="ignore"):
                w, _, c = line.rstrip().rpartition(" ")
                if c.isdigit() and int(c) >= 5:
                    d[unicodedata.normalize("NFC", w.lower())] = int(c)
        _DICT[lang] = d
    return _DICT[lang]


CONF = [("c", "e"), ("e", "c"), ("l", "t"), ("t", "l"), ("l", "i"), ("i", "l"), ("rn", "m"), ("m", "rn"), ("h", "b"),
        ("b", "h"), ("ii", "n"), ("li", "h"), ("cl", "d"), ("vv", "w"), ("u", "n"), ("n", "u"), ("0", "o"), ("1", "l"),
        ("ln", "in"), ("tl", "d"), ("l", "f"), ("f", "t"), ("t", "f"), ("a", "o"), ("o", "a"), ("j", "i")]


class Builder:
    def __init__(self, doc, lang):
        self.doc = doc
        self.lang = lang
        self.images = []  # [name, bytes]
        self.fig_jobs = []  # (image index, page number, clip rect, matrix)

    def analyse(self):
        doc = self.doc
        self.pages = []
        sizes = collections.Counter()
        tops = collections.Counter()
        extracted = {}
        if len(doc) >= 40 and doc.name and os.path.exists(doc.name) and os.environ.get("EBOOK_TOOLKIT_JOBS", "") != "1":
            from concurrent.futures import ProcessPoolExecutor
            n = int(os.environ.get("EBOOK_TOOLKIT_JOBS") or min(8, os.cpu_count() or 2))
            chunks = [list(range(i, len(doc), n)) for i in range(n)]
            with ProcessPoolExecutor(n) as ex:
                for part in ex.map(_extract_chunk, [(doc.name, c) for c in chunks]):
                    for pno, lines, info, lr in part:
                        extracted[pno] = lines
                        _IMGINFO[(id(doc), pno)] = info
                        if lr is not None:
                            _LOWRES[(id(doc), pno)] = lr
        for p in doc:
            lines = extracted[p.number] if p.number in extracted else page_lines(p)
            self.pages.append(lines)
            h = p.rect.height
            for l in lines:
                sizes[l["size"]] += len(l["text"])
                if l["bbox"].y1 < h * 0.09 or l["bbox"].y0 > h * 0.91:
                    tops[norm_key(l["text"])] += 1
        self.body = sizes.most_common(1)[0][0] if sizes else 10
        nsc = 0
        for p in doc:
            nsc += bool(scan_images(p, self.pages[p.number]))
        self.scanned_doc = nsc > 0.5 * len(doc)
        alltxt = " ".join(l["text"] for lines in self.pages for l in lines)
        lig_broken = len(re.findall(r"(?:\w|\b)(?:ffi|ffl|fi|fl|ff) [a-z]", alltxt))
        lig_ok = len(re.findall(r"\w*(?:fi|fl|ff)\w+", alltxt))
        apo_broken = len(re.findall(r"\w ['’] (?:s|t|ll|re|ve|d|m)\b", alltxt))
        fix_lig, fix_apo = lig_broken > 20 and lig_broken > 0.3 * lig_ok, apo_broken > 20
        punc_broken = len(re.findall(r"\w [,.”)] |[“(] \w|\w - \w", alltxt))
        fix_punc = self.lang != "fr" and punc_broken > max(30, len(alltxt) / 2000)
        if fix_punc:
            for lines in self.pages:
                for l in lines:
                    t = re.sub(r"(?<=\w) (?=[,.;:”)?!%])", "", l["text"])
                    t = re.sub(r"(?<=[“($]) (?=\S)", "", t)
                    t = re.sub(r"(?<=[\w.,!?’]) (?=[”)])", "", t)
                    l["text"] = re.sub(r"(?<=\w) - (?=\w)", "-", t)
        if fix_lig or fix_apo:
            for lines in self.pages:
                for l in lines:
                    t = l["text"]
                    if fix_lig:
                        t = re.sub(r"(\w|\b)(ffi|ffl|fi|fl|ff) (?=[a-z])", r"\1\2", t)
                    if fix_apo:
                        t = re.sub(r"(\w) (['’]) (?=(?:s|t|ll|re|ve|d|m)\b)", r"\1\2", t)
                    l["text"] = t
        self.vocab = collections.Counter(w.lower() for lines in self.pages for l in lines for w in re.findall(r"[^\W\d_]+", l["text"]))
        V = self.vocab
        def mergeable(a, b):
            return V[a.lower()] <= 2 and V[b.lower()] <= 2 and V[(a + b).lower()] >= 2 and b[:1].islower()
        pairs = sum(1 for lines in self.pages for l in lines
                    for a, b in re.findall(r"([^\W\d_]+) (?=([^\W\d_]+))", l["text"]) if mergeable(a, b))
        self.fix_split = pairs > 30
        if self.fix_split:
            for lines in self.pages:
                for l in lines:
                    l["text"] = re.sub(r"([^\W\d_]+) ([^\W\d_]+)", lambda m: m.group(1) + m.group(2) if mergeable(m.group(1), m.group(2)) else m.group(0), l["text"])
        n = len(doc)
        self.running = {k for k, c in tops.items() if c >= max(3, n * 0.08)}
        hk = collections.Counter()
        for p, lines in zip(doc, self.pages):
            for l in lines:
                if l["bbox"].y1 < p.rect.height * 0.09 or l["bbox"].y0 > p.rect.height * 0.91:
                    hk[self.head_key(l["text"])] += 1
        self.heads = {k for k, c in hk.items() if c >= 3 and len(k) > 3}
        # running heads sitting below the 9% band: first/last line carrying the page number
        self.edge_ids = set()
        offs = collections.Counter()
        cand = []
        for pno, lines in enumerate(self.pages):
            if not lines:
                continue
            ys = sorted(lines, key=lambda l: l["bbox"].y0)
            for l in (ys[0], ys[-1]):
                if re.fullmatch(r"\d{1,4}", l["text"].strip()):
                    self.edge_ids.add(id(l))
                    continue
                m = re.match(r"^(\d{1,4})\s+\S", l["text"].strip()) or re.search(r"\S\s+(\d{1,4})$", l["text"].strip())
                if m:
                    offs[pno - int(m.group(1))] += 1
                    cand.append((pno, l, pno - int(m.group(1))))
        # repeated short lines among the first/last 3 lines of pages (letter-spaced, mid-page, italic heads)
        def k2(t):
            t = re.sub(r"^([ivxlc]+|\d+)\b|\b([ivxlc]+|\d+)$", "", t.strip().lower())
            return re.sub(r"[\d\[\]()\s.:·|–—\-_*/]+", "", t)
        HW = re.compile(r"^(chapter|chapitre|kapitel|part|partie|section|livre|book|lesson|lektion|day|jour|figure|table|tableau|exhibit|notes?|index|contents|sommaire)$")
        c2, cands2 = collections.Counter(), []
        for lines in self.pages:
            ys = sorted(lines, key=lambda l: l["bbox"].y0)
            for l in ys[:3] + ys[-3:]:
                if len(l["text"]) < 90 and l["size"] < self.body * 1.25:
                    k = k2(l["text"])
                    if len(k) >= 8 and not HW.match(k):
                        cands2.append((l, k))
            for k in {k2(l["text"]) for l in ys[:3] + ys[-3:]}:
                c2[k] += 1
        rk = {k for k, c in c2.items() if c >= max(4, n * 0.04)}
        for l, k in cands2:
            if k in rk:
                self.edge_ids.add(id(l))
        self._k2, self._rk = k2, rk
        # top-of-page short line followed by a lowercase continuation = running head (OCR variants included)
        for pg, lines in zip(doc, self.pages):
            ys = sorted([l for l in lines if abs(l["dir"][1]) <= 0.5], key=lambda l: l["bbox"].y0)
            if len(ys) < 3:
                continue
            l0, l1 = ys[0], ys[1]
            if (l0["bbox"].y1 < pg.rect.height * 0.13 and len(l0["text"].split()) <= 8 and not l0["text"].endswith(TERMINAL)
                    and l0["size"] <= self.body * 1.15 and l1["text"][:1].islower()
                    and l1["bbox"].y0 - l0["bbox"].y1 > -1):
                self.edge_ids.add(id(l0))
        if self.scanned_doc:
            longk = [k for k in self._rk if len(k) >= 10]
            for pg, lines in zip(doc, self.pages):
                ys = sorted(lines, key=lambda l: l["bbox"].y0)
                hh = pg.rect.height
                band = [l for l in ys if l["bbox"].y1 < hh * 0.13 or l["bbox"].y0 > hh * 0.9]
                for l in {id(x): x for x in ys[:5] + ys[-5:] + band}.values():
                    kk = self._k2(l["text"])
                    real = sum(len(w) for w in re.findall(r"[^\W\d_]{3,}", l["text"])
                               if re.search(r"[aeiouyàâéèêëîïôöûü]", w.lower()) and (w.islower() or w.isupper() or w.istitle()))
                    if (not self.wordy(l["text"]) or real < 0.5 * len(l["text"].replace(" ", ""))
                            or re.fullmatch(r"\W*\w{1,4}\W*", l["text"])) and len(l["text"]) < 40:
                        self.edge_ids.add(id(l))
                    elif any(k in kk for k in longk) and len(l["text"]) < 120:
                        self.edge_ids.add(id(l))
        good = {o for o, c in offs.items() if c >= max(3, n * 0.05)}
        good |= {o + d for o in good for d in (-1, 1)}
        for pno, l, o in cand:
            if o in good and len(l["text"]) < 100:
                self.edge_ids.add(id(l))
        # left margin of body text, to detect paragraph indents
        xs = collections.Counter()
        for lines in self.pages:
            for l in lines:
                if abs(l["size"] - self.body) < 0.6:
                    xs[round(l["bbox"].x0)] += 1
        self.left = xs.most_common(1)[0][0] if xs else 0
        xr = collections.Counter(round(l["bbox"].x1) for lines in self.pages for l in lines if abs(l["size"] - self.body) < 0.6)
        self.right = xr.most_common(1)[0][0] if xr else 1e9
        # per-page margins (odd/even pages and scans shift the text block)
        self.pleft, self.pright = [], []
        for lines in self.pages:
            bl = [l for l in lines if abs(l["size"] - self.body) < max(0.6, self.body * 0.1)]
            if len(bl) >= 5:
                self.pleft.append(collections.Counter(round(l["bbox"].x0) for l in bl).most_common(1)[0][0])
                self.pright.append(collections.Counter(round(l["bbox"].x1) for l in bl).most_common(1)[0][0])
            else:
                self.pleft.append(self.left); self.pright.append(self.right)

    cur_pno = 0

    def is_furniture(self, l, h):
        t = l["text"].strip()
        if id(l) in self.edge_ids:
            return True
        if re.fullmatch(r"\d{1,3}", t) and (l["bbox"].x1 < self.pleft[self.cur_pno] - 1 or l["bbox"].x0 > self.pright[self.cur_pno] + 1 or l["size"] < self.body * 0.8):
            return True  # margin line numbers
        edge = l["bbox"].y1 < h * 0.09 or l["bbox"].y0 > h * 0.91
        if not edge:
            return False
        if re.fullmatch(r"[\divxlcIVXLC\-–—. ]{1,10}", t):
            return True
        if norm_key(t) in self.running:
            return True
        # "228 PART 5: Title" / "Title 229" / "viii Preface: ..." running heads
        if re.match(r"^(\d{1,4}|[ivxlc]{1,7})\s+\S", t, re.I) or re.search(r"\S\s+(\d{1,4}|[ivxlc]{1,7})$", t, re.I):
            if len(t) < 120 and not t.endswith(".") or len(t) < 70:
                return True
        if self.head_key(t) in self.heads:
            return True
        return False

    @staticmethod
    def head_key(t):
        t = re.sub(r"^(\d{1,4}|[ivxlc]{1,7})\s+", "", t.strip(), flags=re.I)
        t = re.sub(r"\s+(\d{1,4}|[ivxlc]{1,7})$", "", t, flags=re.I)
        return t.lower()

    @staticmethod
    def wordy(t):
        """True for real prose/heading text, False for chart labels / OCR noise."""
        chars = [c for c in t if not c.isspace()]
        if not chars:
            return False
        alpha = sum(c.isalpha() for c in chars) / len(chars)
        words = [w for w in re.findall(r"[^\W\d_]{3,}", t) if re.search(r"[aeiouyàâéèêëîïôöûüAEIOUYÉ]", w)
                 and (w.islower() or w.isupper() or (w[0].isupper() and w[1:].islower()))]
        return alpha >= 0.6 and (len(words) >= 2 or (len(words) == 1 and len(t) <= 30))

    def heading_level(self, l):
        lv = self._heading_level(l)
        t = l["text"].strip()
        body = re.sub(r"^[\d.,]+\s*", "", t)
        if lv and (not self.wordy(t) or t[:1].islower() or body[:1].islower() or body[:1] in ",.;:|"
                   or t.endswith(("'", "’", ",", "-")) or re.search(r"\w{2,}\. [A-Z]", t)):
            return 0
        return lv

    def _heading_level(self, l):
        s = l["size"]
        short = len(l["text"]) < 120
        if s >= self.body * 1.6 and short:
            return 1
        if s >= self.body * 1.25 and short:
            return 2
        if l["bold"] and short and len(l["text"]) < 80 and not l["text"].endswith(TERMINAL[:3]):
            return 3
        return 0

    FUNC = {"of", "to", "in", "the", "and", "a", "an", "on", "at", "by", "for", "is", "de", "la", "le", "les", "des", "et",
            "du", "en", "un", "une", "au", "aux", "der", "die", "das", "und", "ein", "eine", "zu", "im"}

    def ocr_text(self, text):
        """Fix classic OCR confusions (c/e, l/t, rn/m, ...) and lost spaces in an assembled paragraph."""
        dic = load_dict(self.lang)
        if not dic:
            return text
        voc = self.vocab
        cache = self.__dict__.setdefault("_ocr_cache", {})

        def known(lw):
            return dic.get(lw, 0) >= 3 or voc[lw] >= 3

        def fix_word(w):
            if w in cache:
                return cache[w]
            r = w; lw = w.lower()
            cap = w[:1].isupper()
            if len(w) >= 5 and not known(lw) and not (w.isupper() and len(w) <= 6):
                cands = {}
                for a, b in CONF:
                    i = lw.find(a)
                    while i >= 0:
                        c = lw[:i] + b + lw[i + len(a):]
                        f = dic.get(c, 0)
                        ok = (voc[c] >= 1 and f >= 30) or f >= 1000
                        if cap:
                            ok = f >= 1000 or voc[c] >= 3
                        if ok:
                            cands[c] = max(cands.get(c, 0), f + 1000 * voc[c])
                        i = lw.find(a, i + 1)
                if cands:
                    best = sorted(cands.items(), key=lambda kv: -kv[1])
                    if len(best) == 1 or best[0][1] >= 5 * best[1][1]:
                        c = best[0][0]
                        r = c.upper() if w.isupper() else (c[:1].upper() + c[1:] if cap else c)
                if r == w and self.lang == "en" and not cap and len(lw) >= 7 and voc[lw] <= 1 and dic.get(lw, 0) == 0:
                    for k in range(2, 4):
                        x, y = lw[:k], lw[k:]
                        if x in ("of", "to", "in", "the", "and") and dic.get(y, 0) >= 5000 and len(y) >= 4:
                            r = w[:k] + " " + w[k:]
                            break
            cache[w] = r
            return r

        def sub(m):
            w = m.group(0)
            return fix_word(w)
        # never touch words glued to digits or inside URLs
        return re.sub(r"(?<![\w/@.])[^\W\d_]+(?![\w/@])", sub, text)

    def is_note(self, l, h):
        if self.scanned_doc:
            return l["size"] < self.body * 0.83 and l["bbox"].y0 > h * 0.7
        return l["size"] < self.body * 0.85

    def note_right(self, pno, x0):
        """Right edge of the small-print column starting near x0 on this page."""
        xs = [l["bbox"].x1 for l in self.pages[pno]
              if l["size"] < self.body * 0.85 and abs(l["bbox"].x0 - x0) < 25]
        return max(xs) if xs else self.pright[pno]

    def render_fig(self, page, rect):
        zoom = 2.2  # ~160 dpi
        m = pymupdf.Matrix(zoom, zoom)
        for k, a in getattr(page, "_rot", {}).items():
            if pymupdf.Rect(k).contains(rect) or pymupdf.Rect(rect).contains(pymupdf.Rect(k)):
                m = m.prerotate(a)
                break
        # blank check on the cached 1/4-scale render (cheap); the real render happens later, in parallel
        w, h, buf = lowres(page)
        x0, y0 = max(0, int(rect.x0 / 4)), max(0, int(rect.y0 / 4))
        x1, y1 = min(w, int(rect.x1 / 4) + 1), min(h, int(rect.y1 / 4) + 1)
        cells = [buf[y * w + x] for y in range(y0, y1) for x in range(x0, x1)]
        if not cells or sum(1 for v in cells if v < 235) < max(2, len(cells) * 0.002):
            return None  # blank scanned page / empty box
        name = f"img{len(self.images):04d}.png"
        self.images.append([name, None])
        self.fig_jobs.append((len(self.images) - 1, page.number, tuple(rect), tuple(m)))
        return name

    def render_all(self):
        """Render every figure (the expensive part on big scans) across processes."""
        jobs = self.fig_jobs
        path = self.doc.name
        n = int(os.environ.get("EBOOK_TOOLKIT_JOBS") or min(8, os.cpu_count() or 2))
        if len(jobs) >= 16 and n > 1 and path and os.path.exists(path):
            from concurrent.futures import ProcessPoolExecutor
            chunks = [[(path,) + j for j in jobs[i::n]] for i in range(n)]
            with ProcessPoolExecutor(n) as ex:
                for part in ex.map(_render_chunk, chunks):
                    for idx, png in part:
                        self.images[idx][1] = png
        else:
            for idx, pno, r, m in jobs:
                self.images[idx][1] = _render_one(self.doc, pno, r, m)
        self.images = [tuple(x) for x in self.images]

    def build(self, toc_pages):
        """Yield (chapter_title, html) chunks."""
        chapters = []
        cur_title, cur = None, []
        para = None  # current open paragraph dict(text, cls)
        prev = None
        pending_bullet = False
        notes = []  # small-print notes, emitted after the paragraph they interrupt

        def unhyph(m):
            a, b = m.group(1), m.group(2)
            return a + b if self.vocab[(a + b).lower()] >= 1 and not self.vocab[b.lower()] >= 3 else m.group(0)

        pending_figs = []

        def flush():
            nonlocal para, prev
            if para:
                para["text"] = re.sub(r"([^\W\d_]{2,})[-\u00ad] ([a-zà-ÿ]{2,})", unhyph, para["text"])
                if self.scanned_doc:
                    para["text"] = self.ocr_text(para["text"])
                cur.append(f'<p{para["cls"]}>{para["text"]}</p>')
                para = None
            for n in notes:
                if self.scanned_doc:
                    n["text"] = self.ocr_text(n["text"])
            cur.extend(pending_figs)
            pending_figs.clear()
            for n in notes:
                cur.append(f'<p class="note">{n["text"]}</p>')
            notes.clear()

        for pno, page in enumerate(self.doc):
            if pno in toc_pages and (cur or para):
                flush()
                chapters.append((cur_title, cur))
                cur_title, cur = toc_pages[pno], []
            elif pno in toc_pages:
                cur_title = toc_pages[pno]
            h = page.rect.height
            self.cur_pno = pno
            lines = [l for l in self.pages[pno] if not self.is_furniture(l, h)]
            figs = figure_regions(page, lines)
            items = []
            for r in figs:
                items.append(("fig", r.y0, r))
            for l in lines:
                if any(r.contains(l["bbox"]) or (r & l["bbox"]).get_area() > 0.6 * l["bbox"].get_area() for r in figs):
                    continue
                items.append(("line", l["bbox"].y0, l))
            # keep the PDF's own reading order for text, slot figures in by y
            text_items = [i for i in items if i[0] == "line"]
            fig_items = sorted([i for i in items if i[0] == "fig"], key=lambda i: i[1])
            merged = []
            for it in text_items:
                while fig_items and fig_items[0][1] <= it[1]:
                    merged.append(fig_items.pop(0))
                merged.append(it)
            merged += fig_items
            for kind, _, obj in merged:
                if kind == "fig":
                    name = self.render_fig(page, obj)
                    if name is None:
                        continue
                    figtag = f'<div class="fig"><img src="images/{name}" alt=""/></div>'
                    if para is not None and not para["cls"] and not re.sub(r"<[^>]+>", "", para["text"]).rstrip().endswith(TERMINAL):
                        pending_figs.append(figtag)  # sentence continues after the figure: place figure after the paragraph
                        continue
                    flush()
                    cur.append(figtag)
                    prev = None
                    continue
                l = obj
                if l["text"].strip() in ("•", "• "):
                    pending_bullet = True
                    continue
                raw = l["text"]
                if pending_bullet:
                    raw = "• " + raw
                    pending_bullet = False
                is_list = bool(LISTSTART.match(raw))
                is_cap = bool(CAPTION.match(raw))
                if l.get("toc"):
                    flush()
                    cur.append(f'<p class="toc">{html.escape(raw)}</p>')
                    prev = None
                    continue
                t = html.escape(raw)
                if l["ital"] and not l["bold"]:
                    t = f"<i>{t}</i>"
                lvl = 0 if is_list else self.heading_level(l)
                if not lvl and not is_cap and self.is_note(l, h):
                    lp = notes[-1] if notes else None
                    if lp and lp["page"] == pno and not (lp["last"].endswith(TERMINAL) and not raw[:1].islower() and lp["x1"] < self.note_right(pno, lp["x0"]) - 15) and -2 <= l["bbox"].y0 - lp["y1"] < l["size"] * 0.9 \
                            and l["bbox"].x0 < lp["x1"] and not (GLOSS.match(lp["last"]) and GLOSS.match(raw) and not lp["last"].endswith(("-", ","))):
                        lp["text"] = (lp["text"][:-1] + t) if re.search(r"\w[-\u00ad]$", lp["text"]) and raw[:1].islower() else lp["text"] + " " + t
                    else:
                        notes.append(dict(text=t, page=pno, x0=l["bbox"].x0))
                    notes[-1]["x1"], notes[-1]["y1"], notes[-1]["last"] = l["bbox"].x1, l["bbox"].y1, raw
                    continue
                if lvl and self.scanned_doc and prev is not None and prev.get("page") == pno and not prev.get("lvl"):
                    if l["bbox"].y0 - prev["bbox"].y1 < l["size"] * 0.8:
                        lvl = 0
                if lvl == 3:
                    # bold run-in text inside a paragraph is not a heading
                    if prev is not None and not prev.get("lvl"):
                        same_page = prev.get("page") == pno
                        gap = l["bbox"].y0 - prev["bbox"].y1 if same_page else 99
                        if not prev["text"].endswith(TERMINAL) or gap < l["size"] * 0.4:
                            lvl = 0
                if lvl:
                    flush()
                    if cur and cur[-1].startswith(f"<h{lvl}>") and prev is not None and prev.get("lvl") == lvl and prev.get("page") == pno:
                        cur[-1] = cur[-1].replace(f"</h{lvl}>", " " + t + f"</h{lvl}>")
                    else:
                        cur.append(f"<h{lvl}>{t}</h{lvl}>")
                    prev = dict(l, lvl=lvl, page=pno)
                    continue
                new_par = True
                if is_list or is_cap:
                    new_par = True
                elif para is not None and para["cls"] == ' class="cap"':
                    new_par = True
                elif para is not None and prev is not None and not prev.get("lvl"):
                    indent = l["bbox"].x0 - self.pleft[pno] > 8
                    if prev["page"] == pno:
                        gap = l["bbox"].y0 - prev["bbox"].y1
                        same_block = l["block"] == prev["block"]
                        if para["cls"]:
                            # list item continuation: hanging indent, small gap
                            new_par = gap > l["size"] * 0.9
                        else:
                            new_par = gap > l["size"] * 0.9 or (indent and not same_block) or (
                                indent and prev["text"].endswith(TERMINAL))
                            if same_block and gap < l["size"] * 0.6 and not (indent and prev["text"].endswith(TERMINAL)):
                                new_par = False
                    else:
                        # page break: join unless the previous line closed a sentence and this one looks like a new paragraph
                        new_par = prev["text"].endswith(TERMINAL) and (indent or not l["text"][:1].islower())
                        if not prev["text"].endswith(TERMINAL):
                            new_par = False
                if not new_par and para is not None and prev is not None and not prev.get("lvl") and not para["cls"] \
                        and prev["text"].endswith(TERMINAL) and not raw[:1].islower():
                    pp = prev["page"]
                    colw = self.pright[pp] - self.pleft[pp]
                    if colw > 100 and prev["bbox"].x1 < self.pright[pp] - 0.2 * colw:
                        new_par = True  # short last line closes the paragraph (no indents in this layout)
                if new_par and not (is_list or is_cap) and para is not None and prev is not None \
                        and not prev.get("lvl") and not para["cls"] and raw[:1].islower() and not prev["text"].endswith(TERMINAL):
                    new_par = False  # a lowercase continuation never opens a paragraph
                if not new_par:
                    pt = para["text"]
                    m = re.search(r"([^\W\d_]+)[.·,]$", pt)
                    w2 = re.match(r"[^\W\d_]+", raw)
                    if re.search(r"\w[-\u00ad]$", pt) and raw[:1].islower():
                        para["text"] = pt[:-1] + t
                    elif re.search(r"[^\W\d_]$", pt) and w2 and raw[:1].islower() and \
                            self.vocab[re.search(r"([^\W\d_]+)$", pt).group(1).lower()] <= 2 and self.vocab[w2.group(0).lower()] <= 2 and \
                            self.vocab[(re.search(r"([^\W\d_]+)$", pt).group(1) + w2.group(0)).lower()] >= 2:
                        para["text"] = pt + t  # word broken across lines without hyphen
                    elif re.search(r"[^\W\d_]-$", pt) and raw[:1].isupper():
                        para["text"] = pt + t  # compound split at line end: Stop-Loss, Francs-Maçons
                    elif self.scanned_doc and m and w2 and raw[:1].islower() and self.vocab[(m.group(1) + w2.group(0)).lower()] >= 2 \
                            and self.vocab[m.group(1).lower()] < 2:
                        para["text"] = pt[:-1] + t  # OCR read a hyphen as '.'/','

                    else:
                        para["text"] = pt + " " + t
                else:
                    flush()
                    para = dict(text=t, cls=' class="cap"' if is_cap else (' class="li"' if is_list else ""))
                prev = dict(l, page=pno)
        flush()
        chapters.append((cur_title, cur))
        return [(t, c) for t, c in chapters if c]


CSS = """body{margin:0 2%;font-family:serif;line-height:1.35}
p{margin:0;text-indent:1.2em;text-align:justify}
h1,h2,h3{text-align:left;page-break-after:avoid;margin:1.2em 0 .5em}
h1{font-size:1.5em}h2{font-size:1.25em}h3{font-size:1.05em}
h1+p,h2+p,h3+p,div.fig+p{text-indent:0}\np.cap{text-indent:0;text-align:center;font-size:.85em;margin:.2em 0 .8em}\np.note{text-indent:0;text-align:left;font-size:.8em;margin:.15em 0 .15em 1em}\np.toc{text-indent:0;text-align:left;margin:.1em 0}\np.li{text-indent:-1em;margin:.15em 0 .15em 1.4em;text-align:justify}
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


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("pdf"); ap.add_argument("out")
    ap.add_argument("--title", required=True); ap.add_argument("--author", required=True)
    ap.add_argument("--lang", default="en")
    a = ap.parse_args()
    doc = pymupdf.open(a.pdf)
    b = Builder(doc, a.lang)
    b.analyse()
    toc = doc.get_toc()
    top = min((t[0] for t in toc), default=1)
    toc_pages = {}
    for lvl, t, pg in toc:
        if lvl == top and 1 <= pg <= len(doc) and (pg - 1) not in toc_pages:
            toc_pages[pg - 1] = t.strip()
    junk = sum(bool(re.search(r"\.(pdf|tif+|jpe?g|png|html?)$|^[\w-]*\d{3,}[\w-]*$", t or "", re.I)) for t in toc_pages.values())
    if len(toc_pages) < 3 or len(toc_pages) > 0.5 * len(doc) or junk > 0.3 * len(toc_pages):
        toc_pages = {}
        # fall back: split on h1 headings is handled by reader nav; chunk every ~25 pages for performance
        for p in range(0, len(doc), 25):
            toc_pages[p] = None
    chapters = b.build(toc_pages)
    b.render_all()
    cover = doc[0].get_pixmap(matrix=pymupdf.Matrix(2, 2), colorspace=pymupdf.csGRAY).tobytes("png")
    write_epub(a.out, a.title, a.author, a.lang, chapters, b.images, cover)
    words = sum(len(re.sub("<[^>]+>", "", "".join(c)).split()) for _, c in chapters)
    print(f"ok chapters={len(chapters)} images={len(b.images)} words={words} body={b.body} running={len(b.running)}")


if __name__ == "__main__":
    main()
