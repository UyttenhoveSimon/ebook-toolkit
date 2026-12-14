"""Builder: analyse a PDF (fonts, furniture, scans) and assemble paragraphs, headings, notes and figures."""
import collections
import html
import os
import re

import pymupdf

from .constants import CAPTION, GLOSS, LISTSTART, TERMINAL
from .extract import _extract_chunk, _render_chunk, _render_one, doc_cache, norm_key, page_lines
from .layout import figure_regions, scan_images
from .ocrfix import CONF, load_dict
from .text import wordy

SLUG = re.compile(r"\.indd\b|^\s*\d{1,2}/\d{1,2}/\d{2,4}\s+\d{1,2}:\d{2}(:\d{2})?\s*([AP]M)?\s*$")

HEAD_END = {"the", "a", "an", "of", "to", "and", "or", "in", "on", "for", "with", "by", "at", "as", "that", "le", "la", "les",
            "de", "des", "du", "et", "un", "une", "der", "die", "das", "und"}


def headlike(t):
    """Could this line (folio stripped) be a running head? Not if it reads like a piece of a sentence."""
    core = re.sub(r"^\[?\d{1,4}\]?\s+|\s+\[?\d{1,4}\]?$", "", t.strip())
    words = re.findall(r"[^\W\d_]+", core.lower())
    return bool(core) and not core[:1].islower() and not re.search(r"[“”\"]|[.;:!?]\s+\S", core) \
        and not (words and words[-1] in HEAD_END) and core.count(",") <= 1 and not (core.count(",") and len(core.split()) > 5)


ROMAN = r"(?:(?=[ivx]{2})x{0,3}(?:ix|iv|v?i{0,3})|(?=[IVX]{2})X{0,3}(?:IX|IV|V?I{0,3})|i|v|x)"
NOTE_MARK = re.compile(r"\s*([|?*†‡°¹²³⁴⁵⁶⁷⁸⁹]|\(?\d{1,3}[).]?\s)")


