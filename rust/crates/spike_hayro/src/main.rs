//! Prototype: can hayro (pure Rust, Apache/MIT) replace MuPDF (AGPL) in etk-pdf?
//! For each PDF, compares hayro text lines with `etk_pdf::extract::page_lines` (MuPDF), and hayro page
//! renders with MuPDF renders, with timings. usage: spike_hayro PDF...  (DBG=1 prints mismatched lines)
//!
//! Result on the 100-PDF corpus (70,441 pages, 2026-12-18, hayro 0.10.0):
//! - words found, in MuPDF's order: 97.7% (most of the gap is line order: hayro follows the content stream,
//!   MuPDF groups lines into blocks); lines identical: 92.0%; bold/italic/mono agree on 97.6%;
//!   size within 0.08 pt, line boxes within 0.8 pt;
//! - text 2.7x faster than MuPDF, rendering 2.4x faster, renders differ by 3/255 per channel on average;
//! - gaps: 857 glyphs without Unicode and no font flags for Type 1 fonts (upstream fixes), line order
//!   (needs MuPDF-style block grouping). Details and plan: docs/hayro.md.
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, BezPath, Point};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
struct Line {
    text: String,
    bbox: [f64; 4],
    size: f64,
    bold: bool,
    ital: bool,
    mono: bool,
}

struct Glyph {
    s: String,
    origin: Point,
    end: Point,
    dir: (f64, f64),
    size: f64,
    bold: bool,
    ital: bool,
    mono: bool,
}

#[derive(Default)]
struct TextDev {
    glyphs: Vec<Glyph>,
    paths: usize,
    images: usize,
}

