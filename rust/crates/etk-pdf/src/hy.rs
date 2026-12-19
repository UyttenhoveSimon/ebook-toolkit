//! What `mu` gives the converter, computed with hayro instead of MuPDF: text blocks grouped the way
//! MuPDF's structured-text device does (`fz_add_stext_char_imp` in `source/fitz/stext-device.c`, with PyMuPDF's
//! `get_text("dict")` span and bbox rules), path drawings (`page.get_drawings()`), image boxes
//! (`page.get_image_info()`), the page rectangle and the outline (`doc.get_toc()`).
//! Pages are read unrotated, as `etk_pdf::mu` does.
use crate::types::{Block, Line, Rect, Span};
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Array, Dict, Name, ObjRef, Object};
use hayro::hayro_syntax::page::{Page, Rotation};
use hayro::kurbo::{Affine, BezPath, PathEl, Point, Shape, Vec2};
use std::collections::HashMap;
use std::rc::Rc;

/// Font facts by font program and PostScript name, kept for the whole document
pub type Fonts = HashMap<(Option<u128>, String), Rc<FontInfo>>;

const PARAGRAPH_DIST: f64 = 1.5;
const SPACE_DIST: f64 = 0.15;
const SPACE_MAX_DIST: f64 = 0.8;
const BASE_MAX_DIST: f64 = 0.8;
const FAKE_BOLD_MAX_DIST: f64 = 0.1;

/// Font facts MuPDF keeps on `fz_font`
#[derive(Debug)]
pub struct FontInfo {
    name: String,
    italic: bool,
    serif: bool,
    mono: bool,
    bold: bool,
    asc: f64,
    dsc: f64,
}

impl FontInfo {
    fn plain() -> Rc<FontInfo> {
        Rc::new(FontInfo {
            name: String::new(),
            italic: false,
            serif: false,
            mono: false,
            bold: false,
            asc: 0.8,
            dsc: -0.2,
        })
    }
}

#[derive(Clone)]
struct Ch {
    c: u32,
    origin: Point,
    /// quad corners
    ll: Point,
    ul: Point,
    lr: Point,
    ur: Point,
    size: f64,
    font: Rc<FontInfo>,
    argb: u32,
    mode: u8,
}

struct HLine {
    dir: Vec2,
    chars: Vec<Ch>,
}

#[derive(Default)]
struct HBlock {
    lines: Vec<HLine>,
}

/// A path of `page.get_drawings()` with the keys the converter reads
#[derive(Clone, Debug)]
pub struct HyDraw {
    pub kind: &'static str,
    pub rect: Rect,
    pub fill: Option<Vec<f32>>,
    /// the transformed path, to merge a fill and the stroke of the same path (jm_append_merge)
    pts: Vec<(f32, f32)>,
}

pub struct PageDev {
    blocks: Vec<HBlock>,
    pen: Point,
    lag_pen: Point,
    start: Point,
    lastchar: u32,
    maybe_bullet: bool,
    new_obj: bool,
    /// signature of the last filled run, to drop the stroke of a fill+stroke text run (MuPDF's `lasttext`)
    last_run: Option<(usize, (i64, i64), u32)>,
    pub(crate) fonts: Fonts,
    clip: Rect,
    clips: Vec<Rect>,
    last_clipped: bool,
    pub per_run_obj: bool,
    /// marked-content stack: the ActualText still to place, for spans that carry one
    actual: Vec<Option<Vec<u32>>>,
    /// trm, font, colour and mode of the last character sent (MuPDF's `dev->last`)
    last: Option<(Affine, Rc<FontInfo>, u32, u8)>,
    pub draws: Vec<HyDraw>,
    pub images: Vec<Rect>,
}

fn tvec(m: &Affine, x: f64, y: f64) -> Vec2 {
    let [a, b, c, d, _, _] = m.as_coeffs();
    Vec2::new(a * x + c * y, b * x + d * y)
}

fn bullet(c: u32) -> bool {
    matches!(
        c,
        0x2a | 0xb7
            | 0x2022
            | 0x2023
            | 0x2043
            | 0x204c
            | 0x204d
            | 0x2219
            | 0x25c9
            | 0x25cb
            | 0x25cf
            | 0x25d8
            | 0x25e6
            | 0x2619
            | 0x2765
            | 0x2767
            | 0x29be
            | 0x29bf
            | 0x25a0
            | 0x25aa
            | 0x25a1
            | 0xf0b7
    )
}

fn may_add_space(c: u32) -> bool {
    c != 0x20 && (c < 0x700 || (0x2000..=0x20cf).contains(&c))
}

/// FreeType's ascender and descender of a bare CFF program: the `FontBBox` of its Top DICT, rounded, over the
/// units per em of its `FontMatrix`
fn cff_ascent_descent(d: &[u8]) -> Option<(f64, f64)> {
    let u16at = |o: usize| Some(u16::from_be_bytes([*d.get(o)?, *d.get(o + 1)?]) as usize);
    // INDEX: count, offSize, offsets; returns (first item, end)
    let index = |o: usize| -> Option<(std::ops::Range<usize>, usize)> {
        let n = u16at(o)?;
        if n == 0 {
            return Some((o + 2..o + 2, o + 2));
        }
        let os = *d.get(o + 2)? as usize;
        let off = |i: usize| -> Option<usize> {
            let b = d.get(o + 3 + i * os..o + 3 + (i + 1) * os)?;
            Some(b.iter().fold(0usize, |a, &x| a << 8 | x as usize))
        };
        let base = o + 3 + (n + 1) * os - 1;
        Some((base + off(0)?..base + off(1)?, base + off(n)?))
    };
    if d.first() != Some(&1) {
        return None;
    }
    let (_, o) = index(*d.get(2)? as usize)?;
    let (top, _) = index(o)?;
    let t = d.get(top)?;
    let (mut st, mut i): (Vec<f64>, usize) = (vec![], 0);
    let (mut bbox, mut scale) = (None, 0.001);
    while i < t.len() {
        let v = t[i];
        match v {
            0..=21 => {
                let op = if v == 12 {
                    i += 1;
                    1200 + *t.get(i)? as u32
                } else {
                    v as u32
                };
                i += 1;
                match op {
                    5 if st.len() >= 4 => bbox = Some((st[1], st[3])),
                    1207 if st.len() >= 4 && st[3] != 0.0 => scale = st[3],
                    _ => {}
                }
                st.clear();
            }
            28 => {
                st.push(i16::from_be_bytes([*t.get(i + 1)?, *t.get(i + 2)?]) as f64);
                i += 3;
            }
            29 => {
                st.push(i32::from_be_bytes(t.get(i + 1..i + 5)?.try_into().ok()?) as f64);
                i += 5;
            }
            30 => {
                let mut num = String::new();
                i += 1;
                'n: loop {
                    let b = *t.get(i)?;
                    i += 1;
                    for nib in [b >> 4, b & 15] {
                        match nib {
                            0..=9 => num.push((b'0' + nib) as char),
                            10 => num.push('.'),
                            11 => num.push('E'),
                            12 => num.push_str("E-"),
                            14 => num.push('-'),
                            15 => break 'n,
                            _ => {}
                        }
                    }
                }
                st.push(num.parse().unwrap_or(0.0));
            }
            32..=246 => {
                st.push(v as f64 - 139.0);
                i += 1;
            }
            247..=250 => {
                st.push((v as f64 - 247.0) * 256.0 + *t.get(i + 1)? as f64 + 108.0);
                i += 2;
            }
            251..=254 => {
                st.push(-(v as f64 - 251.0) * 256.0 - *t.get(i + 1)? as f64 - 108.0);
                i += 2;
            }
            _ => i += 1,
        }
    }
    let (y0, y1) = bbox?;
    let upem = (1.0 / scale).round();
    Some((y1.round() / upem, y0.round() / upem))
}

