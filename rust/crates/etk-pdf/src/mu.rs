//! The parts of PyMuPDF the converter relies on, reproduced on the `mupdf` crate: `Rect` arithmetic (done in
//! `float` by MuPDF), `page.get_text("dict")`, `page.get_image_info()`, `page.get_drawings()` and
//! `page.get_pixmap()`.
use mupdf::{Colorspace, Device, Document, IRect, Matrix, Page, Pixmap};
use mupdf_sys as sys;
use std::ffi::CStr;

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub const MIN_INF: f64 = -2147483648.0;
pub const MAX_INF: f64 = 2147483520.0;

/// `pymupdf.Rect`: coordinates are Python floats; union and intersection go through MuPDF in `float`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

fn f(x: f64) -> f64 {
    x as f32 as f64
}

impl Rect {
    pub const fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
        Rect { x0, y0, x1, y1 }
    }
    pub fn width(&self) -> f64 {
        (self.x1 - self.x0).max(0.0)
    }
    pub fn height(&self) -> f64 {
        (self.y1 - self.y0).max(0.0)
    }
    pub fn area(&self) -> f64 {
        self.width() * self.height()
    }
    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
    pub fn is_infinite(&self) -> bool {
        self.x0 == MIN_INF && self.y0 == MIN_INF && self.x1 == MAX_INF && self.y1 == MAX_INF
    }
    /// `self | r` (`Rect.include_rect`)
    pub fn union(&self, r: &Rect) -> Rect {
        if r.is_infinite() || self.is_infinite() {
            Rect::new(MIN_INF, MIN_INF, MAX_INF, MAX_INF)
        } else if r.is_empty() {
            *self
        } else if self.is_empty() {
            *r
        } else {
            Rect::new(
                f(self.x0.min(r.x0)),
                f(self.y0.min(r.y0)),
                f(self.x1.max(r.x1)),
                f(self.y1.max(r.y1)),
            )
        }
    }
    /// `self & r` (`Rect.intersect`)
    pub fn intersect(&self, r: &Rect) -> Rect {
        if r.is_infinite() {
            *self
        } else if self.is_infinite() || r.is_empty() {
            *r
        } else if self.is_empty() {
            *self
        } else {
            // fz_intersect_rect on float copies
            let (a, b) = (self.to_f32(), r.to_f32());
            Rect::new(
                f(a.x0.max(b.x0)),
                f(a.y0.max(b.y0)),
                f(a.x1.min(b.x1)),
                f(a.y1.min(b.y1)),
            )
        }
    }
    fn to_f32(self) -> Rect {
        Rect::new(f(self.x0), f(self.y0), f(self.x1), f(self.y1))
    }
    pub fn intersects(&self, r: &Rect) -> bool {
        !self.is_empty()
            && !self.is_infinite()
            && !r.is_empty()
            && !r.is_infinite()
            && self.x0 < r.x1
            && r.x0 < self.x1
            && self.y0 < r.y1
            && r.y0 < self.y1
    }
    /// `r in self` for a rect
    pub fn contains(&self, r: &Rect) -> bool {
        self.x0 <= r.x0
            && r.x0 <= r.x1
            && r.x1 <= self.x1
            && self.y0 <= r.y0
            && r.y0 <= r.y1
            && r.y1 <= self.y1
    }
    /// `Point in self` (fz_is_point_inside_rect, in float)
    pub fn contains_point(&self, x: f64, y: f64) -> bool {
        let (x, y, r) = (f(x), f(y), self.to_f32());
        x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1
    }
    pub fn tuple(&self) -> (f64, f64, f64, f64) {
        (self.x0, self.y0, self.x1, self.y1)
    }
    pub(crate) fn from_fz(r: sys::fz_rect) -> Rect {
        Rect::new(r.x0 as f64, r.y0 as f64, r.x1 as f64, r.y1 as f64)
    }
}

/// raw pointer held by a single-pointer wrapper of the `mupdf` crate
unsafe fn raw<T, P>(x: &T) -> *mut P {
    const { assert!(size_of::<T>() == size_of::<*mut P>()) };
    unsafe { *(x as *const T as *const *mut P) }
}

pub(crate) fn ctx() -> *mut sys::fz_context {
    let c = mupdf::Context::get();
    unsafe { raw::<_, sys::fz_context>(&c) }
}

pub fn page_ptr(p: &Page) -> *mut sys::fz_page {
    unsafe { raw::<_, sys::fz_page>(p) }
}

pub fn doc_ptr(d: &Document) -> *mut sys::fz_document {
    unsafe { raw::<_, sys::fz_document>(d) }
}

/// `page.rect`
pub fn bound(p: &Page) -> Rect {
    Rect::from_fz(unsafe { sys::fz_bound_page(ctx(), page_ptr(p)) })
}

