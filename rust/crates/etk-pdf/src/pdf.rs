//! The PDF layer the converter reads through, on hayro (`hy`).
use crate::hy;
use crate::types::{Block, Draw, Rect, Res, blank};
use std::cell::OnceCell;

/// [level, title, 1-based page (-1 when external or missing)]
pub type Toc = Vec<(i32, String, i64)>;

/// A virtual page: a source page, whole or only the part between two x positions (half of a spread)
pub type View = (usize, Option<(f64, f64)>);

/// See `Doc::opener`
#[derive(Clone)]
pub struct Opener {
    pub path: String,
    pub views: Option<Vec<View>>,
}

impl Opener {
    pub fn open(&self) -> Res<Doc> {
        let mut d = Doc::open(&self.path)?;
        if let Some(v) = &self.views {
            d.set_views(v.clone());
        }
        Ok(d)
    }
}

pub struct Doc {
    doc: hy::HyDoc,
    path: String,
}

pub struct Page<'a> {
    doc: &'a hy::HyDoc,
    pno: usize,
    dev: OnceCell<hy::PageDev>,
}

/// A rendered page area: gray or RGB samples, no alpha
pub struct Pix {
    pub width: u32,
    pub height: u32,
    pub gray: bool,
    pub samples: Vec<u8>,
}

impl Doc {
    pub fn open(path: &str) -> Res<Doc> {
        Ok(Doc {
            doc: hy::HyDoc::open(path)?,
            path: path.to_string(),
        })
    }

    /// Show these virtual pages (source page, x range) instead of the document's pages.
    pub fn set_views(&mut self, views: Vec<View>) {
        self.doc.set_views(views);
    }

    /// What another thread needs to open the same document, with the same virtual pages
    pub fn opener(&self) -> Opener {
        Opener {
            path: self.path.clone(),
            views: self.doc.views().cloned(),
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn page_count(&self) -> Res<usize> {
        Ok(self.doc.page_count())
    }

    pub fn page(&self, pno: usize) -> Res<Page<'_>> {
        Ok(Page {
            doc: &self.doc,
            pno,
            dev: OnceCell::new(),
        })
    }

    /// `doc.get_toc()`
    pub fn toc(&self) -> Res<Toc> {
        Ok(self.doc.toc())
    }

    /// Render a page area to PNG (for figures).
    pub fn render_png(&self, pno: usize, clip: &Rect, m: [f32; 6]) -> Res<Option<Vec<u8>>> {
        let pix = self.page(pno)?.render(m, Some(*clip), true)?;
        if blank(&pix.samples) {
            return Ok(None);
        }
        Ok(Some(pix.png()?))
    }
}

impl Page<'_> {
    fn dev(&self) -> &hy::PageDev {
        self.dev.get_or_init(|| self.doc.run(self.pno))
    }

    /// `page.rect`
    pub fn bound(&self) -> Rect {
        self.doc.page_box(self.pno).0
    }

    /// `page.rotation`
    pub fn rotation(&self) -> i32 {
        self.doc.page_box(self.pno).1
    }

    /// `page.get_text("dict", flags=TEXTFLAGS_DICT & ~TEXT_PRESERVE_IMAGES, sort=sort)["blocks"]` (text blocks)
    pub fn text_dict(&self, sort: bool) -> Res<Vec<Block>> {
        Ok(hy::text_dict(self.dev(), sort))
    }

    /// `page.get_text()`
    pub fn plain_text(&self) -> Res<String> {
        let mut s = String::new();
        for b in hy::text_dict(self.dev(), false) {
            for l in b.lines {
                l.spans.iter().for_each(|sp| s.push_str(&sp.text));
                s.push('\n');
            }
            s.push('\n');
        }
        Ok(s)
    }

    /// `[i["bbox"] for i in page.get_image_info()]`
    pub fn image_bboxes(&self) -> Res<Vec<Rect>> {
        Ok(self.dev().images.clone())
    }

    /// `page.get_drawings()`
    pub fn drawings(&self) -> Res<Vec<Draw>> {
        Ok(self
            .dev()
            .draws
            .iter()
            .map(|d| Draw {
                kind: d.kind,
                rect: d.rect,
                fill: d.fill.clone(),
            })
            .collect())
    }

    /// `page.get_pixmap(matrix=m, clip=clip, colorspace=gray or rgb, alpha=False)`
    pub fn render(&self, m: [f32; 6], clip: Option<Rect>, gray: bool) -> Res<Pix> {
        let (w, h, rgba) = self.doc.render(self.pno, m, clip);
        let px = rgba.as_chunks::<4>().0.iter();
        let samples = if gray {
            // MuPDF's rgb to gray, as 1.x and 2.x rendered
            px.map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 28 + 128) >> 8) as u8)
                .collect()
        } else {
            px.flat_map(|p| [p[0], p[1], p[2]]).collect()
        };
        Ok(Pix {
            width: w as u32,
            height: h as u32,
            gray,
            samples,
        })
    }
}

impl Pix {
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn samples(&self) -> &[u8] {
        &self.samples
    }
    /// `pix.tobytes("png")`
    pub fn png(&self) -> Res<Vec<u8>> {
        use image::ImageEncoder;
        let mut out = vec![];
        image::codecs::png::PngEncoder::new(&mut out).write_image(
            &self.samples,
            self.width,
            self.height,
            if self.gray {
                image::ExtendedColorType::L8
            } else {
                image::ExtendedColorType::Rgb8
            },
        )?;
        Ok(out)
    }
}