/// A TrueType program (FreeType's TrueType driver: an sfnt with `glyf` outlines)
fn is_truetype(data: &[u8]) -> bool {
    use skrifa::raw::TableProvider;
    skrifa::FontRef::new(data).is_ok_and(|f| f.glyf().is_ok())
}

/// fz_new_font_from_buffer: FreeType's ascender and descender over the units per em, 0.8 / -0.2 when untrustworthy
fn ascent_descent(data: &[u8]) -> Option<(f64, f64)> {
    let (a, d) = program_ascent_descent(data)?;
    let a = if a <= 0.0 || a > 8.0 { 0.8 } else { a };
    let d = if !(-2.0..=2.0).contains(&d) {
        -0.2
    } else {
        -d.abs()
    };
    Some((a, d))
}

fn program_ascent_descent(data: &[u8]) -> Option<(f64, f64)> {
    if let Some(m) = cff_ascent_descent(data) {
        return Some(m);
    }
    use skrifa::MetadataProvider;
    let f = skrifa::FontRef::new(data).ok()?;
    let m = f.metrics(
        skrifa::instance::Size::unscaled(),
        skrifa::instance::LocationRef::default(),
    );
    let upem = m.units_per_em as f64;
    if upem <= 0.0 {
        return None;
    }
    Some((m.ascent as f64 / upem, m.descent as f64 / upem))
}

/// Ascender and descender MuPDF gets from FreeType for a font without a program: those of the URW font it
/// substitutes (`FontBBox` of `resources/fonts/urw/*.cff`), picked by name, then by flags as
/// `pdf_load_substitute_font` does
fn substitute_metrics(name: &str, mono: bool, serif: bool, bold: bool, italic: bool) -> (f64, f64) {
    let n = name.to_ascii_lowercase();
    let (mono, serif) = if n.contains("courier") {
        (true, false)
    } else if n.contains("times") {
        (false, true)
    } else if n.contains("helvetica") || n.contains("arial") {
        (false, false)
    } else if n.contains("symbol") {
        return (1.010, -0.293);
    } else if n.contains("dingbats") {
        return (0.819, -0.144);
    } else {
        (mono, serif)
    };
    let (a, d) = match (mono, serif, bold, italic) {
        (true, _, false, false) => (932, -317),
        (true, _, false, true) => (920, -317),
        (true, _, true, false) => (1007, -393),
        (true, _, true, true) => (997, -393),
        (false, true, false, false) => (1053, -281),
        (false, true, false, true) => (951, -270),
        (false, true, true, false) => (1044, -341),
        (false, true, true, true) => (972, -324),
        (false, false, false, false) => (1075, -299),
        (false, false, false, true) => (1070, -284),
        (false, false, true, false) => (1070, -307),
        (false, false, true, true) => (1073, -309),
    };
    (a as f64 / 1000.0, d as f64 / 1000.0)
}