class Builder:
    def __init__(self, doc, lang):
        self.doc = doc
        self.lang = lang
        self.images = []  # (name, png bytes)

    def analyse(self):
        doc = self.doc
        self.pages = []
        sizes = collections.Counter()
        prose = collections.Counter()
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
                        doc_cache(doc, "imginfo")[pno] = info
                        if lr is not None:
                            doc_cache(doc, "lowres")[pno] = lr
        for p in doc:
            lines = extracted[p.number] if p.number in extracted else page_lines(p)
            self.pages.append(lines)
            h = p.rect.height
            for l in lines:
                sizes[l["size"]] += len(l["text"])
                if not l.get("mono"):
                    prose[l["size"]] += len(l["text"])
                if l["bbox"].y1 < h * 0.09 or l["bbox"].y0 > h * 0.91:
                    tops[norm_key(l["text"])] += 1
        # body size from the prose: code listings in a smaller monospace face must not set it
        if prose and sum(prose.values()) >= 0.2 * sum(sizes.values()):
            sizes = prose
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
            slugs = [l for l in lines if SLUG.search(l["text"])]
            self.edge_ids.update(id(l) for l in slugs)  # printer's slug: "Book EP3.indd 60", "21/09/2016 17:36"
            ys = sorted((l for l in lines if id(l) not in self.edge_ids), key=lambda l: l["bbox"].y0)
            if not ys:
                continue
            for l in (ys[0], ys[-1]):
                if re.fullmatch(r"\d{1,4}", l["text"].strip()) or (
                        len(l["text"]) < 100 and re.search(r"^\[[ivxlc]{1,7}\]\s+\S|\S\s+\[[ivxlc]{1,7}\]$", l["text"].strip(), re.I)):
                    self.edge_ids.add(id(l))
                    continue
                m = re.match(r"^\[?(\d{1,4})\]?\s+\S", l["text"].strip()) or re.search(r"\S\s+\[?(\d{1,4})\]?$", l["text"].strip())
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
            # a body line continuing the previous page starts in lowercase and spans the text width: never a head
            if (l0["bbox"].y1 < pg.rect.height * 0.13 and len(l0["text"].split()) <= 8 and not l0["text"].endswith(TERMINAL)
                    and l0["size"] <= self.body * 1.15 and l1["text"][:1].islower() and headlike(l0["text"])
                    and l0["bbox"].width < 0.8 * l1["bbox"].width
                    and l1["bbox"].y0 - l0["bbox"].y1 > -1):
                self.edge_ids.add(id(l0))
        # lines whose sentence continues on the next line of the page are body text, whatever they look like
        self.continued = set()
        for lines in self.pages:
            ys = sorted((l for l in lines if abs(l["dir"][1]) <= 0.5), key=lambda l: l["bbox"].y0)
            for a, b in zip(ys, ys[1:]):
                if (b["text"][:1].islower() and not a["text"].rstrip().endswith(TERMINAL)
                        and 0 < b["bbox"].y0 - a["bbox"].y1 < 2 * self.body and abs(b["bbox"].x0 - a["bbox"].x0) < 4 * self.body):
                    self.continued.add(id(a))
        if self.scanned_doc:
            longk = [k for k in self._rk if len(k) >= 10]
            for pg, lines in zip(doc, self.pages):
                ys = sorted(lines, key=lambda l: l["bbox"].y0)
                hh = pg.rect.height
                band = [l for l in ys if l["bbox"].y1 < hh * 0.13 or l["bbox"].y0 > hh * 0.9]
                for l in {id(x): x for x in ys[:5] + ys[-5:] + band}.values():
                    if id(l) in self.continued:
                        continue  # its sentence goes on in the next line: body text
                    kk = self._k2(l["text"])
                    real = sum(len(w) for w in re.findall(r"[^\W\d_]{2,}", l["text"])
                               if re.search(r"[aeiouyàâéèêëîïôöûü]", w.lower()) and (w.islower() or w.isupper() or w.istitle()))
                    if ((not self.wordy(l["text"]) and real < 0.5 * len(l["text"].replace(" ", "")))
                            or re.fullmatch(r"\W*\w{1,4}\W*", l["text"])) and len(l["text"]) < 40:
                        self.edge_ids.add(id(l))
                    elif any(k in kk and len(kk) <= len(k) + 12 for k in longk) and len(l["text"]) < 120:
                        # a running head (OCR variants included); mid-page, only a line that is little more than the head
                        self.edge_ids.add(id(l))
        good = {o for o, c in offs.items() if c >= max(3, n * 0.05)}
        good |= {o + d for o in good for d in (-1, 1)}
        self.good_offs = good
        for pno, l, o in cand:
            note = l["size"] < self.body * 0.85 and len(l["text"].split()) > 6 and l["text"].rstrip().endswith(TERMINAL)
            if o in good and len(l["text"]) < 100 and not note:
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
        # code listings: monospace lines, unless the whole book is set in a typewriter face
        nlines = sum(len(lines) for lines in self.pages)
        self.code_ok = not self.scanned_doc and sum(1 for lines in self.pages for l in lines if l.get("mono")) < 0.8 * max(1, nlines)
        # scans: OCR blurs font sizes, so find the footnote block by its gap and its note markers
        self.note_zone = {}
        if self.scanned_doc:
            for pno, (pg, lines) in enumerate(zip(doc, self.pages)):
                ys = sorted((l for l in lines if abs(l["dir"][1]) <= 0.5), key=lambda l: l["bbox"].y0)
                steps = sorted(b["bbox"].y0 - a["bbox"].y0 for a, b in zip(ys, ys[1:]) if 0 < b["bbox"].y0 - a["bbox"].y0 < 3 * self.body)
                if len(steps) < 5:
                    continue
                pitch = steps[len(steps) // 2]
                hh = pg.rect.height
                for a, b in zip(ys, ys[1:]):
                    if (b["bbox"].y0 > hh * 0.55 and b["bbox"].y0 - a["bbox"].y0 > 2.2 * pitch and b["size"] < self.body * 0.97
                            and NOTE_MARK.match(b["text"]) and len(b["text"].split()) >= 2):
                        self.note_zone[pno] = b["bbox"].y0 - 0.5
                        break

    cur_pno = 0

    def in_note_zone(self, l):
        z = self.note_zone.get(self.cur_pno)
        return z is not None and l["bbox"].y0 >= z and len(l["text"].split()) >= 2

    def is_furniture(self, l, h):
        t = l["text"].strip()
        if self.in_note_zone(l):
            return False
        if id(l) in self.edge_ids:
            return True
        if re.fullmatch(r"\d{1,3}", t) and (l["bbox"].x1 < self.pleft[self.cur_pno] - 1 or l["bbox"].x0 > self.pright[self.cur_pno] + 1 or l["size"] < self.body * 0.8):
            return True  # margin line numbers
        edge = l["bbox"].y1 < h * 0.09 or l["bbox"].y0 > h * 0.91
        if not edge:
            return False
        if norm_key(t) in self.running or self.head_key(t) in self.heads:
            return True  # repeated on many pages: a footer, even if it reads like a sentence
        if l["bbox"].y0 > h * 0.5 and l["size"] < self.body * 0.85 and len(t.split()) > 6 and t.endswith(TERMINAL):
            return False  # a footnote ("1 Some explanation.") at the very bottom, not a page footer
        if re.fullmatch(r"[\divxlcIVXLC\-–—. ]{1,10}", t):
            return True
        # "228 PART 5: Title" / "Title 229" / "viii Preface: ..." running heads. A number must fit the book's page
        # numbering (a prose line may well end with "around 4"); a roman numeral must be a front-matter one, not "I"/"il"
        if id(l) in getattr(self, "continued", ()):
            return False
        m = re.match(r"^\[?(\d{1,4})\]?\s+\S", t) or re.search(r"\S\s+\[?(\d{1,4})\]?$", t)
        if m and not headlike(t):
            return False
        if m:
            good = getattr(self, "good_offs", set())
            if good:
                return any(abs(self.cur_pno - int(m.group(1)) - o) <= 2 for o in good) and len(t) < 120 or len(t) < 30
            return len(t.split()) <= 8 and not t.endswith(".")  # unknown numbering: only a short head, never prose
        if re.match(rf"^{ROMAN}\s+\S", t) or re.search(rf"\S\s+{ROMAN}$", t):
            return len(t) < 120 and not t.endswith(".")
        return False

    @staticmethod
    def head_key(t):
        t = re.sub(r"^\[?(\d{1,4}|[ivxlc]{1,7})\]?\s+", "", t.strip(), flags=re.I)
        t = re.sub(r"\s+\[?(\d{1,4}|[ivxlc]{1,7})\]?$", "", t, flags=re.I)
        return t.lower()

    wordy = staticmethod(wordy)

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

    def aside_paras(self, lines):
        """Sidebar lines -> paragraphs: a new one after a vertical gap, a bullet or a heading-sized line."""
        steps = sorted(b["bbox"].y0 - a["bbox"].y0 for a, b in zip(lines, lines[1:]) if 0 < b["bbox"].y0 - a["bbox"].y0)
        pitch = steps[len(steps) // 4] if steps else 0
        paras, prev = [], None
        for l in lines:
            t = html.escape(l["text"])
            new = (prev is None or l["bbox"].y0 - prev["bbox"].y0 > 1.5 * pitch or t.startswith("•")
                   or l["size"] > self.body * 1.15 or prev["size"] > self.body * 1.15 or (prev is not None and l is not prev and l["bbox"].y0 < prev["bbox"].y0))
            if new or not paras:
                paras.append(t)
            elif re.search(r"\w[-\u00ad]$", paras[-1]) and t[:1].islower():
                paras[-1] = paras[-1][:-1] + t
            else:
                paras[-1] += " " + t
            prev = l
        return paras

    @staticmethod
    def code_block(lines):
        """<pre> from monospace lines: indentation from x, blank lines from vertical gaps."""
        cw = sorted(w / len(t) for _, _, _, w, _, t in lines if len(t) >= 6) or [lines[0][4] * 0.6]
        cw = cw[len(cw) // 2]
        left = min(x for _, x, _, _, _, _ in lines)
        steps = sorted(b[2] - a[2] for a, b in zip(lines, lines[1:]) if a[0] == b[0] and b[2] > a[2])
        pitch = steps[len(steps) // 4] if steps else 0  # lower quartile: blank lines double many steps
        out, last = [], None
        for pno, x, y, _, _, t in lines:
            if last and pitch and last[0] == pno and y - last[1] > 1.6 * pitch:
                out.extend([""] * min(2, round((y - last[1]) / pitch) - 1))
            out.append(" " * max(0, round((x - left) / cw)) + t)
            last = (pno, y)
        return '<pre class="code">' + html.escape("\n".join(out)) + "</pre>"

    def is_note(self, l, h):
        if self.scanned_doc:
            return self.in_note_zone(l) or (l["size"] < self.body * 0.83 and l["bbox"].y0 > h * 0.7)
        return l["size"] < self.body * 0.85

    def note_right(self, pno, x0):
        """Right edge of the small-print column starting near x0 on this page."""
        xs = [l["bbox"].x1 for l in self.pages[pno]
              if l["size"] < self.body * 0.85 and abs(l["bbox"].x0 - x0) < 25]
        return max(xs) if xs else self.pright[pno]

    @staticmethod
    def _fig_matrix(page, rect):
        m = pymupdf.Matrix(2.2, 2.2)  # ~160 dpi
        for k, a in getattr(page, "_rot", {}).items():
            if pymupdf.Rect(k).contains(rect) or pymupdf.Rect(rect).contains(pymupdf.Rect(k)):
                return m.prerotate(a)
        return m

    def prerender(self):
        """Find every figure first and render them all (in parallel for big books), so build() can look them up.
        Rendering the clips of big scanned pages is the slowest step of a conversion."""
        jobs = []
        for pno, page in enumerate(self.doc):
            h = page.rect.height
            self.cur_pno = pno
            lines = [l for l in self.pages[pno] if not self.is_furniture(l, h)]
            for r in figure_regions(page, lines):
                jobs.append((pno, tuple(r), tuple(self._fig_matrix(page, r))))
        self._figs = {}
        path = self.doc.name
        n = int(os.environ.get("EBOOK_TOOLKIT_JOBS") or min(8, os.cpu_count() or 2))
        if len(jobs) >= 16 and n > 1 and path and os.path.exists(path):
            from concurrent.futures import ProcessPoolExecutor
            with ProcessPoolExecutor(n) as ex:
                for part in ex.map(_render_chunk, [[(path,) + j for j in jobs[i::n]] for i in range(n)]):
                    for key, png in part:
                        self._figs[key] = png
        else:
            for pno, r, m in jobs:
                self._figs[(pno, r)] = _render_one(self.doc, pno, r, m)

    def render_fig(self, page, rect):
        png = self._figs.get((page.number, tuple(rect)))
        if png is None:
            return None  # blank scanned page / empty box
        name = f"img{len(self.images):04d}.png"
        self.images.append((name, png))
        return name

    def render_all(self):
        """Kept for API compatibility: figures are rendered by prerender()."""

    def build(self, toc_pages):
        """Return [(chapter_title, [html blocks])]."""
        if not hasattr(self, "_figs"):
            self.prerender()
        chapters = []
        cur_title, cur = None, []
        para = None  # current open paragraph dict(text, cls)
        prev = None
        pending_bullet = False
        notes = []  # small-print notes, emitted after the paragraph they interrupt
        asides = []  # sidebar lines, emitted as a box after the paragraph they interrupt

        def unhyph(m):
            a, b = m.group(1), m.group(2)
            return a + b if self.vocab[(a + b).lower()] >= 1 and not self.vocab[b.lower()] >= 3 else m.group(0)

        pending_figs = []

        def flush():
            nonlocal para, prev
            if para and para.get("code"):
                cur.append(self.code_block(para["lines"]))
                para = None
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
            for pg in sorted({p_ for p_, _ in asides}):
                group = [l_ for p_, l_ in asides if p_ == pg]
                cur.append('<div class="aside">' + "".join(f"<p>{a}</p>" for a in self.aside_paras(group)) + "</div>")
            asides.clear()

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
                    if para is not None and not para.get("code") and not para["cls"] and not re.sub(r"<[^>]+>", "", para["text"]).rstrip().endswith(TERMINAL):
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
                if l.get("aside"):
                    asides.append((pno, l))
                    continue
                if l.get("mono") and self.code_ok and not is_cap:
                    if not (para and para.get("code")):
                        flush()
                        para = dict(code=True, lines=[])
                    para["lines"].append((pno, l["bbox"].x0, l["bbox"].y0, l["bbox"].width, l["size"], raw))
                    prev = None
                    continue
                if para and para.get("code"):
                    flush()
                t = html.escape(raw)
                if l["ital"] and not l["bold"]:
                    t = f"<i>{t}</i>"
                lvl = 0 if is_list else self.heading_level(l)
                if not lvl and not is_cap and self.is_note(l, h):
                    lp = notes[-1] if notes else None
                    if lp and lp["page"] == pno and not (self.in_note_zone(l) and NOTE_MARK.match(raw)) and not (lp["last"].endswith(TERMINAL) and not raw[:1].islower() and lp["x1"] < self.note_right(pno, lp["x0"]) - 15) and -2 <= l["bbox"].y0 - lp["y1"] < l["size"] * 0.9 \
                            and l["bbox"].x0 < lp["x1"] and not (GLOSS.match(lp["last"]) and GLOSS.match(raw) and not lp["last"].endswith(("-", ","))):
                        lp["text"] = (lp["text"][:-1] + t) if re.search(r"\w[-\u00ad]$", lp["text"]) and raw[:1].islower() else lp["text"] + " " + t
                    else:
                        notes.append(dict(text=t, page=pno, x0=l["bbox"].x0))
                    notes[-1]["x1"], notes[-1]["y1"], notes[-1]["last"] = l["bbox"].x1, l["bbox"].y1, raw
                    continue
                if lvl and self.scanned_doc and lvl < 3:
                    # OCR size jitter: a real heading on a scan has white space above and below it
                    for o in self.pages[pno]:
                        if o is l or o["size"] >= self.body * 1.25:
                            continue
                        overlap_x = min(o["bbox"].x1, l["bbox"].x1) - max(o["bbox"].x0, l["bbox"].x0) > 0
                        gap = max(o["bbox"].y0 - l["bbox"].y1, l["bbox"].y0 - o["bbox"].y1)
                        if overlap_x and gap < l["size"] * 0.8:
                            lvl = 0
                            break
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
