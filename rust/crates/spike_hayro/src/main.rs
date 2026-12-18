//! Prototype: can hayro (pure Rust, Apache/MIT) replace MuPDF (AGPL) in etk-pdf?
//! For each PDF, runs both engines and compares what the converter reads: text lines
//! (`etk_pdf::extract::page_lines` on MuPDF vs `lines_from_blocks` on hayro's blocks, see `hy.rs`), drawings,
//! image boxes, page boxes and rotation, the TOC, and renders, with timings.
//! usage: spike_hayro PDF...  (DBG=1 mismatched lines and TOCs, DRAWDBG=1 drawings, NORENDER=1 skips renders,
//! PER_RUN=1 starts a "text object" at every Tj/TJ instead of only at the page start)
//! Results on the 100-PDF corpus: docs/hayro.md.
mod hy;

use etk_pdf::mu::Rect;
use hayro::hayro_interpret::{InterpreterCache, InterpreterSettings};
use hayro::hayro_syntax::Pdf;
use std::time::{Duration, Instant};

/// How many of `a` have a partner in `b` (same key, boxes within 1 pt), each partner used once
fn matched<K: PartialEq>(a: &[(K, Rect)], b: &[(K, Rect)]) -> usize {
    let mut used = vec![false; b.len()];
    let close = |x: &Rect, y: &Rect| {
        (x.x0 - y.x0).abs() < 1.0
            && (x.y0 - y.y0).abs() < 1.0
            && (x.x1 - y.x1).abs() < 1.0
            && (x.y1 - y.y1).abs() < 1.0
    };
    let mut n = 0;
    for (k, r) in a {
        if let Some(j) = (0..b.len()).find(|&j| !used[j] && b[j].0 == *k && close(r, &b[j].1)) {
            used[j] = true;
            n += 1;
        }
    }
    n
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Default)]
struct Tot {
    pages: usize,
    words_mu: usize,
    words_matched: usize,
    lines_mu: usize,
    lines_exact: usize,
    flag_ok: usize,
    size_err: f64,
    bbox_err: f64,
    fffd: usize,
    draws_mu: usize,
    draws_ok: usize,
    draws_hy: usize,
    imgs_mu: usize,
    imgs_ok: usize,
    imgs_hy: usize,
    bound_ok: usize,
    rot_ok: usize,
    toc_ok: usize,
    toc_n: usize,
    docs: usize,
    t_mu_text: Duration,
    t_hy_text: Duration,
    t_mu_render: Duration,
    t_hy_render: Duration,
    rendered: usize,
    pix_diff: f64,
}

impl Tot {
    fn add(&mut self, t: &Tot) {
        macro_rules! a { ($($f:ident),*) => { $( self.$f += t.$f; )* } }
        a!(
            pages,
            words_mu,
            words_matched,
            lines_mu,
            lines_exact,
            flag_ok,
            size_err,
            bbox_err,
            fffd,
            draws_mu,
            draws_ok,
            draws_hy,
            imgs_mu,
            imgs_ok,
            imgs_hy,
            bound_ok,
            rot_ok,
            toc_ok,
            toc_n,
            docs,
            t_mu_text,
            t_hy_text,
            t_mu_render,
            t_hy_render,
            rendered,
            pix_diff
        );
    }
    fn line(&self, name: &str) -> String {
        let pc = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
        format!(
            "{name:40} pages={:5} words={:6.2}% lines={:6.2}% flags={:5.1}% size±{:.2} bbox±{:4.2} fffd={:4} draws={:5.1}% (+{}) imgs={:5.1}% (+{}) bound={:5.1}% rot={:5.1}% toc={}/{} text mu={:.1}s hy={:.1}s render mu={:.1}s hy={:.1}s pix={:.2}",
            self.pages,
            pc(self.words_matched, self.words_mu),
            pc(self.lines_exact, self.lines_mu),
            pc(self.flag_ok, self.lines_exact),
            self.size_err / self.lines_exact.max(1) as f64,
            self.bbox_err / self.lines_exact.max(1) as f64,
            self.fffd,
            pc(self.draws_ok, self.draws_mu),
            self.draws_hy.saturating_sub(self.draws_ok),
            pc(self.imgs_ok, self.imgs_mu),
            self.imgs_hy.saturating_sub(self.imgs_ok),
            pc(self.bound_ok, self.pages),
            pc(self.rot_ok, self.pages),
            self.toc_ok,
            self.toc_n,
            self.t_mu_text.as_secs_f64(),
            self.t_hy_text.as_secs_f64(),
            self.t_mu_render.as_secs_f64(),
            self.t_hy_render.as_secs_f64(),
            self.pix_diff / self.rendered.max(1) as f64,
        )
    }
}