fn rgba(p: &Paint<'_>) -> (u32, Option<Vec<f32>>) {
    match p {
        Paint::Color(c) => {
            let [r, g, b, a] = c.to_rgba().to_rgba8();
            let v = c.to_rgba().components();
            (
                (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32,
                Some(v[..3].to_vec()),
            )
        }
        Paint::Pattern(_) => (0xff000000, Some(vec![])),
    }
}

impl PageDev {
    fn font(&mut self, g: &Glyph<'_>) -> Rc<FontInfo> {
        let Glyph::Outline(o) = g else {
            return FontInfo::plain();
        };
        let fi = o.font_info();
        let fd = o.font_data();
        let key = (
            fd.as_ref().map(|d| d.cache_key),
            fi.postscript_name.clone().unwrap_or_default(),
        );
        self.fonts
            .entry(key)
            .or_insert_with(|| {
                let bold = fi.weight.is_some_and(|w| w >= 600);
                let name = fi.postscript_name.as_deref().unwrap_or("");
                let data = fd.as_ref().map(|fd| fd.data.as_ref().as_ref());
                let (asc, dsc) = if fi.ascent.is_some() || fi.descent.is_some() {
                    // pdf_load_font_descriptor: the descriptor wins over the program, which only counts for
                    // TrueType; untrustworthy values give 0.8 / -0.2
                    let (a, d) = data
                        .filter(|d| is_truetype(d))
                        .and_then(ascent_descent)
                        .map_or((800.0, -200.0), |(a, d)| (a * 1000.0, d * 1000.0));
                    let a = fi.ascent.map_or(a, |v| v as f64);
                    let d = fi.descent.map_or(d, |v| -(v as f64).abs());
                    if a <= 0.0 || a > 8000.0 || d < -2000.0 {
                        (0.8, -0.2)
                    } else {
                        (a / 1000.0, d / 1000.0)
                    }
                } else {
                    match data {
                        Some(d) => ascent_descent(d).unwrap_or((0.8, -0.2)),
                        None => substitute_metrics(
                            name,
                            fi.is_monospace,
                            fi.is_serif,
                            bold,
                            fi.is_italic,
                        ),
                    }
                };
                Rc::new(FontInfo {
                    italic: fi.is_italic,
                    serif: fi.is_serif,
                    mono: fi.is_monospace,
                    bold,
                    asc,
                    dsc,
                    name: fi.postscript_name.unwrap_or_default(),
                })
            })
            .clone()
    }

    fn push_char(&mut self, ch: Ch, new_line: bool, new_para: bool, dir: Vec2) {
        if new_para || self.blocks.is_empty() {
            self.blocks.push(HBlock::default());
        }
        let b = self.blocks.last_mut().unwrap();
        if new_line || b.lines.is_empty() {
            b.lines.push(HLine { dir, chars: vec![] });
        }
        b.lines.last_mut().unwrap().chars.push(ch);
    }

    #[allow(clippy::too_many_arguments)]
    fn make_char(
        trm: &Affine,
        font: &Rc<FontInfo>,
        size: f64,
        c: u32,
        p: Point,
        q: Point,
        argb: u32,
        mode: u8,
    ) -> Ch {
        let a = tvec(trm, 0.0, font.asc);
        let d = tvec(trm, 0.0, font.dsc);
        Ch {
            c,
            origin: p,
            ll: p + d,
            ul: p + a,
            lr: q + d,
            ur: q + a,
            size,
            font: font.clone(),
            argb,
            mode,
        }
    }

    fn was_fill(path: &BezPath, t: &Affine, sp: &hayro::hayro_interpret::StrokeProps) -> bool {
        let els = path.elements();
        let [a, b, c, d, _, _] = t.as_coeffs();
        let scale = (a * a + b * b).sqrt().max((c * c + d * d).sqrt()) as f32;
        let lw = if scale > 0.0 { 1.0 / scale } else { 0.001 };
        els.len() == 2
            && matches!((els[0], els[1]), (PathEl::MoveTo(p), PathEl::LineTo(q)) if p.x == q.x || p.y == q.y)
            && sp.line_width == lw
            && matches!(sp.line_join, hayro::kurbo::Join::Bevel)
            && matches!(sp.line_cap, hayro::kurbo::Cap::Butt)
            && sp.dash_array.is_empty()
    }

    /// flush_actualtext: a character without glyph at the pen, in the last font
    fn flush_char(&mut self, c: u32) {
        // nothing after a clipped glyph (dev->last.clipped)
        if self.last_clipped {
            return;
        }
        let Some((trm, font, argb, mode)) = self.last.clone() else {
            return;
        };
        let [a, b, cc, d, _, _] = trm.as_coeffs();
        let trm = Affine::new([a, b, cc, d, self.pen.x, self.pen.y]);
        self.add_char(&font, c, false, trm, 0.0, argb, mode);
    }

    /// fz_add_stext_char_imp, left-to-right text, horizontal writing
    #[allow(clippy::too_many_arguments)]
    fn add_char(
        &mut self,
        font: &Rc<FontInfo>,
        c: u32,
        no_glyph: bool,
        trm: Affine,
        adv: f64,
        argb: u32,
        mode: u8,
    ) {
        let dir = tvec(&trm, 1.0, 0.0);
        let len = dir.hypot();
        let ndir = if len > 0.0 {
            dir / len
        } else {
            Vec2::new(1.0, 0.0)
        };
        let [ta, tb, tc, td, te, tf] = trm.as_coeffs();
        let size = (ta * td - tb * tc).abs().sqrt();
        let p = Point::new(te, tf);
        let q = p + dir * adv;
        let cur_dir = self
            .blocks
            .last()
            .and_then(|b| b.lines.last())
            .map(|l| l.dir);
        if no_glyph && cur_dir.is_some() {
            let ch = Self::make_char(&trm, font, size, c, self.pen, self.pen, argb, mode);
            self.push_char(ch, false, false, ndir);
            self.lastchar = c;
            return;
        }
        let (mut new_para, mut new_line, mut add_space) = (false, true, 0);
        match cur_dir {
            Some(ld) if (ndir.x as f32 * ld.x as f32 + ndir.y as f32 * ld.y as f32) >= 0.999f32 => {
                // in float, as MuPDF: thresholds are often hit exactly
                let f = |x: f64| x as f32;
                let (nx, ny, sz) = (f(ndir.x), f(ndir.y), f(size));
                let dist = (f(p.x) - f(self.lag_pen.x)).hypot(f(p.y) - f(self.lag_pen.y)) / sz;
                if dist < FAKE_BOLD_MAX_DIST as f32 && c == self.lastchar {
                    return;
                }
                let (dx, dy) = (f(p.x) - f(self.pen.x), f(p.y) - f(self.pen.y));
                let spacing = (nx * dx + ny * dy) / sz;
                let base_offset = (-ny * dx + nx * dy) / sz;
                let (space, space_max) = (SPACE_DIST as f32, SPACE_MAX_DIST as f32);
                if base_offset.abs() < BASE_MAX_DIST as f32 {
                    if spacing.abs() < space || (spacing < 0.0 && spacing > -space_max) {
                        new_line = false;
                    } else if spacing > 0.0 && spacing < space_max {
                        if may_add_space(self.lastchar) {
                            add_space = 1 + (spacing > space * 2.0) as u8;
                        }
                        new_line = false;
                    }
                } else if base_offset.abs() <= PARAGRAPH_DIST as f32 {
                    if self.new_obj && (f(p.x) - f(self.start.x)) > 0.5 && !self.maybe_bullet {
                        new_para = true;
                    }
                } else {
                    new_para = true;
                }
            }
            _ => new_para = true,
        }
        if new_line {
            self.start = p;
            self.maybe_bullet = bullet(c);
        }
        let mut first = new_line;
        if add_space > 0 {
            let sp = Self::make_char(&trm, font, size, 0x20, self.pen, p, argb, mode);
            self.push_char(sp, first, new_para, ndir);
            first = false;
            new_para = false;
        }
        let ch = Self::make_char(&trm, font, size, c, p, q, argb, mode);
        self.push_char(ch, first, new_para, ndir);
        self.lastchar = c;
        self.lag_pen = p;
        self.pen = q;
        self.new_obj = false;
    }
}

impl<'a> Device<'a> for PageDev {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let (kind, fill) = match mode {
            DrawMode::Fill(_) => ("f", Some(rgba(&props.paint).1.unwrap_or_default())),
            // hayro draws a zero-area fill as a one-pixel stroke of its bounding box diagonal (pdf.js issue 4260):
            // MuPDF still reports the fill
            DrawMode::Stroke(sp) if Self::was_fill(path, &props.transform, sp) => {
                ("f", Some(rgba(&props.paint).1.unwrap_or_default()))
            }
            DrawMode::Stroke(_) => ("s", None),
            DrawMode::FillAndStroke(..) => ("fs", Some(rgba(&props.paint).1.unwrap_or_default())),
            DrawMode::Invisible => return,
        };
        let t = props.transform;
        let (mut r, mut items, mut last, mut first): (Option<Rect>, usize, Point, Point) =
            (None, 0, Point::ZERO, Point::ZERO);
        let mut pts = vec![];
        let inc = |r: &mut Option<Rect>, p: Point| {
            let q = r.get_or_insert(Rect::new(p.x, p.y, p.x, p.y));
            q.x0 = q.x0.min(p.x);
            q.y0 = q.y0.min(p.y);
            q.x1 = q.x1.max(p.x);
            q.y1 = q.y1.max(p.y);
        };
        for el in path.elements() {
            let ps: &[Point] = match el {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => std::slice::from_ref(p),
                PathEl::QuadTo(..) | PathEl::CurveTo(..) | PathEl::ClosePath => &[],
            };
            for p in ps.iter().chain(
                match el {
                    PathEl::QuadTo(a, b) => vec![*a, *b],
                    PathEl::CurveTo(a, b, c) => vec![*a, *b, *c],
                    _ => vec![],
                }
                .iter(),
            ) {
                let q = t * *p;
                pts.push((q.x as f32, q.y as f32));
            }
            match *el {
                PathEl::MoveTo(p) => {
                    last = t * p;
                    if r.is_none() {
                        inc(&mut r, last);
                    }
                    first = last;
                }
                PathEl::LineTo(p) => {
                    last = t * p;
                    inc(&mut r, last);
                    items += 1;
                }
                PathEl::QuadTo(p1, p2) => {
                    inc(&mut r, t * p1);
                    last = t * p2;
                    inc(&mut r, last);
                    items += 1;
                }
                PathEl::CurveTo(p1, p2, p3) => {
                    inc(&mut r, t * p1);
                    inc(&mut r, t * p2);
                    last = t * p3;
                    inc(&mut r, last);
                    items += 1;
                }
                PathEl::ClosePath => {
                    if last != first {
                        items += 1;
                        last = first;
                    }
                }
            }
        }
        if items == 0 {
            return;
        }
        let rect = r.unwrap();
        let rect = Rect::new(
            rect.x0 as f32 as f64,
            rect.y0 as f32 as f64,
            rect.x1 as f32 as f64,
            rect.y1 as f32 as f64,
        );
        // MuPDF paints shadings (`sh`, shading-pattern fills) with fill_shade: an image block, not a path
        if kind != "s"
            && let Paint::Pattern(pat) = &props.paint
            && matches!(**pat, hayro::hayro_interpret::pattern::Pattern::Shading(_))
        {
            self.images.push(rect);
            return;
        }
        if kind == "s"
            && let Some(prev) = self.draws.last_mut()
            && prev.kind == "f"
            && prev.pts == pts
        {
            prev.kind = "fs";
            return;
        }
        self.draws.push(HyDraw {
            kind,
            rect,
            fill,
            pts,
        });
    }
    fn push_clip_path(&mut self, clip: &ClipPath) {
        // MuPDF drops glyphs outside the current clip (FZ_STEXT_CLIP); its box is enough for that
        let b = clip.path.bounding_box();
        self.clips.push(self.clip);
        self.clip = self.clip.intersect(&Rect::new(b.x0, b.y0, b.x1, b.y1));
    }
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
        let glyphs = run.glyphs();
        if glyphs.is_empty() {
            return;
        }
        let o = props.transform * glyphs[0].transform();
        let sig = (
            glyphs.len(),
            (
                (o.translation().x * 100.0) as i64,
                (o.translation().y * 100.0) as i64,
            ),
            glyphs[0].char_code(),
        );
        let m = match mode {
            DrawMode::Fill(_) => 1,
            DrawMode::Stroke(_) => 2,
            DrawMode::FillAndStroke(..) => 1,
            DrawMode::Invisible => 0,
        };
        if m == 2 && self.last_run == Some(sig) {
            return;
        }
        self.last_run = if m == 1 { Some(sig) } else { None };
        if self.per_run_obj {
            self.new_obj = true;
        }
        let (argb, _) = rgba(&props.paint);
        // the run as MuPDF's span items: one per Unicode character, extra characters of a glyph without advance
        let mut items: Vec<(u32, Affine, Rc<FontInfo>, f64, bool)> = vec![];
        for g in glyphs {
            let trm = props.transform * g.transform() * Affine::scale(1000.0);
            let font = self.font(g);
            let adv = match &**g {
                Glyph::Outline(o) => o.advance_width().unwrap_or(0.0) as f64 / 1000.0,
                Glyph::Type3(t) => t.advance_width().unwrap_or(0.0) as f64 / 1000.0,
            };
            // TEXT_MEDIABOX_CLIP: drop glyphs entirely outside the page
            let [_, _, _, _, e, f] = trm.as_coeffs();
            let size = trm.determinant().abs().sqrt();
            let c = &self.clip;
            if e + size < c.x0 || e - size > c.x1 || f + size < c.y0 || f - size > c.y1 {
                self.last_clipped = true;
                continue;
            }
            // near the edge: MuPDF tests the glyph's own box
            if (e - size < c.x0 || e + size > c.x1 || f - size < c.y0 || f + size > c.y1)
                && let Glyph::Outline(o) = &**g
            {
                let ob = o.outline().bounding_box();
                if ob.area() > 0.0 {
                    let b = (props.transform * g.transform()).transform_rect_bbox(ob);
                    // fz_glyph_entirely_outside_box: touching is outside
                    if b.x1 <= c.x0 || b.x0 >= c.x1 || b.y1 <= c.y0 || b.y0 >= c.y1 {
                        self.last_clipped = true;
                        continue;
                    }
                }
            }
            self.last_clipped = false;
            // TEXT_USE_CID_FOR_UNKNOWN_UNICODE
            let s: Vec<u32> = match g.as_unicode() {
                // WinAnsi 0xAD is a soft hyphen by the spec; MuPDF reads it as a hyphen
                Some(hayro_cmap::BfString::Char('\u{ad}')) if g.char_code() == 0xad => vec![0x2d],
                // a code mapped to U+FFFD counts as unknown too
                Some(hayro_cmap::BfString::Char('\u{fffd}')) => vec![g.char_code()],
                Some(hayro_cmap::BfString::Char(c)) => vec![c as u32],
                Some(hayro_cmap::BfString::String(s)) => s.chars().map(|c| c as u32).collect(),
                None => vec![g.char_code()],
            };
            for (i, c) in s.iter().enumerate() {
                items.push((*c, trm, font.clone(), if i == 0 { adv } else { 0.0 }, i > 0));
            }
        }
        let send = |dev: &mut Self, it: &(u32, Affine, Rc<FontInfo>, f64, bool), c: u32| {
            dev.add_char(&it.2, c, it.4, it.1, it.3, argb, m);
            dev.last = Some((it.1, it.2.clone(), argb, m));
        };
        let at = self.actual.iter().rposition(|a| a.is_some());
        let Some(at) = at else {
            for it in &items {
                send(self, it, it.0);
            }
            return;
        };
        // do_extract_within_actualtext
        let mut text = self.actual[at].take().unwrap();
        if text.is_empty() {
            self.actual[at] = Some(text);
            return;
        }
        let n = items.len();
        let mut start = 0;
        while start < n && !text.is_empty() && items[start].0 == text[0] {
            send(self, &items[start], items[start].0);
            text.remove(0);
            start += 1;
        }
        if start == n {
            self.actual[at] = Some(text);
            return;
        }
        let mut end = n;
        let mut z = text.len();
        while end > start && z > 0 && items[end - 1].0 == text[z - 1] {
            end -= 1;
            z -= 1;
        }
        let mut k = 0;
        // as MuPDF: the i-th glyph takes the next actual-text character while i < z
        for (i, it) in items.iter().enumerate().take(end).skip(start) {
            if i < z && k < text.len() {
                send(self, it, text[k]);
                k += 1;
            }
        }
        if end == n {
            self.actual[at] = Some(text[k..].to_vec());
            return;
        }
        // a matching postfix: send the rest of the actual text now, then the postfix
        for &c in &text[k..z] {
            self.flush_char(c);
        }
        for it in &items[end..] {
            send(self, it, it.0);
        }
        self.actual[at] = Some(vec![]);
    }
    fn begin_marked_content(&mut self, _tag: &[u8], props: Option<&Dict<'_>>) {
        let t = props
            .and_then(|d| d.get::<hayro::hayro_syntax::object::String<'_>>(b"ActualText"))
            .map(|s| {
                text_string(s.as_bytes())
                    .chars()
                    .map(|c| c as u32)
                    .collect()
            });
        // fz_stext_begin_metatext: an enclosing actual text is sent now, and the next one only follows
        // characters drawn inside it
        if t.is_some() {
            if let Some(i) = self.actual.iter().rposition(|a| a.is_some()) {
                let rest = self.actual[i].replace(vec![]).unwrap_or_default();
                if self.last.is_some() {
                    for c in rest {
                        self.flush_char(c);
                    }
                }
            }
            self.last = None;
        }
        self.actual.push(t);
    }
    fn end_marked_content(&mut self) {
        // fz_stext_end_metatext: what is left of the actual text goes after the last character
        if let Some(Some(rest)) = self.actual.pop()
            && self.last.is_some()
        {
            for c in rest {
                self.flush_char(c);
            }
            self.last = None;
        }
    }
    fn draw_image(&mut self, img: Image<'a, '_>, props: ImageDrawProps<'a>) {
        // the transform maps image pixels, not the unit square
        let t = props.transform;
        let (w, h) = (img.width() as f64, img.height() as f64);
        let pts = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|(x, y)| t * Point::new(x, y));
        let x0 = pts.iter().map(|p| p.x).fold(f64::MAX, f64::min);
        let y0 = pts.iter().map(|p| p.y).fold(f64::MAX, f64::min);
        let x1 = pts.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        let y1 = pts.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        self.images.push(Rect::new(
            x0 as f32 as f64,
            y0 as f32 as f64,
            x1 as f32 as f64,
            y1 as f32 as f64,
        ));
    }
    fn pop_clip(&mut self) {
        if let Some(c) = self.clips.pop() {
            self.clip = c;
        }
    }
    fn pop_transparency_group(&mut self) {}
}