impl<'a> Device<'a> for TextDev {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        self.paths += 1;
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let _ = mode;
        for g in run.glyphs() {
            let t = props.transform * g.transform();
            let [a, b, c, d, e, f] = t.as_coeffs();
            // glyph space is 1/1000 em: the font size is the length of the transformed em
            let sx = (a * a + b * b).sqrt();
            let size = sx * 1000.0;
            let _ = (c, d);
            let dir = if sx > 0.0 {
                (a / sx, b / sx)
            } else {
                (1.0, 0.0)
            };
            let (adv, bold, ital, mono) = match &**g {
                hayro::hayro_interpret::font::Glyph::Outline(o) => {
                    let fd = o.font_data();
                    let name = fd
                        .as_ref()
                        .and_then(|f| f.postscript_name.clone())
                        .unwrap_or_default();
                    let bold = fd.as_ref().and_then(|f| f.weight).is_some_and(|w| w >= 600)
                        || ["Bold", "Black", "Heavy", "Semibold", "Demi"]
                            .iter()
                            .any(|k| name.contains(k));
                    let ital = fd.as_ref().is_some_and(|f| f.is_italic)
                        || name.contains("Italic")
                        || name.contains("Oblique");
                    let mono = fd.as_ref().is_some_and(|f| f.is_monospace);
                    (o.advance_width().unwrap_or(500.0) as f64, bold, ital, mono)
                }
                hayro::hayro_interpret::font::Glyph::Type3(t3) => (
                    t3.advance_width().unwrap_or(500.0) as f64,
                    false,
                    false,
                    false,
                ),
            };
            let s = match g.as_unicode() {
                Some(hayro_cmap::BfString::Char(c)) => c.to_string(),
                Some(hayro_cmap::BfString::String(s)) => s,
                None => {
                    if std::env::var("FFFD").is_ok() {
                        let name = match &**g {
                            hayro::hayro_interpret::font::Glyph::Outline(o) => o
                                .font_data()
                                .and_then(|f| f.postscript_name)
                                .unwrap_or_else(|| "?".into()),
                            _ => "Type3".into(),
                        };
                        eprintln!("FFFD {name} code={}", g.char_code());
                    }
                    "\u{fffd}".into()
                }
            };
            let origin = Point::new(e, f);
            let w = adv / 1000.0 * size;
            let end = Point::new(e + dir.0 * w, f + dir.1 * w);
            self.glyphs.push(Glyph {
                s,
                origin,
                end,
                dir,
                size,
                bold,
                ital,
                mono,
            });
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.images += 1;
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Group glyphs (in content order) into lines the way MuPDF's stext device roughly does.
fn lines(glyphs: &[Glyph]) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    let mut prev: Option<&Glyph> = None;
    for g in glyphs {
        if g.size < 0.5 {
            continue;
        }
        let same = prev.is_some_and(|p| {
            let (dx, dy) = (g.origin.x - p.end.x, g.origin.y - p.end.y);
            let along = dx * p.dir.0 + dy * p.dir.1;
            let perp = (-dx * p.dir.1 + dy * p.dir.0).abs();
            (g.dir.0 - p.dir.0).abs() < 0.01
                && (g.dir.1 - p.dir.1).abs() < 0.01
                && perp < 0.3 * p.size.max(g.size)
                && along > -0.6 * g.size
                && along < 0.8 * g.size
        });
        let (asc, desc) = (0.9 * g.size, 0.25 * g.size);
        let gb = [
            g.origin.x.min(g.end.x),
            g.origin.y.min(g.end.y) - asc,
            g.origin.x.max(g.end.x),
            g.origin.y.max(g.end.y) + desc,
        ];
        if same {
            let p = prev.unwrap();
            let l = out.last_mut().unwrap();
            let gap = (g.origin.x - p.end.x) * p.dir.0 + (g.origin.y - p.end.y) * p.dir.1;
            if gap > 0.15 * g.size && !l.text.ends_with(' ') && g.s != " " {
                l.text.push(' ');
            }
            l.text.push_str(&g.s);
            l.bbox = [
                l.bbox[0].min(gb[0]),
                l.bbox[1].min(gb[1]),
                l.bbox[2].max(gb[2]),
                l.bbox[3].max(gb[3]),
            ];
        } else {
            out.push(Line {
                text: g.s.clone(),
                bbox: gb,
                size: g.size,
                bold: g.bold,
                ital: g.ital,
                mono: g.mono,
            });
        }
        prev = Some(g);
    }
    for l in out.iter_mut() {
        l.text = l.text.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    out.retain(|l| !l.text.is_empty());
    out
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
    t_mu_text: Duration,
    t_hy_text: Duration,
    t_mu_render: Duration,
    t_hy_render: Duration,
    rendered: usize,
    pix_diff: f64,
    hy_fffd: usize,
}

fn main() {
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
        let cache = InterpreterCache::new();
        let rcache = hayro::RenderCache::new();
        for pno in 0..n {
            let page = doc.load_page(pno as i32).unwrap();
            let hp = &pages[pno];
            if !matches!(hp.rotation(), hayro::hayro_syntax::page::Rotation::None) {
                continue;
            }
            let t0 = Instant::now();
            let mu = etk_pdf::extract::page_lines(&page).unwrap();
            t.t_mu_text += t0.elapsed();
            let t0 = Instant::now();
            let mut dev = TextDev::default();
            let (w, h) = hp.render_dimensions();
            let mut ctx = Context::new(
                Affine::new(hp.initial_transform(true).as_coeffs()),
                hayro::kurbo::Rect::new(0.0, 0.0, w as f64, h as f64),
                &cache,
                hp.xref(),
                InterpreterSettings::default(),
            );
            interpret_page(hp, &mut ctx, &mut dev);
            let hy = lines(&dev.glyphs);
            t.t_hy_text += t0.elapsed();
            t.pages += 1;
            t.hy_fffd += hy
                .iter()
                .map(|l| l.text.matches('\u{fffd}').count())
                .sum::<usize>();
            // words: how many of MuPDF's words hayro has in the same order
            let wm: Vec<String> = mu
                .iter()
                .flat_map(|l| {
                    norm(&l.text)
                        .split(' ')
                        .map(String::from)
                        .collect::<Vec<_>>()
                })
                .filter(|w| !w.is_empty())
                .collect();
            let wh: Vec<String> = hy
                .iter()
                .flat_map(|l| l.text.split(' ').map(String::from).collect::<Vec<_>>())
                .collect();
            let m: usize = etk_core::difflib::SequenceMatcher::new(&wm, &wh)
                .get_matching_blocks()
                .iter()
                .map(|b| b.2)
                .sum();
            t.words_mu += wm.len();
            t.words_matched += m;
            // lines: exact text match, then compare flags/size/bbox of matched lines
            let mut used = vec![false; hy.len()];
            for l in &mu {
                let lt = norm(&l.text);
                if lt.is_empty() {
                    continue;
                }
                t.lines_mu += 1;
                let found = (0..hy.len()).find(|&j| !used[j] && hy[j].text == lt);
                if found.is_none()
                    && std::env::var("DBG").is_ok()
                    && t.lines_mu - t.lines_exact < 12
                {
                    let near: Vec<&str> = hy
                        .iter()
                        .filter(|o| (o.bbox[1] - l.bbox.y0).abs() < 3.0)
                        .map(|o| o.text.as_str())
                        .collect();
                    eprintln!(
                        "p{pno} MU {:?} {:?}\n    HY {:?}",
                        lt,
                        [l.bbox.x0 as i32, l.bbox.y0 as i32, l.bbox.x1 as i32],
                        near
                    );
                }
                if let Some(j) = found {
                    used[j] = true;
                    t.lines_exact += 1;
                    let o = &hy[j];
                    t.flag_ok +=
                        (o.bold == l.bold && o.ital == l.ital && o.mono == l.mono) as usize;
                    t.size_err += (o.size - l.size).abs();
                    t.bbox_err += [
                        (o.bbox[0] - l.bbox.x0),
                        (o.bbox[1] - l.bbox.y0),
                        (o.bbox[2] - l.bbox.x1),
                        (o.bbox[3] - l.bbox.y1),
                    ]
                    .iter()
                    .map(|d| d.abs())
                    .sum::<f64>()
                        / 4.0;
                }
            }
            // renders: every 10th page at 2x
            if pno % 10 == 0 {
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
        println!(
            "{name:40} pages={:4} words={:5.1}% lines={:5.1}% flags={:5.1}% bbox±{:4.1} fffd={:5} text mu={:6.0}ms hy={:6.0}ms render mu={:5.0}ms hy={:5.0}ms pix={:4.1}",
            t.pages,
            100.0 * t.words_matched as f64 / t.words_mu.max(1) as f64,
            100.0 * t.lines_exact as f64 / t.lines_mu.max(1) as f64,
            100.0 * t.flag_ok as f64 / t.lines_exact.max(1) as f64,
            t.bbox_err / t.lines_exact.max(1) as f64,
            t.hy_fffd,
            t.t_mu_text.as_secs_f64() * 1e3,
            t.t_hy_text.as_secs_f64() * 1e3,
            t.t_mu_render.as_secs_f64() * 1e3,
            t.t_hy_render.as_secs_f64() * 1e3,
            t.pix_diff / t.rendered.max(1) as f64,
        );
        all.pages += t.pages;
        all.words_mu += t.words_mu;
        all.words_matched += t.words_matched;
        all.lines_mu += t.lines_mu;
        all.lines_exact += t.lines_exact;
        all.flag_ok += t.flag_ok;
        all.size_err += t.size_err;
        all.bbox_err += t.bbox_err;
        all.t_mu_text += t.t_mu_text;
        all.t_hy_text += t.t_hy_text;
        all.t_mu_render += t.t_mu_render;
        all.t_hy_render += t.t_hy_render;
        all.rendered += t.rendered;
        all.pix_diff += t.pix_diff;
        all.hy_fffd += t.hy_fffd;
    }
    println!(
        "TOTAL pages={} words={:.2}% lines={:.2}% flags={:.1}% size±{:.2} bbox±{:.2} fffd={} text mu={:.1}s hy={:.1}s render({} pages) mu={:.1}s hy={:.1}s pix={:.2}",
        all.pages,
        100.0 * all.words_matched as f64 / all.words_mu.max(1) as f64,
        100.0 * all.lines_exact as f64 / all.lines_mu.max(1) as f64,
        100.0 * all.flag_ok as f64 / all.lines_exact.max(1) as f64,
        all.size_err / all.lines_exact.max(1) as f64,
        all.bbox_err / all.lines_exact.max(1) as f64,
        all.hy_fffd,
        all.t_mu_text.as_secs_f64(),
        all.t_hy_text.as_secs_f64(),
        all.rendered,
        all.t_mu_render.as_secs_f64(),
        all.t_hy_render.as_secs_f64(),
        all.pix_diff / all.rendered.max(1) as f64,
    );
}
