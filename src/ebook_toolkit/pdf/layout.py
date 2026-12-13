"""Figures, tables, rotated content and scanned-page detection."""
import collections
import re
import statistics

import pymupdf

from .extract import image_info, lowres
from .text import wordy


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
    # ink threshold relative to the paper tone: thin chart lines get lighter at 1/4 scale,
    # yellowed paper gets darker; stay well below the page's median tone
    region = [buf[y * w + x] for y in range(y0s, y1s, 2) for x in range(x0s, x1s, 2)] or [255]
    paper = statistics.median(region)
    thr = max(160, min(205, paper - 45))
    ink = [False] * (w * h)
    for y in range(y0s, y1s):
        for x in range(x0s, x1s):
            i = y * w + x
            if buf[i] < thr and not mask[i]:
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


def _is_tint_box(page, r, cell=4.0):
    """A light, uniform tint behind text (not a chart or a photo)."""
    w, h, buf = lowres(page)
    vals = [buf[y * w + x] for y in range(max(0, int(r.y0 / cell)), min(h, int(r.y1 / cell)))
            for x in range(max(0, int(r.x0 / cell)), min(w, int(r.x1 / cell)))]
    if not vals:
        return False
    med = statistics.median(vals)
    paper = statistics.median(buf[::3])
    # a tint is darker than the paper but still light; a chart on plain paper has the paper's tone
    return 150 <= med <= paper - 20 and sum(1 for v in vals if abs(v - med) <= 25) >= 0.75 * len(vals)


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
        fill, _stroke = dr.get("fill"), dr.get("color")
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
        draws += scan_ink_regions(page, [l for l in lines if wordy(l["text"])], scans)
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
            prose = sum(len(l["text"]) for l in inside if wordy(l["text"]))
            if r.height < 50 or prose > 0.5 * max(txt, 1) and txt > 120:
                continue
            body = statistics.median(l["size"] for l in lines)
            if inside and all(l["size"] >= body * 1.15 for l in inside) and _is_tint_box(page, r):
                continue  # shaded box around a title: keep the title as text (and as a heading)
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
    page._rot = page_rot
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