/// `fz_bound_page`: the crop box, rotated
pub fn bound(page: &Page<'_>) -> Rect {
    let (w, h) = page.render_dimensions();
    Rect::new(0.0, 0.0, w as f64, h as f64)
}

/// `page.rotation`
pub fn rotation(page: &Page<'_>) -> i32 {
    match page.rotation() {
        Rotation::None => 0,
        Rotation::Horizontal => 90,
        Rotation::Flipped => 180,
        Rotation::FlippedHorizontal => 270,
    }
}

/// Run the page unrotated through the device.
pub fn run<'a>(
    page: &Page<'a>,
    cache: &InterpreterCache<'a>,
    per_run_obj: bool,
    fonts: Fonts,
    view: Option<(f64, f64)>,
) -> PageDev {
    let cb = page.intersected_crop_box();
    let (w, h) = page.base_dimensions();
    let (x0, w) = view.map_or((0.0, w as f64), |(a, b)| (a, b - a));
    let t = Affine::new([1.0, 0.0, 0.0, -1.0, -cb.x0 - x0, cb.y0 + h as f64]);
    let mut dev = PageDev {
        blocks: vec![],
        pen: Point::ZERO,
        lag_pen: Point::ZERO,
        start: Point::ZERO,
        lastchar: 0,
        maybe_bullet: false,
        new_obj: true,
        last_run: None,
        fonts,
        clip: Rect::new(0.0, 0.0, w, h as f64),
        clips: vec![],
        last_clipped: false,
        per_run_obj,
        actual: vec![],
        last: None,
        draws: vec![],
        images: vec![],
    };
    let mut ctx = Context::new(
        t,
        hayro::kurbo::Rect::new(0.0, 0.0, w, h as f64),
        cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    interpret_page(page, &mut ctx, &mut dev);
    dev
}

fn fr(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    Rect::new(
        x0 as f32 as f64,
        y0 as f32 as f64,
        x1 as f32 as f64,
        y1 as f32 as f64,
    )
}

fn quad_rect(c: &Ch) -> Rect {
    let xs = [c.ll.x, c.ul.x, c.lr.x, c.ur.x];
    let ys = [c.ll.y, c.ul.y, c.lr.y, c.ur.y];
    fr(
        xs.iter().copied().fold(f64::MAX, f64::min),
        ys.iter().copied().fold(f64::MAX, f64::min),
        xs.iter().copied().fold(f64::MIN, f64::max),
        ys.iter().copied().fold(f64::MIN, f64::max),
    )
}

fn union(a: Option<Rect>, b: Rect) -> Option<Rect> {
    if b.is_empty() {
        return a;
    }
    Some(match a {
        None => b,
        Some(a) => Rect::new(
            a.x0.min(b.x0),
            a.y0.min(b.y0),
            a.x1.max(b.x1),
            a.y1.max(b.y1),
        ),
    })
}

/// JM_char_bbox: PyMuPDF's char box, with ascender and descender scaled to span at least one em
fn char_bbox(dir: Vec2, c: &Ch) -> Rect {
    let (mut asc, mut dsc) = (c.font.asc, c.font.dsc);
    if asc - dsc + f32::EPSILON as f64 >= 1.0 {
        return quad_rect(c);
    }
    if asc < 1e-3 {
        dsc = -0.1;
        asc = 0.9;
    }
    let ad = asc - dsc;
    let (asc, dsc) = (asc / ad * c.size, dsc / ad * c.size);
    // into the line's frame, origin at the character, set the heights, and back
    let (cs, sn) = (dir.x, dir.y);
    let d = if cs == -1.0 { 1.0 } else { cs };
    let tf = |p: Vec2, a: f64, b: f64, cc: f64, dd: f64| {
        Vec2::new(p.x * a + p.y * cc, p.x * b + p.y * dd)
    };
    let o = c.origin.to_vec2();
    let [mut ll, mut ul, mut lr, mut ur] =
        [c.ll, c.ul, c.lr, c.ur].map(|p| tf(p.to_vec2() - o, cs, -sn, sn, d));
    let (top, bottom) = if cs == 1.0 && ul.y > 0.0 {
        (asc, dsc)
    } else {
        (-asc, -dsc)
    };
    (ul.y, ur.y, ll.y, lr.y) = (top, top, bottom, bottom);
    if ll.x < 0.0 {
        ll.x = 0.0;
        ul.x = 0.0;
    }
    let q = [ll, ul, lr, ur].map(|p| tf(p, cs, sn, -sn, d) + o);
    let (x0, x1) = (
        q.iter().map(|p| p.x).fold(f64::MAX, f64::min),
        q.iter().map(|p| p.x).fold(f64::MIN, f64::max),
    );
    let (y0, y1) = (
        q.iter().map(|p| p.y).fold(f64::MAX, f64::min),
        q.iter().map(|p| p.y).fold(f64::MIN, f64::max),
    );
    fr(x0, y0, x1, y1)
}

/// `page.get_text("dict", flags=TEXTFLAGS_DICT & ~TEXT_PRESERVE_IMAGES, sort=True)["blocks"]`
pub fn text_dict(dev: &PageDev, sort: bool) -> Vec<Block> {
    let tp = dev.clip;
    let ov = |a: &Rect, b: &Rect| !(a.x0 >= b.x1 || a.y0 >= b.y1 || a.x1 <= b.x0 || a.y1 <= b.y0);
    let mut out = vec![];
    for b in &dev.blocks {
        let mut bb: Option<Rect> = None;
        for l in &b.lines {
            for c in &l.chars {
                bb = union(bb, quad_rect(c));
            }
        }
        let Some(bb) = bb else { continue };
        let inter = Rect::new(
            tp.x0.max(bb.x0),
            tp.y0.max(bb.y0),
            tp.x1.min(bb.x1),
            tp.y1.min(bb.y1),
        );
        if inter.is_empty() {
            continue;
        }
        let (mut lines, mut brect) = (vec![], None::<Rect>);
        for l in &b.lines {
            let mut lb: Option<Rect> = None;
            for c in &l.chars {
                lb = union(lb, quad_rect(c));
            }
            let Some(lb) = lb else { continue };
            let inter = Rect::new(
                tp.x0.max(lb.x0),
                tp.y0.max(lb.y0),
                tp.x1.min(lb.x1),
                tp.y1.min(lb.y1),
            );
            if inter.is_empty() {
                continue;
            }
            // JM_make_spanlist
            let (mut spans, mut lrect) = (vec![], None::<Rect>);
            type Style = (u32, u32, u8, String, u32);
            let mut cur: Option<(Span, Rect, Style)> = None;
            let first_y = l.chars[0].origin.y;
            let dir = Vec2::new(l.dir.x as f32 as f64, l.dir.y as f32 as f64);
            for c in &l.chars {
                let r = char_bbox(dir, c);
                if !ov(&tp, &r) {
                    continue;
                }
                let mut flags = 0;
                if dir.x == 1.0 && dir.y == 0.0 && c.origin.y < first_y - c.size * 0.1 {
                    flags += 1;
                }
                let f = &c.font;
                flags += f.italic as u32 * 2
                    + f.serif as u32 * 4
                    + f.mono as u32 * 8
                    + f.bold as u32 * 16;
                let style: Style = (
                    (c.size as f32).to_bits(),
                    flags,
                    c.mode,
                    f.name.clone(),
                    c.argb,
                );
                if cur.as_ref().is_none_or(|(_, _, st)| *st != style) {
                    if let Some((s, sr, _)) = cur.take() {
                        lrect = union(lrect, sr);
                        spans.push(s);
                    }
                    cur = Some((
                        Span {
                            text: String::new(),
                            font: f.name.clone(),
                            size: c.size as f32 as f64,
                            flags,
                        },
                        r,
                        style,
                    ));
                }
                let (s, sr, _) = cur.as_mut().unwrap();
                *sr = union(Some(*sr), r).unwrap_or(*sr);
                s.text.push(match c.c {
                    0xd800..=0xdfff => '\u{fffd}',
                    x => char::from_u32(x).unwrap_or('\u{fffd}'),
                });
            }
            if let Some((s, sr, _)) = cur
                && !sr.is_empty()
            {
                spans.push(s);
                lrect = union(lrect, sr);
            }
            let lrect = lrect.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
            brect = union(brect, lrect);
            lines.push(Line {
                spans,
                bbox: lrect,
                dir: (dir.x, dir.y),
                wmode: 0,
            });
        }
        out.push(Block {
            bbox: brect.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0)),
            lines,
        });
    }
    if sort {
        out.sort_by(|a, b| {
            (a.bbox.y1, a.bbox.x0)
                .partial_cmp(&(b.bbox.y1, b.bbox.x0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    out
}

// ---------------------------------------------------------------- outline

const PDFDOC: [u16; 32] = [
    0x2022, 0x2020, 0x2021, 0x2026, 0x2014, 0x2013, 0x0192, 0x2044, 0x2039, 0x203a, 0x2212, 0x2030,
    0x201e, 0x201c, 0x201d, 0x2018, 0x2019, 0x201a, 0x2122, 0xfb01, 0xfb02, 0x0141, 0x0152, 0x0160,
    0x0178, 0x017d, 0x0131, 0x0142, 0x0153, 0x0161, 0x017e, 0xfffd,
];
const PDFDOC_18: [u16; 8] = [
    0x02d8, 0x02c7, 0x02c6, 0x02d9, 0x02dd, 0x02db, 0x02da, 0x02dc,
];

/// PDF text string: UTF-16BE or UTF-8 with a byte order mark, else PDFDocEncoding
pub fn text_string(b: &[u8]) -> String {
    if b.len() >= 2 && b[0] == 0xfe && b[1] == 0xff {
        let u: Vec<u16> = b[2..]
            .chunks(2)
            .filter(|c| c.len() == 2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u);
    }
    if b.len() >= 3 && b[..3] == [0xef, 0xbb, 0xbf] {
        return String::from_utf8_lossy(&b[3..]).into_owned();
    }
    b.iter()
        .map(|&x| {
            let u = match x {
                0x18..=0x1f => PDFDOC_18[(x - 0x18) as usize] as u32,
                0x80..=0x9f => PDFDOC[(x - 0x80) as usize] as u32,
                0xa0 => 0x20ac,
                _ => x as u32,
            };
            char::from_u32(u).unwrap_or('\u{fffd}')
        })
        .collect()
}

fn name_tree_lookup<'a>(node: &Dict<'a>, key: &[u8], depth: usize) -> Option<Object<'a>> {
    if depth > 32 {
        return None;
    }
    if let Some(names) = node.get::<Array<'a>>(b"Names") {
        let mut it = names.iter::<Object<'a>>();
        while let (Some(k), Some(v)) = (it.next(), it.next()) {
            if let Object::String(s) = &k
                && s.as_bytes() == key
            {
                return Some(v);
            }
        }
    }
    if let Some(kids) = node.get::<Array<'a>>(b"Kids") {
        for kid in kids.iter::<Dict<'a>>() {
            if let Some(lim) = kid.get::<Array<'a>>(b"Limits") {
                let l: Vec<Vec<u8>> = lim
                    .iter::<hayro::hayro_syntax::object::String<'a>>()
                    .map(|s| s.as_bytes().to_vec())
                    .collect();
                if l.len() == 2 && (key < l[0].as_slice() || key > l[1].as_slice()) {
                    continue;
                }
            }
            if let Some(v) = name_tree_lookup(&kid, key, depth + 1) {
                return Some(v);
            }
        }
    }
    None
}

