//! Text-line extraction from PDF pages: fragments, drop caps, bullets, printed TOCs, column order
//! (port of `pdf/extract.py`).
use crate::constants::{CTRL, SYMFONT, ligs};
use crate::mu::{self, Rect, Res, TEXT_PRESERVE_IMAGES, TEXTFLAGS_DICT};
use crate::pdf::Page;
use crate::py::{self, *};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

/// A text line (the dict of the Python version). `id` stands for Python's object identity; equality is by
/// value as for dicts.
#[derive(Clone, Debug)]
pub struct PLine {
    pub id: usize,
    pub text: String,
    pub bbox: Rect,
    pub size: f64,
    pub bold: bool,
    pub ital: bool,
    pub mono: bool,
    pub block: usize,
    pub dir: (f64, f64),
    pub sp0: bool,
    pub sp1: bool,
    pub toc: bool,
    pub aside: bool,
}

impl PartialEq for PLine {
    fn eq(&self, o: &Self) -> bool {
        self.text == o.text
            && self.bbox == o.bbox
            && self.size == o.size
            && self.bold == o.bold
            && self.ital == o.ital
            && self.mono == o.mono
            && self.block == o.block
            && self.dir == o.dir
            && self.sp0 == o.sp0
            && self.sp1 == o.sp1
            && self.toc == o.toc
            && self.aside == o.aside
    }
}

impl PLine {
    pub fn hz(&self) -> bool {
        self.dir.1.abs() <= 0.5
    }
    pub fn cy(&self) -> f64 {
        (self.bbox.y0 + self.bbox.y1) / 2.0
    }
}

pub fn new_id() -> usize {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

re!(DIGITS, rx, r"\d+");
/// `re.sub(r"\d+", "#", s.strip().lower())`
pub fn norm_key(s: &str) -> String {
    sub(&DIGITS, "#", &strip(s).to_lowercase())
}

re!(LEADER_NUM, rx, r"(\d{1,4}|\b[ivxlc]{1,7})\s*$");
/// Remove a trailing dot leader (+ page number) without regex backtracking.
pub fn strip_leader(t: &str) -> String {
    let u = sub(&LEADER_NUM, "", t.trim_end_matches(pystr::c_isspace));
    let u = u.trim_end_matches(pystr::c_isspace);
    let core = u.trim_end_matches(['.', ' ']);
    if u[core.len()..].matches('.').count() >= 3 {
        core.to_string()
    } else {
        t.to_string()
    }
}

/// Re-join fragments the PDF stored separately on one baseline (drop caps, line-end words).
pub fn merge_baseline(mut lines: Vec<PLine>) -> Vec<PLine> {
    let mut alive = vec![true; lines.len()];
    let mut order: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].hz()).collect();
    order.sort_by(|&a, &b| lines[a].bbox.x0.partial_cmp(&lines[b].bbox.x0).unwrap());
    for &l in &order {
        if !alive[l] {
            continue;
        }
        for &o in &order {
            if o == l || !alive[o] || !alive[l] {
                continue;
            }
            let (a, b) = if lines[l].bbox.x0 <= lines[o].bbox.x0 {
                (l, o)
            } else {
                (o, l)
            };
            let (la, lb) = (&lines[a], &lines[b]);
            let (ha, hb) = (la.bbox.height(), lb.bbox.height());
            let (cya, cyb) = (la.cy(), lb.cy());
            let ov = la.bbox.y1.min(lb.bbox.y1) - la.bbox.y0.max(lb.bbox.y0);
            if ov < 0.5 * ha.min(hb) || (cya - cyb).abs() > 0.5 * ha.max(hb) {
                continue;
            }
            let gap = lb.bbox.x0 - la.bbox.x1;
            if gap < -2.0 || gap > (0.8 * la.size.max(lb.size)).min(7.0) {
                continue;
            }
            if split(&la.text).len().min(split(&lb.text).len()) > 3 && gap > 1.0 {
                continue;
            }
            let sep = if la.sp1 || lb.sp0 {
                " "
            } else if (py::len(&la.text) == 1 && isalpha(&la.text) && isupper(&la.text))
                || gap < 0.15 * la.size.min(lb.size)
            {
                ""
            } else {
                " "
            };
            let main = if py::len(&la.text) >= py::len(&lb.text) {
                a
            } else {
                b
            };
            let (msize, mbold, mital, mblock) = (
                lines[main].size,
                lines[main].bold,
                lines[main].ital,
                lines[main].block,
            );
            let lb = lines[b].clone();
            let la = &mut lines[a];
            la.text = strip(&format!("{}{sep}{}", la.text, lb.text)).to_string();
            la.bbox = la.bbox.union(&lb.bbox);
            la.sp1 = lb.sp1;
            (la.size, la.bold, la.ital, la.block) = (msize, mbold, mital, mblock);
            la.mono = la.mono && lb.mono;
            alive[b] = false;
            if b == l {
                break;
            }
        }
    }
    lines
        .into_iter()
        .zip(alive)
        .filter(|(_, a)| *a)
        .map(|(l, _)| l)
        .collect()
}

