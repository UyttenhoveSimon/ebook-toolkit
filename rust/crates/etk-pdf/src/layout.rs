//! Figures, tables, rotated content and scanned-page detection (port of `pdf/layout.py`).
use crate::extract::PLine;
use crate::pdf::Page;
use crate::py::*;
use crate::text::wordy;
use crate::types::{Rect, Res};
use std::cell::RefCell;
use std::collections::HashMap;

/// (width, height, grey samples) of a 1/4-scale render
pub type LowRes = std::rc::Rc<(usize, usize, Vec<u8>)>;

/// Per-document caches (Python: `doc_cache`): image info and the 1/4-scale grey render of each page.
#[derive(Default)]
pub struct Cache {
    imginfo: RefCell<HashMap<usize, Vec<Rect>>>,
    lowres: RefCell<HashMap<usize, LowRes>>,
}

/// A page with its number, `page.rect` and the document caches.
pub struct Pg<'a> {
    pub page: &'a Page<'a>,
    pub pno: usize,
    pub rect: Rect,
    pub cache: &'a Cache,
}

impl Pg<'_> {
    pub fn image_info(&self) -> Res<Vec<Rect>> {
        if let Some(v) = self.cache.imginfo.borrow().get(&self.pno) {
            return Ok(v.clone());
        }
        let v = self.page.image_bboxes()?;
        self.cache.imginfo.borrow_mut().insert(self.pno, v.clone());
        Ok(v)
    }
    /// Grayscale render at 1/4 scale (one cell = 4 pt)
    pub fn lowres(&self) -> Res<LowRes> {
        if let Some(v) = self.cache.lowres.borrow().get(&self.pno) {
            return Ok(v.clone());
        }
        let pix = self
            .page
            .render([0.25, 0.0, 0.0, 0.25, 0.0, 0.0], None, true)?;
        let v = std::rc::Rc::new((
            pix.width() as usize,
            pix.height() as usize,
            pix.samples().to_vec(),
        ));
        self.cache.lowres.borrow_mut().insert(self.pno, v.clone());
        Ok(v)
    }
}

pub fn merge_rects(mut rects: Vec<Rect>, pad: f64) -> Vec<Rect> {
    let mut changed = true;
    while changed {
        changed = false;
        let mut out = vec![];
        while let Some(mut r) = rects.pop() {
            let mut grown = Rect::new(r.x0 - pad, r.y0 - pad, r.x1 + pad, r.y1 + pad);
            let mut i = 0;
            while i < rects.len() {
                if grown.intersects(&rects[i]) {
                    r = r.union(&rects.remove(i));
                    grown = Rect::new(r.x0 - pad, r.y0 - pad, r.x1 + pad, r.y1 + pad);
                    changed = true;
                } else {
                    i += 1;
                }
            }
            out.push(r);
        }
        rects = out;
    }
    rects
}

fn median_u8(v: &[u8]) -> f64 {
    median(v.iter().map(|&x| x as f64).collect())
}