/// `doc.get_toc()`: [level, title, 1-based page (-1 when external or missing)]
pub fn toc(pdf: &Pdf) -> Vec<(i32, String, i64)> {
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return vec![];
    };
    let pages: HashMap<ObjRef, usize> = pdf
        .pages()
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.raw().obj_id().map(|id| (ObjRef::from(id), i)))
        .collect();
    let dests_dict = root.get::<Dict<'_>>(b"Dests");
    let names_tree = root
        .get::<Dict<'_>>(b"Names")
        .and_then(|n| n.get::<Dict<'_>>(b"Dests"));
    let resolve_named = |key: &[u8]| -> Option<Object<'_>> {
        if let Some(d) = &dests_dict
            && let Some(v) = d.get::<Object<'_>>(key)
        {
            return Some(v);
        }
        names_tree
            .as_ref()
            .and_then(|t| name_tree_lookup(t, key, 0))
    };
    // (resolved page index, internal)
    let dest_page = |o: Object<'_>| -> (Option<usize>, bool) {
        let mut o = o;
        for _ in 0..4 {
            match o {
                Object::Array(a) => {
                    let first = a.raw_iter().next();
                    let r = first.and_then(|f| match f {
                        hayro::hayro_syntax::object::MaybeRef::Ref(r) => pages.get(&r).copied(),
                        hayro::hayro_syntax::object::MaybeRef::NotRef(Object::Number(n)) => {
                            Some(n.as_f64() as usize)
                        }
                        _ => None,
                    });
                    // MuPDF sends a destination whose page it cannot find to the first page
                    return (Some(r.unwrap_or(0)), true);
                }
                Object::Dict(d) => match d.get::<Array<'_>>(b"D") {
                    Some(a) => o = Object::Array(a),
                    None => return (None, true),
                },
                Object::Name(n) => match resolve_named(n.as_ref()) {
                    Some(v) => o = v,
                    None => return (None, true),
                },
                Object::String(s) => match resolve_named(s.as_bytes()) {
                    Some(v) => o = v,
                    None => return (None, true),
                },
                _ => return (None, true),
            }
        }
        (None, true)
    };
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    fn walk<'a>(
        item: Option<Dict<'a>>,
        lvl: i32,
        out: &mut Vec<(i32, String, i64)>,
        seen: &mut std::collections::HashSet<Vec<u8>>,
        dest_page: &dyn Fn(Object<'a>) -> (Option<usize>, bool),
    ) {
        let mut cur = item;
        while let Some(d) = cur {
            if !seen.insert(d.data().to_vec()) {
                break;
            }
            let title = d
                .get::<hayro::hayro_syntax::object::String<'a>>(b"Title")
                .map(|s| text_string(s.as_bytes()))
                .unwrap_or_default();
            let title = if title.is_empty() {
                " ".to_string()
            } else {
                title
            };
            let page = if let Some(dest) = d.get::<Object<'a>>(b"Dest") {
                match dest_page(dest) {
                    (Some(p), _) => p as i64 + 1,
                    (None, _) => 0,
                }
            } else if let Some(a) = d.get::<Dict<'a>>(b"A") {
                match a.get::<Name<'a>>(b"S").as_ref().map(|n| n.as_str()) {
                    Some("GoTo") => match a.get::<Object<'a>>(b"D").map(dest_page) {
                        Some((Some(p), _)) => p as i64 + 1,
                        _ => 0,
                    },
                    _ => -1,
                }
            } else {
                -1
            };
            out.push((lvl, title, page));
            walk(d.get::<Dict<'a>>(b"First"), lvl + 1, out, seen, dest_page);
            cur = d.get::<Dict<'a>>(b"Next");
        }
    }
    if let Some(o) = root.get::<Dict<'_>>(b"Outlines") {
        walk(
            o.get::<Dict<'_>>(b"First"),
            1,
            &mut out,
            &mut seen,
            &dest_page,
        );
    }
    out
}