fn single_cap(t: &str) -> bool {
    py::len(t) == 1 && isalpha(t) && isupper(t)
}

pub fn merge_dropcaps(mut lines: Vec<PLine>) -> Vec<PLine> {
    let hs: Vec<f64> = lines.iter().map(|x| x.bbox.height()).collect();
    let med = if hs.is_empty() { 10.0 } else { median(hs) };
    let caps: Vec<usize> = (0..lines.len())
        .filter(|&i| single_cap(&lines[i].text) && lines[i].bbox.height() >= 1.6 * med)
        .collect();
    for c in caps {
        let cb = lines[c].bbox;
        let csize = lines[c].size;
        let mut best: Option<usize> = None;
        for (i, l) in lines.iter().enumerate() {
            if i != c
                && first(&l.text, pystr::c_isalpha)
                && !first(&l.text, pystr::c_isupper)
                && (0.0..=2.5 * csize / 3.0 + 6.0).contains(&(l.bbox.x0 - cb.x1))
                && cb.y0 - 6.0 <= l.bbox.y0
                && l.bbox.y0 <= cb.y0 + cb.height() * 0.5
                && best.is_none_or(|b| l.bbox.y0 < lines[b].bbox.y0)
            {
                best = Some(i);
            }
        }
        if let Some(t) = best {
            lines[t].text = format!("{}{}", lines[c].text, lines[t].text);
            lines[c].text.clear();
        }
    }
    lines.retain(|l| !l.text.is_empty());
    lines
}

re!(
    MONOFONT,
    rx,
    r"(?i)Mono|Courier|Consol|Code|Anonymous|Menlo|Inconsolata|Typewriter|LetterGothic|Lucida ?Console|DejaVuSansM"
);
re!(
    MATHFONT,
    rx,
    r"(?i)MTSY|MTMI|CMSY|CMMI|Math|Symbol|MT ?Extra|Euclid"
);
re!(
    TEXTFONT,
    rx,
    r"(?i)Times|Georgia|Helvetica|Arial|Century|Caledonia|Garamond|Minion|Palatino|Book|Roman|Regular|Serif|Sans|Calibri|Cambria|Verdana|Baskerville|Caslon|Bembo|Sabon|Utopia|Charter|Janson|Plantin"
);
re!(SUBSET, rx, r"^[A-Z]{6}\+");
re!(FAMSPLIT, rx, r"[-,+]");
re!(ORNAMENT, rxf, r"\s*(\S)(?:\s*\1){5,}\s*");
re!(WS, rx, r"\s+");
re!(LIGSPACE, rx, r"(ﬃ|ﬄ|ﬁ|ﬂ|ﬀ) (?=[a-zà-ÿ])");
re!(BULLETGLYPH, rx, r"^[■□▪●◆♦➢➤✓✔·∙◦‣]\s*");
re!(TOCNUM, rx, r"\s\d{1,4}$");
re!(TOCNUM_STRIP, rx, r"\s+\d{1,4}$");
re!(ONLY_NUMS, rxf, r"[\d .]+");