/// On a scanned page, find ink (charts, diagrams, photos) not covered by prose lines.
pub fn scan_ink_regions(pg: &Pg, prose: &[&PLine], clips: &[Rect]) -> Res<Vec<Rect>> {
    let cell = 4.0;
    let lr = pg.lowres()?;
    let (w, h, buf) = (lr.0 as i64, lr.1 as i64, &lr.2);
    let mut mask = vec![false; (w * h) as usize];
    for l in prose {
        let b = l.bbox;
        for y in 0.max((b.y0 / cell) as i64 - 1)..h.min((b.y1 / cell) as i64 + 2) {
            for x in 0.max((b.x0 / cell) as i64 - 1)..w.min((b.x1 / cell) as i64 + 2) {
                mask[(y * w + x) as usize] = true;
            }
        }
    }
    let (mx, my) = ((w as f64 * 0.04) as i64, (h as f64 * 0.04) as i64);
    let (mut x0s, mut y0s, mut x1s, mut y1s) = (mx, my, w - mx, h - my);
    if !clips.is_empty() {
        let mut c = clips[0];
        for o in &clips[1..] {
            c = c.union(o);
        }
        let (dx, dy) = (c.width() * 0.04, c.height() * 0.04);
        x0s = x0s.max(((c.x0 + dx) / cell) as i64);
        y0s = y0s.max(((c.y0 + dy) / cell) as i64);
        x1s = x1s.min(((c.x1 - dx) / cell) as i64);
        y1s = y1s.min(((c.y1 - dy) / cell) as i64);
    }
    let mut region = vec![];
    let mut y = y0s;
    while y < y1s {
        let mut x = x0s;
        while x < x1s {
            region.push(buf[(y * w + x) as usize]);
            x += 2;
        }
        y += 2;
    }
    if region.is_empty() {
        region.push(255);
    }
    let paper = median_u8(&region);
    let thr = 160f64.max(205f64.min(paper - 45.0));
    let mut ink = vec![false; (w * h) as usize];
    for y in y0s..y1s {
        for x in x0s..x1s {
            let i = (y * w + x) as usize;
            if (buf[i] as f64) < thr && !mask[i] {
                ink[i] = true;
            }
        }
    }
    let mut seen = vec![false; (w * h) as usize];
    let mut out = vec![];
    for i0 in 0..(w * h) as usize {
        if !ink[i0] || seen[i0] {
            continue;
        }
        let (mut stack, mut cells) = (vec![i0], 0);
        seen[i0] = true;
        let (mut x0, mut x1, mut y0, mut y1) =
            (i0 as i64 % w, i0 as i64 % w, i0 as i64 / w, i0 as i64 / w);
        while let Some(i) = stack.pop() {
            cells += 1;
            let (x, y) = (i as i64 % w, i as i64 / w);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let (xx, yy) = (x + dx, y + dy);
                    if 0 <= xx && xx < w && 0 <= yy && yy < h {
                        let j = (yy * w + xx) as usize;
                        if ink[j] && !seen[j] {
                            seen[j] = true;
                            stack.push(j);
                        }
                    }
                }
            }
        }
        let r = Rect::new(
            x0 as f64 * cell,
            y0 as f64 * cell,
            (x1 + 1) as f64 * cell,
            (y1 + 1) as f64 * cell,
        );
        if r.width() >= 60.0 && r.height() >= 40.0 && cells >= 40 {
            out.push(r);
        }
    }
    Ok(out)
}

/// A light, uniform tint behind text (not a chart or a photo).
fn is_tint_box(pg: &Pg, r: &Rect) -> Res<bool> {
    let cell = 4.0;
    let lr = pg.lowres()?;
    let (w, h, buf) = (lr.0 as i64, lr.1 as i64, &lr.2);
    let mut vals = vec![];
    for y in 0.max((r.y0 / cell) as i64)..h.min((r.y1 / cell) as i64) {
        for x in 0.max((r.x0 / cell) as i64)..w.min((r.x1 / cell) as i64) {
            vals.push(buf[(y * w + x) as usize]);
        }
    }
    if vals.is_empty() {
        return Ok(false);
    }
    let med = median_u8(&vals);
    let every3: Vec<u8> = buf.iter().step_by(3).copied().collect();
    let paper = median_u8(&every3);
    let near = vals
        .iter()
        .filter(|&&v| (v as f64 - med).abs() <= 25.0)
        .count();
    Ok(150.0 <= med && med <= paper - 20.0 && near as f64 >= 0.75 * vals.len() as f64)
}

fn is_white(c: &Option<Vec<f32>>) -> bool {
    c.as_ref()
        .is_some_and(|c| c.iter().all(|&x| x as f64 > 0.92))
}

/// A scanned page image (possibly with margins) carrying an OCR text layer.
pub fn is_underlay(r: &Rect, lines: &[PLine], area: f64) -> bool {
    if r.area() > 0.85 * area && !lines.is_empty() {
        return true;
    }
    if r.area() < 0.3 * area || lines.len() < 3 {
        return false;
    }
    let inside = lines
        .iter()
        .filter(|l| r.contains_point((l.bbox.x0 + l.bbox.x1) / 2.0, l.cy()))
        .count();
    inside as f64 >= 0.6 * lines.len() as f64
}