// ---------------------------------------------------------------- documents

struct Caches<'a> {
    interp: InterpreterCache<'a>,
    render: hayro::RenderCache<'a>,
}

self_cell::self_cell!(
    struct Inner {
        owner: Pdf,
        #[not_covariant]
        dependent: Caches,
    }
);

/// A PDF read with hayro, with the caches (fonts, objects, glyphs) kept across pages.
pub struct HyDoc {
    inner: Inner,
    fonts: std::cell::RefCell<Fonts>,
    /// virtual pages: (source page, x range of the part of it shown), for split spreads
    views: Option<Vec<View>>,
}

pub use crate::pdf::View;

impl HyDoc {
    pub fn open(path: &str) -> crate::types::Res<HyDoc> {
        let pdf = Pdf::new(std::fs::read(path)?)
            .map_err(|e| format!("hayro cannot open {path}: {e:?}"))?;
        Ok(HyDoc {
            inner: Inner::new(pdf, |_| Caches {
                interp: InterpreterCache::new(),
                render: hayro::RenderCache::new(),
            }),
            fonts: Default::default(),
            views: None,
        })
    }

    /// Show these virtual pages instead of the document's pages.
    pub fn set_views(&mut self, views: Vec<View>) {
        self.views = Some(views);
    }

    pub fn views(&self) -> Option<&Vec<View>> {
        self.views.as_ref()
    }