fn family(font: &str) -> String {
    let f = sub(&SUBSET, "", font);
    let first = FAMSPLIT.split(&f).next().and_then(|r| r.ok()).unwrap_or("");
    first.replace("MT", "").replace("PS", "").to_lowercase()
}

/// Return text lines with geometry and font info.
pub fn page_lines(page: &Page<'_>) -> Res<Vec<PLine>> {
    let rect = page.bound();
    let blocks = page.text_dict(TEXTFLAGS_DICT & !TEXT_PRESERVE_IMAGES, true)?;
    Ok(lines_from_blocks(blocks, rect))
}

/// The text lines of a page from its text blocks (`page.get_text("dict", sort=True)` order), whatever engine
/// extracted them; `rect` is the page rectangle.
pub fn lines_from_blocks(blocks: Vec<mu::Block>, rect: Rect) -> Vec<PLine> {
    let mut out = vec![];
    for (bi, b) in blocks.into_iter().enumerate() {
        for mut ln in b.lines {
            for s in ln.spans.iter_mut() {
                let t: String = s
                    .text
                    .chars()
                    .map(|c| if pystr::unassigned(c) { ' ' } else { c })
                    .collect();
                let mut t = sub(&CTRL, "", &t);
                if found(&SYMFONT, &s.font) && !strip(&t).is_empty() {
                    t = "• ".into();
                }
                s.text = t;
            }
            let sp = &mut ln.spans;
            let nxt = sp
                .iter()
                .skip(1)
                .find(|s| !strip(&s.text).is_empty())
                .cloned();
            if let Some(nxt) = nxt {
                let ch = strip(&sp[0].text).to_string();
                if py::len(&ch) == 1
                    && first(&sp[1].text, pystr::c_isspace)
                    && family(&sp[0].font) != family(&nxt.font)
                    && (sp[0].size - nxt.size).abs() <= 0.2 * nxt.size
                    && !isdigit(&ch)
                    && !",.;:=+-–—()[]/'\"’".contains(ch.as_str())
                    && !found(&MATHFONT, &nxt.font)
                    && !(isalpha(&ch) && found(&TEXTFONT, &sp[0].font))
                {
                    sp[0].text = "•".into();
                }
            }
            let spans: Vec<&mu::Span> = ln
                .spans
                .iter()
                .filter(|s| !strip(&s.text).is_empty())
                .collect();
            let joined_nonempty: String = spans.iter().map(|s| s.text.as_str()).collect();
            if spans.is_empty() || found(&ORNAMENT, &joined_nonempty) {
                continue;
            }
            let raw: String = ln.spans.iter().map(|s| s.text.as_str()).collect();
            let text = strip(&sub(&WS, " ", &raw)).to_string();
            let text = sub(&LIGSPACE, r"\1", &text);
            let text = ligs(&text);
            let text = sub(&BULLETGLYPH, "• ", &text);
            let size = spans.iter().map(|s| s.size).fold(f64::MIN, f64::max);
            let plain: Vec<&&mu::Span> =
                spans.iter().filter(|s| !found(&SYMFONT, &s.font)).collect();
            let spans: Vec<&mu::Span> = if plain.is_empty() {
                spans
            } else {
                plain.into_iter().copied().collect()
            };
            let mono = spans
                .iter()
                .all(|s| s.flags & 8 != 0 || found(&MONOFONT, &s.font));
            let bold = spans
                .iter()
                .all(|s| s.font.contains("Bold") || s.flags & 16 != 0);
            let ital = spans
                .iter()
                .all(|s| s.font.contains("Italic") || s.flags & 2 != 0);
            out.push(PLine {
                id: new_id(),
                text,
                bbox: ln.bbox,
                size: round1(size),
                bold,
                ital,
                mono,
                block: bi,
                dir: ln.dir,
                sp0: first(&raw, pystr::c_isspace),
                sp1: raw.chars().last().is_some_and(pystr::c_isspace),
                toc: false,
                aside: false,
            });
        }
    }
    let out = merge_baseline(out);
    let out = merge_dropcaps(out);
    // attach free-standing bullet glyphs to the text line on the same baseline
    let is_b = |l: &PLine| l.text == "•" || l.text == "• ";
    let bullets: Vec<PLine> = out.iter().filter(|l| is_b(l)).cloned().collect();
    let mut rest: Vec<PLine> = out.into_iter().filter(|l| !is_b(l)).collect();
    for bl in bullets {
        let cy = bl.cy();
        let mut tgt: Option<usize> = None;
        for (i, l) in rest.iter().enumerate() {
            if l.bbox.x0 >= bl.bbox.x0 - 1.0 && l.bbox.y0 - 3.0 <= cy && cy <= l.bbox.y1 + 3.0 {
                let key = ((l.cy() - cy).abs(), l.bbox.x0);
                if tgt.is_none_or(|t| key < ((rest[t].cy() - cy).abs(), rest[t].bbox.x0)) {
                    tgt = Some(i);
                }
            }
        }
        match tgt {
            Some(t) => {
                if !rest[t].text.starts_with('•') {
                    rest[t].text = format!("• {}", rest[t].text);
                }
            }
            None => {
                let pos = rest
                    .iter()
                    .position(|l| l.bbox.y0 > bl.bbox.y0)
                    .unwrap_or(rest.len());
                rest.insert(pos, bl);
            }
        }
    }
    // the PDF's printed table of contents: drop dot leaders and page numbers
    let toc_like = rest
        .iter()
        .filter(|l| strip_leader(&l.text) != l.text || found(&TOCNUM, &l.text))
        .count();
    if !rest.is_empty() && toc_like as f64 >= 5f64.max(rest.len() as f64 * 0.4) {
        for l in rest.iter_mut() {
            let t = strip_leader(&l.text);
            let t = sub(&TOCNUM_STRIP, "", &t);
            l.text = strip(&t).to_string();
            l.toc = true;
        }
        rest.retain(|l| !l.text.is_empty() && !found(&ONLY_NUMS, &l.text));
    }
    order_columns(rest, rect)
}