pub const TEXT_PRESERVE_LIGATURES: u32 = 1;
pub const TEXT_PRESERVE_WHITESPACE: u32 = 2;
pub const TEXT_PRESERVE_IMAGES: u32 = 4;
pub const TEXT_MEDIABOX_CLIP: u32 = sys::FZ_STEXT_CLIP;
pub const TEXT_USE_CID_FOR_UNKNOWN_UNICODE: u32 = sys::FZ_STEXT_USE_CID_FOR_UNKNOWN_UNICODE;
pub const TEXTFLAGS_DICT: u32 = TEXT_PRESERVE_LIGATURES
    | TEXT_PRESERVE_WHITESPACE
    | TEXT_MEDIABOX_CLIP
    | TEXT_PRESERVE_IMAGES
    | TEXT_USE_CID_FOR_UNKNOWN_UNICODE;
pub const TEXTFLAGS_TEXT: u32 = TEXT_PRESERVE_LIGATURES
    | TEXT_PRESERVE_WHITESPACE
    | TEXT_MEDIABOX_CLIP
    | TEXT_USE_CID_FOR_UNKNOWN_UNICODE;

#[derive(Clone, Debug)]
pub struct Span {
    pub text: String,
    pub font: String,
    pub size: f64,
    pub flags: u32,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub spans: Vec<Span>,
    pub bbox: Rect,
    pub dir: (f64, f64),
    pub wmode: u8,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub bbox: Rect,
    pub lines: Vec<Line>,
}

