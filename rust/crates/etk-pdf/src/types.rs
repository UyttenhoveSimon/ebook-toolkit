//! Engine-neutral PDF types: PyMuPDF's `Rect` (with MuPDF's `float` arithmetic), the `get_text("dict")`
//! blocks and the `get_drawings()` paths the converter reads.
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
}

pub const TEXT_PRESERVE_LIGATURES: u32 = 1;
pub const TEXT_PRESERVE_WHITESPACE: u32 = 2;
pub const TEXT_PRESERVE_IMAGES: u32 = 4;
pub const TEXT_MEDIABOX_CLIP: u32 = 64;
pub const TEXT_USE_CID_FOR_UNKNOWN_UNICODE: u32 = 128;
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

/// One path of `page.get_drawings()`, with the keys the converter reads.
#[derive(Clone, Debug)]
pub struct Draw {
    /// "f", "s" or "fs"
    pub kind: &'static str,
    pub rect: Rect,
    /// fill colour as RGB; empty when the path had no colourspace (Python: `()`), None for a pure stroke
    pub fill: Option<Vec<f32>>,
}

/// A figure render with (almost) no ink: an empty box, a blank scanned page.
pub fn blank(samples: &[u8]) -> bool {
    let sub: Vec<u8> = samples.iter().step_by(7).copied().collect();
    let dark = sub.iter().filter(|&&v| v < 170).count();
    (dark as f64) < 20f64.max(sub.len() as f64 * 0.002)
}