/// Column order per horizontal band: a magazine page often has a full-width top band above its columns.
pub fn order_columns(lines: Vec<PLine>, rect: Rect) -> Vec<PLine> {
    let mut hz: Vec<&PLine> = lines.iter().filter(|l| l.hz()).collect();
    hz.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
    if hz.len() >= 12 {
        let mut hs: Vec<f64> = hz.iter().map(|l| l.bbox.height()).collect();
        hs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let gap = 1.6 * hs[hs.len() / 2];
        let (mut bands, mut cur, mut bottom): (Vec<Vec<PLine>>, Vec<PLine>, f64) =
            (vec![], vec![], 0.0);
        for l in hz {
            if !cur.is_empty() && l.bbox.y0 - bottom > gap {
                bands.push(std::mem::take(&mut cur));
            }
            cur.push(l.clone());
            bottom = if cur.len() > 1 {
                bottom.max(l.bbox.y1)
            } else {
                l.bbox.y1
            };
        }
        bands.push(cur);
        if bands.len() > 1 {
            let parts: Vec<(Vec<PLine>, bool)> = bands
                .into_iter()
                .map(|b| order_band(b, rect, 0, 0.0))
                .collect();
            if parts.iter().any(|p| p.1) {
                let mut out: Vec<PLine> = parts.into_iter().flat_map(|p| p.0).collect();
                out.extend(lines.iter().filter(|l| !l.hz()).cloned());
                return out;
            }
        }
    }
    order_band(lines, rect, 0, 0.0).0
}