    fn view(&self, pno: usize) -> View {
        self.views.as_ref().map_or((pno, None), |v| v[pno])
    }

    pub fn page_count(&self) -> usize {
        self.views
            .as_ref()
            .map_or_else(|| self.inner.borrow_owner().pages().len(), |v| v.len())
    }

    pub fn toc(&self) -> Vec<(i32, String, i64)> {
        toc(self.inner.borrow_owner())
    }

    /// `(page.rect, page.rotation)`
    pub fn page_box(&self, pno: usize) -> (Rect, i32) {
        let (src, view) = self.view(pno);
        let p = &self.inner.borrow_owner().pages()[src];
        let mut r = bound(p);
        if let Some((a, b)) = view {
            r.x1 = b - a;
        }
        (r, rotation(p))
    }

    /// Run a page's content through the text, path and image device.
    pub fn run(&self, pno: usize) -> PageDev {
        let fonts = std::mem::take(&mut *self.fonts.borrow_mut());
        let (src, view) = self.view(pno);
        let mut dev = self
            .inner
            .with_dependent(|pdf, c| run(&pdf.pages()[src], &c.interp, false, fonts, view));
        *self.fonts.borrow_mut() = std::mem::take(&mut dev.fonts);
        dev
    }

    /// `page.get_pixmap(matrix=m, clip=clip)` on a white background: (width, height, RGBA samples)
    pub fn render(&self, pno: usize, m: [f32; 6], clip: Option<Rect>) -> (u16, u16, Vec<u8>) {
        use hayro::vello_cpu;
        let (src, view) = self.view(pno);
        let mut r = self.page_box(pno).0;
        self.inner.with_dependent(|pdf, c| {
            let page = &pdf.pages()[src];
            let m = Affine::new(m.map(|x| x as f64));
            let shift = Affine::translate((-view.map_or(0.0, |v| v.0), 0.0));
            if let Some(c) = clip {
                r = r.intersect(&c);
            }
            let b = m.transform_rect_bbox(hayro::kurbo::Rect::new(r.x0, r.y0, r.x1, r.y1));
            // fz_round_rect
            let (x0, y0) = ((b.x0 + 0.001).floor(), (b.y0 + 0.001).floor());
            let (x1, y1) = ((b.x1 - 0.001).ceil(), (b.y1 - 0.001).ceil());
            let (w, h) = (((x1 - x0).max(0.0)) as u16, ((y1 - y0).max(0.0)) as u16);
            if w == 0 || h == 0 {
                return (w, h, vec![]);
            }
            let t = Affine::translate((-x0, -y0))
                * m
                * shift
                * Affine::new(page.initial_transform(true).as_coeffs());
            let mut ctx = vello_cpu::RenderContext::new(w, h);
            hayro::render_into(
                page,
                &c.render,
                &InterpreterSettings::default(),
                &hayro::RenderSettings::default(),
                &mut ctx,
                t,
            );
            ctx.flush();
            let mut pix = vello_cpu::Pixmap::new(w, h);
            ctx.render_with(
                &mut pix,
                &mut vello_cpu::Resources::default(),
                vello_cpu::RasterizerSettings {
                    target_init: vello_cpu::TargetInit::Clear(
                        vello_cpu::color::palette::css::WHITE,
                    ),
                    ..Default::default()
                },
            );
            (w, h, pix.data_as_u8_slice().to_vec())
        })
    }
}