pub fn scan_images(pg: &Pg, lines: &[PLine]) -> Res<Vec<Rect>> {
    let pr = pg.rect;
    let area = pr.width() * pr.height();
    Ok(pg
        .image_info()?
        .iter()
        .map(|i| i.intersect(&pr))
        .filter(|r| is_underlay(r, lines, area))
        .collect())
}

/// rotated regions found on a page: rounded rect -> rotation angle (Python: `page._rot`)
pub type RotMap = Vec<([i64; 4], i32)>;

pub fn figure_regions(pg: &Pg, lines: &[PLine]) -> Res<(Vec<Rect>, RotMap)> {
    let pr = pg.rect;
    let area = pr.width() * pr.height();
    let mut imgs = vec![];
    for i in pg.image_info()? {
        let r = i.intersect(&pr);
        if r.is_empty() || r.width() < 4.0 || r.height() < 4.0 {
            continue;
        }
        if is_underlay(&r, lines, area) {
            continue;
        }
        imgs.push(r);
    }
    let mut draws = vec![];
    for dr in pg.page.drawings()? {
        let r = dr.rect.intersect(&pr);
        if r.is_empty() {
            continue;
        }
        if dr.kind == "f" && (dr.fill.is_none() || is_white(&dr.fill)) {
            continue;
        }
        if r.area() > 0.5 * area && dr.kind == "f" {
            continue;
        }
        if r.width() < 1.0 && r.height() < 1.0 {
            continue;
        }
        draws.push(r);
    }
    let scans = if lines.is_empty() {
        vec![]
    } else {
        scan_images(pg, lines)?
    };
    let scanned = !scans.is_empty();
    if scanned {
        let prose: Vec<&PLine> = lines.iter().filter(|l| wordy(&l.text)).collect();
        draws.extend(scan_ink_regions(pg, &prose, &scans)?);
    }
    let regs = merge_rects(imgs.iter().chain(draws.iter()).copied().collect(), 6.0);
    let mut figs = vec![];
    for r in regs {
        if r.width() < 60.0 || r.height() < 40.0 {
            continue;
        }
        let has_img = imgs.iter().any(|i| r.intersects(i));
        let n_draw = draws.iter().filter(|d| r.contains(d)).count();
        let inside: Vec<&PLine> = lines.iter().filter(|l| r.contains(&l.bbox)).collect();
        let txt: usize = inside.iter().map(|l| len(&l.text)).sum();
        if scanned && !has_img {
            let prose: usize = inside
                .iter()
                .filter(|l| wordy(&l.text))
                .map(|l| len(&l.text))
                .sum();
            if r.height() < 50.0 || (prose as f64 > 0.5 * txt.max(1) as f64 && txt > 120) {
                continue;
            }
            let body = median(lines.iter().map(|l| l.size).collect());
            if !inside.is_empty()
                && inside.iter().all(|l| l.size >= body * 1.15)
                && is_tint_box(pg, &r)?
            {
                continue;
            }
            figs.push(r);
            continue;
        }
        if !has_img {
            if n_draw < 6 || txt > 40 * n_draw || txt > 900 {
                continue;
            }
        } else if txt > 900 {
            for i in &imgs {
                if r.intersects(i) && i.width() >= 60.0 && i.height() >= 40.0 {
                    figs.push(*i);
                }
            }
            continue;
        }
        figs.push(r);
    }
    // rotated (landscape) tables/figures: vertical text lines
    let rot: Vec<&PLine> = lines.iter().filter(|l| l.dir.1.abs() > 0.5).collect();
    let mut page_rot: RotMap = vec![];
    if rot.len() >= 5 {
        let mut u = rot[0].bbox;
        for l in &rot {
            u = u.union(&l.bbox);
        }
        if u.width() >= 40.0 && u.height() >= 60.0 {
            let r = Rect::new(u.x0 - 4.0, u.y0 - 4.0, u.x1 + 4.0, u.y1 + 4.0).intersect(&pr);
            figs.retain(|f| !f.intersects(&r));
            figs.push(r);
            // Counter(...).most_common(1): the most frequent value, the first seen on a tie
            let vals: Vec<i32> = rot
                .iter()
                .filter(|l| r.intersects(&l.bbox))
                .map(|l| if l.dir.1 < 0.0 { 1 } else { -1 })
                .collect();
            let d = match vals.first() {
                None => 1,
                Some(&f0) => {
                    let (np, nm) = (
                        vals.iter().filter(|&&v| v == 1).count(),
                        vals.iter().filter(|&&v| v == -1).count(),
                    );
                    if np > nm {
                        1
                    } else if nm > np {
                        -1
                    } else {
                        f0
                    }
                }
            };
            let key = [r.x0, r.y0, r.x1, r.y1].map(|x| x.round_ties_even() as i64);
            let ang = if d > 0 { -90 } else { 90 };
            match page_rot.iter_mut().find(|(k, _)| *k == key) {
                Some(e) => e.1 = ang,
                None => page_rot.push((key, ang)),
            }
        }
    }
    let hz: Vec<PLine> = lines
        .iter()
        .filter(|l| l.dir.1.abs() <= 0.5)
        .cloned()
        .collect();
    for t in table_regions(&hz) {
        if !figs.iter().any(|f| t.intersect(f).area() > 0.5 * t.area()) {
            figs.push(t);
        }
    }
    let figs = if figs.is_empty() {
        figs
    } else {
        merge_rects(figs, 2.0)
    };
    Ok((figs, page_rot))
}