fn xmax(v: &[PLine]) -> f64 {
    v.iter().map(|l| l.bbox.x1).fold(f64::MIN, f64::max)
}
fn xmin(v: &[PLine]) -> f64 {
    v.iter().map(|l| l.bbox.x0).fold(f64::MAX, f64::min)
}
fn ymax(v: &[PLine]) -> f64 {
    v.iter().map(|l| l.bbox.y1).fold(f64::MIN, f64::max)
}
fn ymin(v: &[PLine]) -> f64 {
    v.iter().map(|l| l.bbox.y0).fold(f64::MAX, f64::min)
}

/// Two text columns: read the left column, then the right one. Returns the lines and whether the order
/// changed (Python: `result is not lines`).
fn order_band(lines: Vec<PLine>, rect: Rect, depth: usize, origin: f64) -> (Vec<PLine>, bool) {
    let hz: Vec<PLine> = lines.iter().filter(|l| l.hz()).cloned().collect();
    if hz.len() < 12 {
        return (lines, false);
    }
    let w = rect.width();
    let lo_x = (origin + w * 0.2) as i64;
    let hi_x = (origin + w * 0.8) as i64;
    let mut xs: Vec<i64> = (lo_x..=hi_x).collect();
    xs.sort_by(|a, b| {
        ((*a as f64) - origin - w / 2.0)
            .abs()
            .partial_cmp(&(((*b as f64) - origin - w / 2.0).abs()))
            .unwrap()
    });
    for x in xs {
        let x = x as f64;
        let cross: Vec<PLine> = hz
            .iter()
            .filter(|l| l.bbox.x0 < x && x < l.bbox.x1)
            .cloned()
            .collect();
        let mut left: Vec<PLine> = hz.iter().filter(|l| l.bbox.x1 <= x).cloned().collect();
        let mut right: Vec<PLine> = hz.iter().filter(|l| l.bbox.x0 >= x).cloned().collect();
        if left.len().min(right.len()) < 4 {
            continue;
        }
        let (mut head, mut tail) = (cross.clone(), vec![]);
        let lr: Vec<PLine> = left.iter().chain(right.iter()).cloned().collect();
        if !cross.is_empty() && ymax(&cross) > ymin(&lr) + 1.0 {
            let mut cs = cross.clone();
            cs.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
            let bounds: Vec<f64> = std::iter::once(-1e9)
                .chain(cs.iter().map(|l| l.bbox.y1))
                .collect();
            let ends: Vec<f64> = cs
                .iter()
                .map(|l| l.bbox.y0)
                .chain(std::iter::once(1e9))
                .collect();
            let cols = &lr;
            let count = |i: usize| {
                cols.iter()
                    .filter(|l| bounds[i] - 1.0 <= l.bbox.y0 && l.bbox.y1 <= ends[i] + 1.0)
                    .count()
            };
            let mut k = 0;
            for i in 1..ends.len() {
                if count(i) > count(k) {
                    k = i;
                }
            }
            let (gtop, gbot) = (bounds[k] - 1.0, ends[k] + 1.0);
            let strays: Vec<PLine> = cols
                .iter()
                .filter(|l| !(gtop <= l.bbox.y0 && l.bbox.y1 <= gbot))
                .cloned()
                .collect();
            let tw = xmax(&hz) - xmin(&hz);
            if (cross.iter().filter(|l| l.bbox.width() >= 0.7 * tw).count() as f64)
                < 0.75 * cross.len() as f64
                || cross.len() < 3
                || strays.iter().filter(|l| right.contains(l)).count() > 1
                || strays.len() > cross.len()
            {
                continue;
            }
            left.retain(|l| !strays.contains(l));
            right.retain(|l| !strays.contains(l));
            if left.len().min(right.len()) < 4 {
                continue;
            }
            if (xmax(&left) - xmin(&left)).min(xmax(&right) - xmin(&right)) < 0.3 * tw {
                continue;
            }
            let cands: Vec<PLine> = cross.iter().chain(strays.iter()).cloned().collect();
            head = cands
                .iter()
                .filter(|l| l.bbox.y0 < gtop + 1.0)
                .cloned()
                .collect();
            tail = cands
                .into_iter()
                .filter(|l| l.bbox.y0 >= gtop + 1.0)
                .collect();
        }
        let lw = xmax(&left) - xmin(&left);
        let rw = xmax(&right) - xmin(&right);
        let (nl, nr) = (left.len() as f64, right.len() as f64);
        let few = nl.min(nr) < 0.4 * nl.max(nr);
        let mut aside_left = None;
        if few && lw.min(rw) < 0.6 * lw.max(rw) {
            let (narrow, nw, is_left) = if lw < rw {
                (&left, lw, true)
            } else {
                (&right, rw, false)
            };
            if nw < 0.1 * w || lw.max(rw) < 0.45 * w || narrow.len() < 4 {
                continue;
            }
            aside_left = Some(is_left);
        } else if few
            || left.len() < 6
            || right.len() < 6
            || lw.min(rw) < 0.1 * w
            || !(texty(&left) && texty(&right))
        {
            continue;
        }
        let lo = ymin(&left).max(ymin(&right));
        let hi = ymax(&left).min(ymax(&right));
        if let Some(is_left) = aside_left {
            let aside = if is_left { &left } else { &right };
            let ah = ymax(aside) - ymin(aside);
            if hi - lo < 0.8 * ah {
                continue;
            }
        } else {
            let all: Vec<PLine> = left.iter().chain(right.iter()).cloned().collect();
            if hi - lo < 0.5 * (ymax(&all) - ymin(&all)) {
                continue;
            }
        }
        let others: Vec<PLine> = lines.iter().filter(|l| !hz.contains(l)).cloned().collect();
        let mut out = rows(head);
        if let Some(is_left) = aside_left {
            let (mut aside, main) = if is_left {
                (left, right)
            } else {
                (right, left)
            };
            for l in aside.iter_mut() {
                l.aside = true;
            }
            out.extend(sub_columns(main, depth));
            out.extend(rows(aside));
        } else {
            out.extend(sub_columns(left, depth));
            out.extend(sub_columns(right, depth));
        }
        out.extend(rows(tail));
        out.extend(others);
        return (out, true);
    }
    (lines, false)
}