#[derive(Clone, Copy)]
struct FR {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl FR {
    const EMPTY: FR = FR {
        x0: MAX_INF as f32,
        y0: MAX_INF as f32,
        x1: MIN_INF as f32,
        y1: MIN_INF as f32,
    };
    fn valid(&self) -> bool {
        self.x0 <= self.x1 && self.y0 <= self.y1
    }
    fn empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
    fn infinite(&self) -> bool {
        self.x0 == MIN_INF as f32
            && self.x1 == MAX_INF as f32
            && self.y0 == MIN_INF as f32
            && self.y1 == MAX_INF as f32
    }
    /// fz_union_rect
    fn union(self, b: FR) -> FR {
        if !b.valid() {
            return self;
        }
        if !self.valid() {
            return b;
        }
        if self.infinite() {
            return self;
        }
        if b.infinite() {
            return b;
        }
        FR {
            x0: self.x0.min(b.x0),
            y0: self.y0.min(b.y0),
            x1: self.x1.max(b.x1),
            y1: self.y1.max(b.y1),
        }
    }
    fn rect(self) -> Rect {
        Rect::new(
            self.x0 as f64,
            self.y0 as f64,
            self.x1 as f64,
            self.y1 as f64,
        )
    }
    fn from(r: sys::fz_rect) -> FR {
        FR {
            x0: r.x0,
            y0: r.y0,
            x1: r.x1,
            y1: r.y1,
        }
    }
    /// JM_rects_overlap
    fn overlaps(&self, b: &FR) -> bool {
        !(self.x0 >= b.x1 || self.y0 >= b.y1 || self.x1 <= b.x0 || self.y1 <= b.y0)
    }
}

fn font_name(font: *mut sys::fz_font) -> String {
    if font.is_null() {
        return String::new();
    }
    let name = unsafe { CStr::from_ptr(sys::fz_font_name(ctx(), font)) }
        .to_string_lossy()
        .into_owned();
    // JM_font_name: drop a subset prefix "ABCDEF+"
    match name.find('+') {
        Some(6) => name[7..].to_string(),
        _ => name,
    }
}

/// JM_char_quad: re-compute the quad when the font's ascender/descender make no sense
unsafe fn char_quad(line: &sys::fz_stext_line, ch: &sys::fz_stext_char) -> sys::fz_quad {
    if line.wmode != 0 || ch.font.is_null() {
        return ch.quad;
    }
    let c = ctx();
    let font = ch.font;
    let (mut asc, mut dsc) = unsafe {
        (
            sys::fz_font_ascender(c, font),
            sys::fz_font_descender(c, font),
        )
    };
    let fsize = ch.size;
    let mut asc_dsc = asc - dsc + f32::EPSILON;
    if asc_dsc >= 1.0 {
        return ch.quad;
    }
    if asc < 1e-3 {
        dsc = -0.1;
        asc = 0.9;
        asc_dsc = 1.0;
    }
    if asc_dsc < 1.0 {
        dsc /= asc_dsc;
        asc /= asc_dsc;
    }
    let asc_dsc = asc - dsc;
    let asc = asc * fsize / asc_dsc;
    let dsc = dsc * fsize / asc_dsc;
    let (cs, sn) = (line.dir.x, line.dir.y);
    let mut trm1 = sys::fz_matrix {
        a: cs,
        b: -sn,
        c: sn,
        d: cs,
        e: 0.0,
        f: 0.0,
    };
    let mut trm2 = sys::fz_matrix {
        a: cs,
        b: sn,
        c: -sn,
        d: cs,
        e: 0.0,
        f: 0.0,
    };
    if cs == -1.0 {
        trm1.d = 1.0;
        trm2.d = 1.0;
    }
    let xlate1 = sys::fz_matrix {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: -ch.origin.x,
        f: -ch.origin.y,
    };
    let xlate2 = sys::fz_matrix {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: ch.origin.x,
        f: ch.origin.y,
    };
    let mut q = unsafe { sys::fz_transform_quad(sys::fz_transform_quad(ch.quad, xlate1), trm1) };
    if cs == 1.0 && q.ul.y > 0.0 {
        q.ul.y = asc;
        q.ur.y = asc;
        q.ll.y = dsc;
        q.lr.y = dsc;
    } else {
        q.ul.y = -asc;
        q.ur.y = -asc;
        q.ll.y = -dsc;
        q.lr.y = -dsc;
    }
    if q.ll.x < 0.0 {
        q.ll.x = 0.0;
        q.ul.x = 0.0;
    }
    #[allow(clippy::float_equality_without_abs)] // as in PyMuPDF
    if q.lr.x - q.ll.x < f32::EPSILON {
        let glyph = unsafe { sys::fz_encode_character(c, font, ch.c) };
        if glyph != 0 {
            let fwidth = unsafe { sys::fz_advance_glyph(c, font, glyph, line.wmode as i32) };
            q.lr.x = q.ll.x + fwidth * fsize;
            q.ur.x = q.lr.x;
        }
    }
    unsafe { sys::fz_transform_quad(sys::fz_transform_quad(q, trm2), xlate2) }
}

/// JM_char_bbox
unsafe fn char_bbox(line: &sys::fz_stext_line, ch: &sys::fz_stext_char) -> FR {
    let q = unsafe { char_quad(line, ch) };
    let mut r = FR::from(unsafe { sys::fz_rect_from_quad(q) });
    if line.wmode != 0 && r.y1 < r.y0 + ch.size {
        r.y0 = r.y1 - ch.size;
    }
    r
}

/// make_escape + raw-unicode-escape decoding with errors="replace"
fn push_rune(s: &mut String, c: i32) {
    s.push(match c {
        0xd800..=0xdfff => '\u{fffd}',
        _ => char::from_u32(c as u32).unwrap_or('\u{fffd}'),
    });
}

fn font_flags(font: *mut sys::fz_font, line: &sys::fz_stext_line, ch: &sys::fz_stext_char) -> u32 {
    let c = ctx();
    let mut flags = 0;
    // detect_super_script
    if line.wmode == 0 && line.dir.x == 1.0 && line.dir.y == 0.0 && !line.first_char.is_null() {
        let first = unsafe { &*line.first_char };
        if ch.origin.y < first.origin.y - ch.size * 0.1 {
            flags += 1;
        }
    }
    if !font.is_null() {
        unsafe {
            flags += (sys::fz_font_is_italic(c, font) != 0) as u32 * 2;
            flags += (sys::fz_font_is_serif(c, font) != 0) as u32 * 4;
            flags += (sys::fz_font_is_monospaced(c, font) != 0) as u32 * 8;
            flags += (sys::fz_font_is_bold(c, font) != 0) as u32 * 16;
        }
    }
    flags
}

/// JM_make_spanlist: (spans, line rect)
unsafe fn spanlist(line: &sys::fz_stext_line, tp: FR) -> (Vec<Span>, FR) {
    #[derive(PartialEq)]
    struct Style {
        size: f32,
        flags: u32,
        char_flags: u16,
        font: String,
        argb: u32,
        bidi: u16,
    }
    let (mut spans, mut line_rect) = (vec![], FR::EMPTY);
    let mut old: Option<Style> = None;
    let (mut cur, mut span_rect) = (None::<Span>, FR::EMPTY);
    let mut p = line.first_char;
    while !p.is_null() {
        let ch = unsafe { &*p };
        p = ch.next;
        let r = unsafe { char_bbox(line, ch) };
        if !tp.overlaps(&r) && !tp.infinite() {
            continue;
        }
        let style = Style {
            size: ch.size,
            flags: font_flags(ch.font, line, ch),
            char_flags: ch.flags & !(sys::FZ_STEXT_SYNTHETIC as u16),
            font: font_name(ch.font),
            argb: ch.argb,
            bidi: ch.bidi,
        };
        if old.as_ref() != Some(&style) {
            if let Some(s) = cur.take() {
                line_rect = line_rect.union(span_rect);
                spans.push(s);
            }
            cur = Some(Span {
                text: String::new(),
                font: style.font.clone(),
                size: style.size as f64,
                flags: style.flags,
            });
            span_rect = r;
            old = Some(style);
        }
        span_rect = span_rect.union(r);
        push_rune(&mut cur.as_mut().unwrap().text, ch.c);
    }
    if let Some(s) = cur
        && !span_rect.empty()
    {
        spans.push(s);
        line_rect = line_rect.union(span_rect);
    }
    (spans, line_rect)
}

/// A structured-text page made like PyMuPDF's `page.get_textpage()`: the page is derotated meanwhile, and
/// annotations and widgets are included (`fz_run_page`).
struct SText(*mut sys::fz_stext_page);

impl Drop for SText {
    fn drop(&mut self) {
        unsafe { sys::fz_drop_stext_page(ctx(), self.0) }
    }
}

pub(crate) fn check(err: *mut sys::mupdf_error_t, what: &str) -> Res<()> {
    if err.is_null() {
        return Ok(());
    }
    let msg = unsafe {
        let m = (*err).message;
        let m = if m.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(m).to_string_lossy().into_owned()
        };
        sys::mupdf_drop_error(err);
        m
    };
    Err(format!("MuPDF error in {what}: {msg}").into())
}