fn main() {
    let per_run = std::env::var("PER_RUN").is_ok();
    let dbg = std::env::var("DBG").is_ok();
    let mut all = Tot::default();
    for path in std::env::args().skip(1) {
        let mut t = Tot::default();
        let Ok(doc) = mupdf::Document::open(path.as_str()) else {
            continue;
        };
        let data = std::fs::read(&path).unwrap();
        let Ok(pdf) = Pdf::new(data) else {
            println!("{path}: hayro cannot open");
            continue;
        };
        let pages = pdf.pages();
        let n = doc.page_count().unwrap() as usize;
        if pages.len() != n {
            println!("{path}: page count mu={n} hayro={}", pages.len());
            continue;
        }
        t.docs = 1;
        let mtoc = etk_pdf::convert::get_toc(&doc).unwrap_or_default();
        let htoc = hy::toc(&pdf);
        t.toc_n = (!mtoc.is_empty()) as usize;
        t.toc_ok = (!mtoc.is_empty() && mtoc == htoc) as usize;
        if mtoc != htoc && dbg {
            let k = mtoc
                .iter()
                .zip(&htoc)
                .position(|(a, b)| a != b)
                .unwrap_or(mtoc.len().min(htoc.len()));
            eprintln!(
                "TOC n={}/{} first diff {:?} vs {:?}",
                mtoc.len(),
                htoc.len(),
                mtoc.get(k),
                htoc.get(k)
            );
        }
        let cache = InterpreterCache::new();
        let rcache = hayro::RenderCache::new();
        let mut shown = 0;
        for pno in 0..n {
            let page = doc.load_page(pno as i32).unwrap();
            let hp = &pages[pno];
            t.pages += 1;
            let (mb, hb) = (etk_pdf::mu::bound(&page), hy::bound(hp));
            t.bound_ok += ((mb.x0 - hb.x0).abs() < 0.01
                && (mb.y0 - hb.y0).abs() < 0.01
                && (mb.x1 - hb.x1).abs() < 0.01
                && (mb.y1 - hb.y1).abs() < 0.01) as usize;
            if (mb.x1 - hb.x1).abs() >= 0.01 && dbg && shown < 3 {
                eprintln!("p{pno} bound mu={mb:?} hy={hb:?}");
            }
            t.rot_ok += (etk_pdf::mu::rotation(&page) == hy::rotation(hp)) as usize;
            let t0 = Instant::now();
            let mu = etk_pdf::extract::page_lines(&page).unwrap();
            t.t_mu_text += t0.elapsed();
            let t0 = Instant::now();
            let dev = hy::run(hp, &cache, per_run);
            let hy = etk_pdf::extract::lines_from_blocks(hy::text_dict(&dev, true), hy::bound(hp));
            t.t_hy_text += t0.elapsed();
            t.fffd += hy
                .iter()
                .map(|l| l.text.matches('\u{fffd}').count())
                .sum::<usize>();
            let words = |v: &[etk_pdf::extract::PLine]| -> Vec<String> {
                v.iter()
                    .flat_map(|l| {
                        norm(&l.text)
                            .split(' ')
                            .map(String::from)
                            .collect::<Vec<_>>()
                    })
                    .filter(|w| !w.is_empty())
                    .collect()
            };
            let (wm, wh) = (words(&mu), words(&hy));
            t.words_mu += wm.len();
            t.words_matched += etk_core::difflib::SequenceMatcher::new(&wm, &wh)
                .get_matching_blocks()
                .iter()
                .map(|b| b.2)
                .sum::<usize>();
            let mut used = vec![false; hy.len()];
            for l in &mu {
                if norm(&l.text).is_empty() {
                    continue;
                }
                t.lines_mu += 1;
                match (0..hy.len()).find(|&j| !used[j] && hy[j].text == l.text) {
                    Some(j) => {
                        used[j] = true;
                        t.lines_exact += 1;
                        let o = &hy[j];
                        t.flag_ok +=
                            (o.bold == l.bold && o.ital == l.ital && o.mono == l.mono) as usize;
                        t.size_err += (o.size - l.size).abs();
                        t.bbox_err += [
                            o.bbox.x0 - l.bbox.x0,
                            o.bbox.y0 - l.bbox.y0,
                            o.bbox.x1 - l.bbox.x1,
                            o.bbox.y1 - l.bbox.y1,
                        ]
                        .iter()
                        .map(|d| d.abs())
                        .sum::<f64>()
                            / 4.0;
                    }
                    None if dbg && shown < 8 => {
                        shown += 1;
                        let near: Vec<&str> = hy
                            .iter()
                            .filter(|o| (o.bbox.y0 - l.bbox.y0).abs() < 3.0)
                            .map(|o| o.text.as_str())
                            .collect();
                        eprintln!(
                            "p{pno} MU {:?} {:?}\n    HY {:?}",
                            l.text,
                            [l.bbox.x0 as i32, l.bbox.y0 as i32, l.bbox.x1 as i32],
                            near
                        );
                    }
                    None => {}
                }
            }
            // drawings and images, as the converter reads them
            // what the converter reads: the kind and whether the fill is missing, empty or white (layout::is_white)
            let key = |k: &'static str, f: &Option<Vec<f32>>| {
                (
                    k,
                    f.as_ref()
                        .map(|v| (v.is_empty(), v.iter().all(|&x| x as f64 > 0.92))),
                )
            };
            let md: Vec<_> = etk_pdf::mu::drawings(&page)
                .unwrap_or_default()
                .into_iter()
                .map(|d| (key(d.kind, &d.fill), d.rect))
                .collect();
            let hd: Vec<_> = dev
                .draws
                .iter()
                .map(|d| (key(d.kind, &d.fill), d.rect))
                .collect();
            t.draws_mu += md.len();
            t.draws_hy += hd.len();
            t.draws_ok += matched(&md, &hd);
            let mi: Vec<((), Rect)> = etk_pdf::mu::image_bboxes(&page)
                .unwrap_or_else(|e| {
                    if dbg {
                        eprintln!("p{pno} image_bboxes: {e}");
                    }
                    vec![]
                })
                .into_iter()
                .map(|r| ((), r))
                .collect();
            let hi: Vec<((), Rect)> = dev.images.iter().map(|r| ((), *r)).collect();
            t.imgs_mu += mi.len();
            t.imgs_hy += hi.len();
            t.imgs_ok += matched(&mi, &hi);
            if dbg && matched(&mi, &hi) != mi.len() && shown < 8 {
                shown += 1;
                eprintln!(
                    "p{pno} imgs mu={:?} hy={:?}",
                    mi.iter().map(|x| x.1).take(2).collect::<Vec<_>>(),
                    hi.iter().map(|x| x.1).take(2).collect::<Vec<_>>()
                );
            }
            if std::env::var("DRAWDBG").is_ok() && matched(&md, &hd) != md.len() && shown < 6 {
                shown += 1;
                let un = |a: &[(_, Rect)], b: &[(_, Rect)]| -> Vec<String> {
                    a.iter()
                        .filter(|x| matched(std::slice::from_ref(*x), b) == 0)
                        .take(3)
                        .map(|x| format!("{:?}", x))
                        .collect()
                };
                eprintln!(
                    "p{pno} only mu={:?}\n   only hy={:?}",
                    un(&md, &hd),
                    un(&hd, &md)
                );
            }
            if dbg && (md.len() != hd.len() || mi.len() != hi.len()) && shown < 8 {
                shown += 1;
                eprintln!(
                    "p{pno} draws mu={} hy={} ok={} imgs mu={} hy={} ok={}",
                    md.len(),
                    hd.len(),
                    matched(&md, &hd),
                    mi.len(),
                    hi.len(),
                    matched(&mi, &hi)
                );
            }
            if pno % 10 == 0 && std::env::var("NORENDER").is_err() {
                let t0 = Instant::now();
                let pm = etk_pdf::mu::render(&page, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0], None, false)
                    .unwrap();
                t.t_mu_render += t0.elapsed();
                let t0 = Instant::now();
                let ps = hayro::PixmapSettings {
                    x_scale: 2.0,
                    y_scale: 2.0,
                    bg_color: hayro::vello_cpu::color::palette::css::WHITE,
                };
                let hpx = hayro::render(
                    hp,
                    &rcache,
                    &InterpreterSettings::default(),
                    &hayro::RenderSettings::default(),
                    &ps,
                );
                t.t_hy_render += t0.elapsed();
                let (mw, mh) = (pm.width() as usize, pm.height() as usize);
                let (hw, hh) = (hpx.width() as usize, hpx.height() as usize);
                let (s, hd) = (pm.samples(), hpx.data_as_u8_slice());
                let (cw, ch) = (mw.min(hw), mh.min(hh));
                let mut d = 0u64;
                for y in 0..ch {
                    for x in 0..cw {
                        for k in 0..3 {
                            d += (s[(y * mw + x) * 3 + k] as i64 - hd[(y * hw + x) * 4 + k] as i64)
                                .unsigned_abs();
                        }
                    }
                }
                t.pix_diff += d as f64 / (cw * ch * 3).max(1) as f64;
                t.rendered += 1;
            }
        }
        let name: String = std::path::Path::new(&path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .chars()
            .take(40)
            .collect();
        println!("{}", t.line(&name));
        all.add(&t);
    }
    println!("{}", all.line("TOTAL"));
}