re!(DIGIT, rx, r"\d");

/// Runs of >=3 tabular rows (several short cells on one baseline, or mostly numbers) -> table bbox.
pub fn table_regions(lines: &[PLine]) -> Vec<Rect> {
    let mut ls: Vec<&PLine> = lines.iter().filter(|l| !l.toc).collect();
    ls.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
    let mut rows: Vec<(f64, Vec<&PLine>)> = vec![];
    for l in ls {
        let cy = l.cy();
        match rows.last_mut() {
            Some(r) if (r.0 - cy).abs() < l.bbox.height() * 0.5 => r.1.push(l),
            _ => rows.push((cy, vec![l])),
        }
    }
    let tabular = |row: &(f64, Vec<&PLine>)| {
        let mut cells = row.1.clone();
        cells.sort_by(|a, b| a.bbox.x0.partial_cmp(&b.bbox.x0).unwrap());
        if cells.len() >= 2
            && cells.iter().all(|c| len(&c.text) <= 35)
            && cells.windows(2).all(|p| p[1].bbox.x0 - p[0].bbox.x1 > 8.0)
        {
            return true;
        }
        let joined: Vec<&str> = cells.iter().map(|c| c.text.as_str()).collect();
        let joined = joined.join(" ");
        let toks = split(&joined);
        toks.len() >= 3
            && toks.iter().filter(|t| found(&DIGIT, t)).count() as f64 >= 0.6 * toks.len() as f64
    };
    let (mut out, mut run): (Vec<Vec<usize>>, Vec<usize>) = (vec![], vec![]);
    for (i, r) in rows.iter().enumerate() {
        let tab = tabular(r);
        let maxh = r.1.iter().map(|l| l.bbox.height()).fold(f64::MIN, f64::max);
        if tab && (run.is_empty() || r.0 - rows[*run.last().unwrap()].0 < 3.0 * maxh) {
            run.push(i);
            continue;
        }
        if run.len() >= 3 {
            out.push(std::mem::take(&mut run));
        }
        run = if tab { vec![i] } else { vec![] };
    }
    if run.len() >= 3 {
        out.push(run);
    }
    let mut regs = vec![];
    for run in out {
        let mut rect = rows[run[0]].1[0].bbox;
        for &i in &run {
            for l in &rows[i].1 {
                rect = rect.union(&l.bbox);
            }
        }
        if rect.width() >= 60.0 {
            regs.push(Rect::new(
                rect.x0 - 4.0,
                rect.y0 - 4.0,
                rect.x1 + 4.0,
                rect.y1 + 4.0,
            ));
        }
    }
    regs
}