fn stext(page: &Page, flags: u32) -> Res<SText> {
    let rot = rotation(page);
    if rot != 0 {
        set_rotation(page, 0);
    }
    let c = ctx();
    let r = (|| -> Res<SText> {
        let tp = SText(unsafe { sys::fz_new_stext_page(c, sys::fz_bound_page(c, page_ptr(page))) });
        let mut err = std::ptr::null_mut();
        let dev = unsafe { sys::mupdf_new_stext_device(c, tp.0, flags as i32, &mut err) };
        check(err, "stext device")?;
        let id = sys::fz_matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        };
        unsafe { sys::mupdf_run_page(c, page_ptr(page), dev, id, std::ptr::null_mut(), &mut err) };
        unsafe {
            sys::fz_close_device(c, dev);
            sys::fz_drop_device(c, dev);
        }
        check(err, "run page")?;
        Ok(tp)
    })();
    if rot != 0 {
        set_rotation(page, rot);
    }
    r
}

/// `page.get_text("dict", flags=flags, sort=sort)["blocks"]`, text blocks only
pub fn text_dict(page: &Page, flags: u32, sort: bool) -> Res<Vec<Block>> {
    let tpage = stext(page, flags & !TEXT_PRESERVE_IMAGES)?;
    let tp = unsafe { &*tpage.0 };
    let tp_rect = FR::from(tp.mediabox);
    let mut out = vec![];
    let mut b = tp.first_block;
    while !b.is_null() {
        let block = unsafe { &*b };
        b = block.next;
        let bb = FR::from(block.bbox);
        if block.type_ != sys::FZ_STEXT_BLOCK_TEXT as i32 {
            continue;
        }
        // fz_intersect_rect then fz_is_empty_rect
        let inter = FR {
            x0: tp_rect.x0.max(bb.x0),
            y0: tp_rect.y0.max(bb.y0),
            x1: tp_rect.x1.min(bb.x1),
            y1: tp_rect.y1.min(bb.y1),
        };
        if !tp_rect.infinite() && inter.empty() {
            continue;
        }
        let (mut lines, mut block_rect) = (vec![], FR::EMPTY);
        let mut l = unsafe { block.u.t.first_line };
        while !l.is_null() {
            let line = unsafe { &*l };
            l = line.next;
            let lb = FR::from(line.bbox);
            let inter = FR {
                x0: tp_rect.x0.max(lb.x0),
                y0: tp_rect.y0.max(lb.y0),
                x1: tp_rect.x1.min(lb.x1),
                y1: tp_rect.y1.min(lb.y1),
            };
            if inter.empty() && !tp_rect.infinite() {
                continue;
            }
            let (spans, lr) = unsafe { spanlist(line, tp_rect) };
            block_rect = block_rect.union(lr);
            lines.push(Line {
                spans,
                bbox: lr.rect(),
                dir: (line.dir.x as f64, line.dir.y as f64),
                wmode: line.wmode,
            });
        }
        out.push(Block {
            bbox: block_rect.rect(),
            lines,
        });
    }
    if sort {
        // blocks.sort(key=lambda b: (b["bbox"][3], b["bbox"][0])), stable
        out.sort_by(|a, b| {
            (a.bbox.y1, a.bbox.x0)
                .partial_cmp(&(b.bbox.y1, b.bbox.x0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    Ok(out)
}

/// `page.get_text("text")`: whether the page holds any character (enough for `.strip()` tests)
pub fn plain_text(page: &Page) -> Res<String> {
    let mut s = String::new();
    for b in text_dict(page, TEXTFLAGS_TEXT, false)? {
        for l in b.lines {
            for sp in l.spans {
                s.push_str(&sp.text);
            }
            s.push('\n');
        }
    }
    Ok(s)
}

/// bboxes of `page.get_image_info()`
pub fn image_bboxes(page: &Page) -> Res<Vec<Rect>> {
    let tpage = stext(page, TEXT_PRESERVE_IMAGES)?;
    let tp = unsafe { &*tpage.0 };
    let mut out = vec![];
    let mut b = tp.first_block;
    while !b.is_null() {
        let block = unsafe { &*b };
        b = block.next;
        if block.type_ == sys::FZ_STEXT_BLOCK_IMAGE as i32 {
            out.push(Rect::from_fz(block.bbox));
        }
    }
    Ok(out)
}

/// `page.get_pixmap(matrix=m, clip=clip, colorspace=gray or rgb, alpha=False)`: (width, height, samples, pixmap)
pub fn render(page: &Page, m: [f32; 6], clip: Option<Rect>, gray: bool) -> Res<Pixmap> {
    let dl = page.to_display_list(true)?;
    let mat = Matrix::new(m[0], m[1], m[2], m[3], m[4], m[5]);
    let b = dl.bounds();
    let mut rect = sys::fz_rect {
        x0: b.x0,
        y0: b.y0,
        x1: b.x1,
        y1: b.y1,
    };
    let rclip = clip.map(|c| sys::fz_rect {
        x0: c.x0 as f32,
        y0: c.y0 as f32,
        x1: c.x1 as f32,
        y1: c.y1 as f32,
    });
    let fm = sys::fz_matrix {
        a: m[0],
        b: m[1],
        c: m[2],
        d: m[3],
        e: m[4],
        f: m[5],
    };
    unsafe {
        if let Some(rc) = rclip {
            rect = sys::fz_intersect_rect(rect, rc);
        }
        rect = sys::fz_transform_rect(rect, fm);
    }
    let ir = unsafe { sys::fz_round_rect(rect) };
    let cs = if gray {
        Colorspace::device_gray()
    } else {
        Colorspace::device_rgb()
    };
    let mut pix = Pixmap::new_with_rect(&cs, IRect::new(ir.x0, ir.y0, ir.x1, ir.y1), false)?;
    pix.clear_with(0xff)?;
    let (dev, area) = match rclip {
        Some(rc) => {
            let a = unsafe { sys::fz_transform_rect(rc, fm) };
            (
                Device::from_pixmap_with_clip(&pix, IRect::new(ir.x0, ir.y0, ir.x1, ir.y1))?,
                mupdf::Rect::new(a.x0, a.y0, a.x1, a.y1),
            )
        }
        None => (
            Device::from_pixmap(&pix)?,
            mupdf::Rect::new(
                MIN_INF as f32,
                MIN_INF as f32,
                MAX_INF as f32,
                MAX_INF as f32,
            ),
        ),
    };
    dl.run(&dev, &mat, area)?;
    drop(dev);
    Ok(pix)
}

/// `pix.tobytes("png")`
pub fn png(pix: &Pixmap) -> Res<Vec<u8>> {
    let mut out = Vec::new();
    pix.write_to(&mut out, mupdf::ImageFormat::PNG)?;
    Ok(out)
}

// ---------------------------------------------------------------- page.get_drawings()

#[derive(Clone, Copy, PartialEq, Debug)]
struct P(f32, f32);

#[derive(Clone, PartialEq, Debug)]
enum Item {
    L(P, P),
    C(P, P, P, P),
    Re([f32; 4], i8),
    Qu([P; 4]),
}

/// One path of `page.get_drawings()`, with the keys the converter reads.
#[derive(Clone, Debug)]
pub struct Draw {
    /// "f", "s" or "fs"
    pub kind: &'static str,
    pub rect: Rect,
    /// fill colour as RGB; empty when the path had no colourspace (Python: `()`), None for a pure stroke
    pub fill: Option<Vec<f32>>,
    items: Vec<Item>,
}

struct Walk {
    items: Vec<Item>,
    rect: Option<sys::fz_rect>,
    linecount: u32,
    last: P,
    first: P,
    havemove: bool,
    ctm: sys::fz_matrix,
    fill: bool,
}

impl Default for Walk {
    fn default() -> Self {
        Walk {
            items: vec![],
            rect: None,
            linecount: 0,
            last: P(0.0, 0.0),
            first: P(0.0, 0.0),
            havemove: false,
            ctm: sys::fz_matrix {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: 0.0,
                f: 0.0,
            },
            fill: false,
        }
    }
}

impl Walk {
    fn tp(&self, x: f32, y: f32) -> P {
        let p = unsafe { sys::fz_transform_point(sys::fz_point { x, y }, self.ctm) };
        P(p.x, p.y)
    }
    fn include(&mut self, p: P) {
        let r = self.rect.get_or_insert(sys::fz_rect {
            x0: p.0,
            y0: p.1,
            x1: p.0,
            y1: p.1,
        });
        *r = unsafe { sys::fz_include_point_in_rect(*r, sys::fz_point { x: p.0, y: p.1 }) };
    }
    /// jm_checkrect
    fn checkrect(&mut self) -> bool {
        self.linecount = 0;
        let n = self.items.len();
        let (Item::L(ll, lr), Item::L(ur, ul)) = (&self.items[n - 3], &self.items[n - 1]) else {
            return false;
        };
        let (ll, lr, ur, ul) = (*ll, *lr, *ur, *ul);
        if ll.1 != lr.1 || ll.0 != ul.0 || ur.1 != ul.1 || ur.0 != lr.0 {
            return false;
        }
        let it = if ul.1 < lr.1 {
            Item::Re([ul.0, ul.1, lr.0, lr.1], 1)
        } else {
            Item::Re([ll.0, ll.1, ur.0, ur.1], -1)
        };
        self.items.truncate(n - 3);
        self.items.push(it);
        true
    }
    /// jm_checkquad
    fn checkquad(&mut self) {
        let n = self.items.len();
        let mut f = [0f32; 8];
        let mut lp = P(0.0, 0.0);
        for i in 0..4 {
            if let Item::L(a, b) = self.items[n - 4 + i] {
                f[i * 2] = a.0;
                f[i * 2 + 1] = a.1;
                lp = b;
            }
        }
        if lp.0 != f[0] || lp.1 != f[1] {
            return;
        }
        self.linecount = 0;
        let q = [P(f[0], f[1]), P(f[6], f[7]), P(f[2], f[3]), P(f[4], f[5])];
        self.items.truncate(n - 4);
        self.items.push(Item::Qu(q));
    }
}

impl mupdf::path::PathWalker for &mut Walk {
    fn move_to(&mut self, x: f32, y: f32) {
        self.last = self.tp(x, y);
        if self.rect.is_none() {
            self.rect = Some(sys::fz_rect {
                x0: self.last.0,
                y0: self.last.1,
                x1: self.last.0,
                y1: self.last.1,
            });
        }
        self.first = self.last;
        self.havemove = true;
        self.linecount = 0;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.tp(x, y);
        self.include(p);
        self.items.push(Item::L(self.last, p));
        self.last = p;
        self.linecount += 1;
        if self.linecount == 4 && !self.fill {
            self.checkquad();
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32) {
        self.linecount = 0;
        let (p1, p2, p3) = (self.tp(x1, y1), self.tp(x2, y2), self.tp(x3, y3));
        self.include(p1);
        self.include(p2);
        self.include(p3);
        self.items.push(Item::C(self.last, p1, p2, p3));
        self.last = p3;
    }
    fn close(&mut self) {
        if self.linecount == 3 && self.checkrect() {
            return;
        }
        self.linecount = 0;
        if self.havemove && self.last != self.first {
            self.items.push(Item::L(self.last, self.first));
            self.last = self.first;
        }
        self.havemove = false;
    }
}

struct LineArt {
    out: std::rc::Rc<std::cell::RefCell<Vec<Draw>>>,
    walk: Walk,
}

impl LineArt {
    fn path(&mut self, path: &mupdf::Path, ctm: Matrix, fill: bool) -> bool {
        let w = &mut self.walk;
        w.items.clear();
        w.rect = None;
        w.linecount = 0;
        w.last = P(0.0, 0.0);
        w.ctm = sys::fz_matrix {
            a: ctm.a,
            b: ctm.b,
            c: ctm.c,
            d: ctm.d,
            e: ctm.e,
            f: ctm.f,
        };
        w.fill = fill;
        let _ = path.walk(&mut self.walk);
        !self.walk.items.is_empty()
    }
    fn rect(&self) -> Rect {
        match self.walk.rect {
            Some(r) => Rect::from_fz(r),
            None => Rect::new(MIN_INF, MIN_INF, MAX_INF, MAX_INF),
        }
    }
    /// jm_append_merge
    fn append(&mut self, d: Draw) {
        let mut out = self.out.borrow_mut();
        if d.kind == "s"
            && let Some(prev) = out.last_mut()
            && prev.kind == "f"
            && prev.items == d.items
        {
            prev.kind = "fs";
            return;
        }
        out.push(d);
    }
}

fn rgb(cs: &Colorspace, color: &[f32]) -> Vec<f32> {
    if unsafe { raw::<_, sys::fz_colorspace>(cs) }.is_null() {
        return vec![];
    }
    match cs.convert_color(
        color,
        &Colorspace::device_rgb(),
        None,
        mupdf::ColorParams::default(),
    ) {
        Ok(v) => v.into_iter().take(3).collect(),
        Err(_) => vec![],
    }
}

impl mupdf::NativeDevice for LineArt {
    fn fill_path(
        &mut self,
        path: &mupdf::Path,
        _eo: bool,
        ctm: Matrix,
        cs: &Colorspace,
        color: &[f32],
        _a: f32,
        _cp: mupdf::ColorParams,
    ) {
        if !self.path(path, ctm, true) {
            return;
        }
        let d = Draw {
            kind: "f",
            rect: self.rect(),
            fill: Some(rgb(cs, color)),
            items: std::mem::take(&mut self.walk.items),
        };
        self.append(d);
    }
    fn stroke_path(
        &mut self,
        path: &mupdf::Path,
        _st: &mupdf::StrokeState,
        ctm: Matrix,
        _cs: &Colorspace,
        _color: &[f32],
        _a: f32,
        _cp: mupdf::ColorParams,
    ) {
        if !self.path(path, ctm, false) {
            return;
        }
        let d = Draw {
            kind: "s",
            rect: self.rect(),
            fill: None,
            items: std::mem::take(&mut self.walk.items),
        };
        self.append(d);
    }
}

fn pdf_page(page: &Page) -> *mut sys::pdf_page {
    unsafe { sys::pdf_page_from_fz_page(ctx(), page_ptr(page)) }
}

/// `page.rotation`
pub fn rotation(page: &Page) -> i32 {
    let pp = pdf_page(page);
    if pp.is_null() {
        return 0;
    }
    let mut r = unsafe {
        let name = sys::PDF_ENUM_NAME_Rotate as usize as *mut sys::pdf_obj;
        sys::pdf_to_int(ctx(), sys::pdf_dict_get_inheritable(ctx(), (*pp).obj, name))
    };
    while r < 0 {
        r += 360;
    }
    while r >= 360 {
        r -= 360;
    }
    if r % 90 != 0 { 0 } else { r }
}

fn set_rotation(page: &Page, r: i32) {
    let mut err: *mut sys::mupdf_error_t = std::ptr::null_mut();
    unsafe { sys::mupdf_pdf_page_set_rotation(ctx(), pdf_page(page), r, &mut err) };
    if !err.is_null() {
        unsafe { sys::mupdf_drop_error(err) };
    }
}

/// `page.get_drawings()` (paths only: the converter ignores clips, groups, shades and images)
pub fn drawings(page: &Page) -> Res<Vec<Draw>> {
    let rot = rotation(page);
    if rot != 0 {
        set_rotation(page, 0);
    }
    let out = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let dev = Device::from_native(LineArt {
        out: out.clone(),
        walk: Walk::default(),
    })?;
    let r = page.run(&dev, &Matrix::IDENTITY);
    drop(dev);
    if rot != 0 {
        set_rotation(page, rot);
    }
    r?;
    Ok(out.take())
}

// ---------------------------------------------------------------- isolated render workers

/// A MuPDF context of its own (store, caches) and a document opened in it: a render worker that shares nothing
/// with the rest of the process, as Python's worker processes do. Threads sharing one store would see each other's
/// decoded image tiles evicted or reused and give pixels that depend on timing.
pub struct Isolated {
    ctx: *mut sys::fz_context,
    doc: *mut sys::fz_document,
}

static MUTEXES: [parking_lot::RawMutex; sys::FZ_LOCK_MAX as usize] =
    [<parking_lot::RawMutex as lock_api::RawMutex>::INIT; sys::FZ_LOCK_MAX as usize];

unsafe extern "C" fn fz_lock(_: *mut std::ffi::c_void, i: std::ffi::c_int) {
    lock_api::RawMutex::lock(&MUTEXES[i as usize]);
}

unsafe extern "C" fn fz_unlock(_: *mut std::ffi::c_void, i: std::ffi::c_int) {
    unsafe { lock_api::RawMutex::unlock(&MUTEXES[i as usize]) };
}

/// the lock callbacks (no user data: the pointer is always null, so sharing it is sound)
struct Locks(sys::fz_locks_context);
unsafe impl Sync for Locks {}

static LOCKS: Locks = Locks(sys::fz_locks_context {
    user: std::ptr::null_mut(),
    lock: Some(fz_lock),
    unlock: Some(fz_unlock),
});

impl Drop for Isolated {
    fn drop(&mut self) {
        unsafe {
            if !self.doc.is_null() {
                sys::fz_drop_document(self.ctx, self.doc);
            }
            sys::fz_drop_context(self.ctx);
        }
    }
}

impl Isolated {
    pub fn open(path: &str) -> Res<Isolated> {
        // MuPDF keeps some process-wide state, so even unshared contexts need the lock callbacks
        // (the version must be the bundled MuPDF's, fitz/version.h, or MuPDF refuses to make the context)
        let ctx = unsafe {
            sys::fz_new_context_imp(
                std::ptr::null(),
                &LOCKS.0,
                sys::FZ_STORE_DEFAULT as usize,
                c"1.27.2".as_ptr(),
            )
        };
        if ctx.is_null() {
            return Err("cannot create a MuPDF context".into());
        }
        unsafe {
            // quiet, like the mupdf crate's contexts
            sys::fz_set_warning_callback(ctx, None, std::ptr::null_mut());
            sys::fz_set_error_callback(ctx, None, std::ptr::null_mut());
            sys::fz_register_document_handlers(ctx);
        }
        let mut me = Isolated {
            ctx,
            doc: std::ptr::null_mut(),
        };
        let c = std::ffi::CString::new(path)?;
        let mut err = std::ptr::null_mut();
        me.doc = unsafe { sys::mupdf_open_document(ctx, c.as_ptr(), &mut err) };
        check(err, "open document")?;
        Ok(me)
    }

    /// `render(page, m, Some(clip), gray=true)` then PNG, None when blank (see `blank`)
    pub fn render_png(&self, pno: usize, clip: &Rect, m: [f32; 6]) -> Res<Option<Vec<u8>>> {
        let c = self.ctx;
        let mut err = std::ptr::null_mut();
        unsafe {
            let page = sys::mupdf_load_page(c, self.doc, pno as i32, &mut err);
            check(err, "load page")?;
            let dl = sys::mupdf_page_to_display_list(c, page, true, &mut err);
            sys::fz_drop_page(c, page);
            check(err, "display list")?;
            let fm = sys::fz_matrix {
                a: m[0],
                b: m[1],
                c: m[2],
                d: m[3],
                e: m[4],
                f: m[5],
            };
            let rc = sys::fz_rect {
                x0: clip.x0 as f32,
                y0: clip.y0 as f32,
                x1: clip.x1 as f32,
                y1: clip.y1 as f32,
            };
            let rect = sys::fz_transform_rect(
                sys::fz_intersect_rect(sys::fz_bound_display_list(c, dl), rc),
                fm,
            );
            let ir = sys::fz_round_rect(rect);
            let pix = sys::mupdf_new_pixmap(
                c,
                sys::fz_device_gray(c),
                ir.x0,
                ir.y0,
                ir.x1 - ir.x0,
                ir.y1 - ir.y0,
                false,
                &mut err,
            );
            if let Err(e) = check(err, "new pixmap") {
                sys::fz_drop_display_list(c, dl);
                return Err(e);
            }
            let res = (|| -> Res<Option<Vec<u8>>> {
                let mut err = std::ptr::null_mut();
                sys::mupdf_clear_pixmap_with_value(c, pix, 0xff, &mut err);
                check(err, "clear pixmap")?;
                let dev = sys::mupdf_new_draw_device(c, pix, ir, &mut err);
                check(err, "draw device")?;
                sys::mupdf_display_list_run(
                    c,
                    dl,
                    dev,
                    fm,
                    sys::fz_transform_rect(rc, fm),
                    std::ptr::null_mut(),
                    &mut err,
                );
                sys::fz_close_device(c, dev);
                sys::fz_drop_device(c, dev);
                check(err, "run display list")?;
                let n = (sys::fz_pixmap_width(c, pix) * sys::fz_pixmap_height(c, pix)) as usize;
                let samples = std::slice::from_raw_parts(sys::fz_pixmap_samples(c, pix), n);
                if blank(samples) {
                    return Ok(None);
                }
                let buf = sys::mupdf_pixmap_get_image_data(c, pix, 0, &mut err); // ImageFormat::PNG
                check(err, "png")?;
                let mut data = std::ptr::null_mut();
                let len = sys::fz_buffer_storage(c, buf, &mut data);
                let out = std::slice::from_raw_parts(data, len).to_vec();
                sys::fz_drop_buffer(c, buf);
                Ok(Some(out))
            })();
            sys::fz_drop_pixmap(c, pix);
            sys::fz_drop_display_list(c, dl);
            res
        }
    }
}

/// A figure render with (almost) no ink: an empty box, a blank scanned page.
pub fn blank(samples: &[u8]) -> bool {
    let sub: Vec<u8> = samples.iter().step_by(7).copied().collect();
    let dark = sub.iter().filter(|&&v| v < 170).count();
    (dark as f64) < 20f64.max(sub.len() as f64 * 0.002)
}