/// Prose or index entries, not the cells of a numeric table.
fn texty(lines: &[PLine]) -> bool {
    let t: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    let t = t.join(" ");
    let letters = t.chars().filter(|&c| pystr::c_isalpha(c)).count();
    let digits = t.chars().filter(|&c| pystr::c_isdigit(c)).count();
    let words: usize = lines.iter().map(|l| split(&l.text).len()).sum();
    words as f64 / lines.len() as f64 >= 1.8 && letters > digits
}

/// Reading order of lines that share no column: top to bottom, and left to right inside a row.
pub fn rows(mut lines: Vec<PLine>) -> Vec<PLine> {
    lines.sort_by(|a, b| a.cy().partial_cmp(&b.cy()).unwrap());
    let (mut out, mut row): (Vec<PLine>, Vec<PLine>) = (vec![], vec![]);
    let flush = |row: &mut Vec<PLine>, out: &mut Vec<PLine>| {
        let mut r = std::mem::take(row);
        r.sort_by(|a, b| a.bbox.x0.partial_cmp(&b.bbox.x0).unwrap());
        out.extend(r);
    };
    for l in lines {
        if let Some(r0) = row.first()
            && (l.cy() - r0.cy()).abs() > 0.5 * l.bbox.height().min(r0.bbox.height())
        {
            flush(&mut row, &mut out);
        }
        row.push(l);
    }
    flush(&mut row, &mut out);
    out
}

/// Order one side of a gutter, looking for further columns inside it (three-column magazines).
fn sub_columns(lines: Vec<PLine>, depth: usize) -> Vec<PLine> {
    let lines = rows(lines);
    if depth >= 2 || lines.len() < 12 {
        return lines;
    }
    let (x0, x1) = (xmin(&lines), xmax(&lines));
    order_band(lines, Rect::new(x0, 0.0, x1, 1.0), depth + 1, x0).0
}
