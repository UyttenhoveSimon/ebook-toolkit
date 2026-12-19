//! The PDF layer the converter reads through: hayro (`hy`), or MuPDF (`mu`, cargo feature `mupdf`; with both,
//! chosen at run time with `ETK_PDF_ENGINE=mupdf`).
#[cfg(feature = "hayro")]
use crate::hy;
#[cfg(feature = "mupdf")]
use crate::mu;
use crate::types::{Block, Draw, Rect, Res, blank};
#[cfg(feature = "hayro")]
use std::cell::OnceCell;

/// [level, title, 1-based page (-1 when external or missing)]
pub type Toc = Vec<(i32, String, i64)>;

/// A virtual page: a source page, whole or only the part between two x positions (half of a spread)
pub type View = (usize, Option<(f64, f64)>);

/// See `Doc::opener`
#[derive(Clone)]
pub struct Opener {
    pub path: String,
    pub hayro: bool,
    pub views: Option<Vec<View>>,
}

impl Opener {
    pub fn open(&self) -> Res<Doc> {
        #[allow(unused_mut)]
        let mut d = Doc::open_engine(&self.path, self.hayro)?;
        #[cfg(feature = "hayro")]
        if let Some(v) = &self.views {
            d.set_views(v.clone());
        }
        Ok(d)
    }
}

pub enum Doc {
    #[cfg(feature = "mupdf")]
    Mu(mupdf::Document, String),
    #[cfg(feature = "hayro")]
    Hy(hy::HyDoc, String),
}

#[allow(clippy::large_enum_variant)]
pub enum Page<'a> {
    #[cfg(feature = "mupdf")]
    Mu(mupdf::Page, std::marker::PhantomData<&'a ()>),
    #[cfg(feature = "hayro")]
    Hy {
        doc: &'a hy::HyDoc,
        pno: usize,
        dev: OnceCell<hy::PageDev>,
    },
}

/// A rendered page area
pub enum Pix {
    #[cfg(feature = "mupdf")]
    Mu(mupdf::Pixmap),
    Raw {
        width: u32,
        height: u32,
        gray: bool,
        samples: Vec<u8>,
    },
}

/// The engine `Doc::open` uses
pub fn hayro_engine() -> bool {
    !cfg!(feature = "mupdf")
        || cfg!(feature = "hayro") && std::env::var("ETK_PDF_ENGINE").map_or(true, |v| v != "mupdf")
}

#[cfg(not(any(feature = "mupdf", feature = "hayro")))]
compile_error!("etk-pdf needs a PDF engine: feature `mupdf` or `hayro`");

impl Doc {
    pub fn open(path: &str) -> Res<Doc> {
        Doc::open_engine(path, hayro_engine())
    }

    #[cfg(feature = "mupdf")]
    pub fn open_mupdf(path: &str) -> Res<Doc> {
        Ok(Doc::Mu(mupdf::Document::open(path)?, path.to_string()))
    }

    #[cfg(feature = "hayro")]
    pub fn open_hayro(path: &str) -> Res<Doc> {
        Ok(Doc::Hy(hy::HyDoc::open(path)?, path.to_string()))
    }
    #[cfg(not(feature = "mupdf"))]
    pub fn open_mupdf(_path: &str) -> Res<Doc> {
        Err("built without the mupdf feature".into())
    }
    #[cfg(not(feature = "hayro"))]
    pub fn open_hayro(_path: &str) -> Res<Doc> {
        Err("built without the hayro feature".into())
    }

    /// The MuPDF document, for the MuPDF-only parts (spread splitting)
    #[cfg(feature = "mupdf")]
    pub fn mupdf(&self) -> Option<&mupdf::Document> {
        match self {
            #[cfg(feature = "mupdf")]
            Doc::Mu(d, _) => Some(d),
            #[cfg(feature = "hayro")]
            Doc::Hy(..) => None,
        }
    }

    /// Show these virtual pages (source page, x range) instead of the document's pages (hayro only).
    #[cfg(feature = "hayro")]
    pub fn set_views(&mut self, views: Vec<View>) {
        match self {
            Doc::Hy(d, _) => d.set_views(views),
            #[cfg(feature = "mupdf")]
            Doc::Mu(..) => {}
        }
    }

    /// What another thread needs to open the same document, with the same virtual pages
    pub fn opener(&self) -> Opener {
        Opener {
            path: self.path().to_string(),
            hayro: self.is_hayro(),
            views: match self {
                #[cfg(feature = "hayro")]
                Doc::Hy(d, _) => d.views().cloned(),
                #[cfg(feature = "mupdf")]
                Doc::Mu(..) => None,
            },
        }
    }

    fn open_engine(path: &str, hayro: bool) -> Res<Doc> {
        if hayro {
            Doc::open_hayro(path)
        } else {
            Doc::open_mupdf(path)
        }
    }

    pub fn is_hayro(&self) -> bool {
        match self {
            #[cfg(feature = "mupdf")]
            Doc::Mu(..) => false,
            #[cfg(feature = "hayro")]
            Doc::Hy(..) => true,
        }
    }

    pub fn path(&self) -> &str {
        match self {
            #[cfg(feature = "mupdf")]
            Doc::Mu(_, p) => p,
            #[cfg(feature = "hayro")]
            Doc::Hy(_, p) => p,
        }
    }

    pub fn page_count(&self) -> Res<usize> {
        Ok(match self {
            #[cfg(feature = "mupdf")]
            Doc::Mu(d, _) => d.page_count()? as usize,
            #[cfg(feature = "hayro")]
            Doc::Hy(d, _) => d.page_count(),
        })
    }

    pub fn page(&self, pno: usize) -> Res<Page<'_>> {
        Ok(match self {
            #[cfg(feature = "mupdf")]
            Doc::Mu(d, _) => Page::Mu(d.load_page(pno as i32)?, std::marker::PhantomData),
            #[cfg(feature = "hayro")]
            Doc::Hy(d, _) => Page::Hy {
                doc: d,
                pno,
                dev: OnceCell::new(),
            },
        })
    }

    /// `doc.get_toc()`
    pub fn toc(&self) -> Res<Toc> {
        match self {
            #[cfg(feature = "mupdf")]
            Doc::Mu(d, _) => mu::get_toc(d),
            #[cfg(feature = "hayro")]
            Doc::Hy(d, _) => Ok(d.toc()),
        }
    }

    /// Render a page area to PNG (for figures).
    pub fn render_png(&self, pno: usize, clip: &Rect, m: [f32; 6]) -> Res<Option<Vec<u8>>> {
        let pix = self.page(pno)?.render(m, Some(*clip), true)?;
        if blank(pix.samples()) {
            return Ok(None);
        }
        Ok(Some(pix.png()?))
    }
}

impl Page<'_> {
    #[cfg(feature = "hayro")]
    fn dev(&self) -> &hy::PageDev {
        match self {
            Page::Hy { doc, pno, dev } => dev.get_or_init(|| doc.run(*pno)),
            #[cfg(feature = "mupdf")]
            Page::Mu(..) => unreachable!(),
        }
    }

    /// The MuPDF page, for the MuPDF-only parts (spread splitting)
    #[cfg(feature = "mupdf")]
    pub fn mupdf(&self) -> Option<&mupdf::Page> {
        match self {
            #[cfg(feature = "mupdf")]
            Page::Mu(p, _) => Some(p),
            #[cfg(feature = "hayro")]
            Page::Hy { .. } => None,
        }
    }

    /// `page.rect`
    pub fn bound(&self) -> Rect {
        match self {
            #[cfg(feature = "mupdf")]
            Page::Mu(p, _) => mu::bound(p),
            #[cfg(feature = "hayro")]
            Page::Hy { doc, pno, .. } => doc.page_box(*pno).0,
        }
    }

    /// `page.rotation`
    pub fn rotation(&self) -> i32 {
        match self {
            #[cfg(feature = "mupdf")]
            Page::Mu(p, _) => mu::rotation(p),
            #[cfg(feature = "hayro")]
            Page::Hy { doc, pno, .. } => doc.page_box(*pno).1,
        }
    }

    /// `page.get_text("dict", flags=flags, sort=sort)["blocks"]` (text blocks only)
    #[cfg_attr(not(feature = "mupdf"), allow(unused_variables))]
    pub fn text_dict(&self, flags: u32, sort: bool) -> Res<Vec<Block>> {
        match self {
            #[cfg(feature = "mupdf")]
            Page::Mu(p, _) => mu::text_dict(p, flags, sort),
            #[cfg(feature = "hayro")]
            Page::Hy { .. } => Ok(hy::text_dict(self.dev(), sort)),
        }
    }

    /// `page.get_text()`
    pub fn plain_text(&self) -> Res<String> {
        match self {
            #[cfg(feature = "mupdf")]
            Page::Mu(p, _) => mu::plain_text(p),
            #[cfg(feature = "hayro")]
            Page::Hy { .. } => {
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
        }
    }

    /// `[i["bbox"] for i in page.get_image_info()]`
    pub fn image_bboxes(&self) -> Res<Vec<Rect>> {
        match self {
            #[cfg(feature = "mupdf")]
            Page::Mu(p, _) => mu::image_bboxes(p),
            #[cfg(feature = "hayro")]
            Page::Hy { .. } => Ok(self.dev().images.clone()),
        }
    }

    /// `page.get_drawings()`
    pub fn drawings(&self) -> Res<Vec<Draw>> {
        match self {
            #[cfg(feature = "mupdf")]
            Page::Mu(p, _) => mu::drawings(p),
            #[cfg(feature = "hayro")]
            Page::Hy { .. } => Ok(self
                .dev()
                .draws
                .iter()
                .map(|d| Draw {
                    kind: d.kind,
                    rect: d.rect,
                    fill: d.fill.clone(),
                })
                .collect()),
        }
    }

    /// `page.get_pixmap(matrix=m, clip=clip, colorspace=gray or rgb, alpha=False)`
    pub fn render(&self, m: [f32; 6], clip: Option<Rect>, gray: bool) -> Res<Pix> {
        match self {
            #[cfg(feature = "mupdf")]
            Page::Mu(p, _) => Ok(Pix::Mu(mu::render(p, m, clip, gray)?)),
            #[cfg(feature = "hayro")]
            Page::Hy { doc, pno, .. } => {
                let (w, h, rgba) = doc.render(*pno, m, clip);
                let samples = if gray {
                    // MuPDF's rgb to gray
                    rgba.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| {
                            ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 28 + 128) >> 8)
                                as u8
                        })
                        .collect()
                } else {
                    rgba.as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| [p[0], p[1], p[2]])
                        .collect()
                };
                Ok(Pix::Raw {
                    width: w as u32,
                    height: h as u32,
                    gray,
                    samples,
                })
            }
        }
    }
}

impl Pix {
    pub fn width(&self) -> u32 {
        match self {
            #[cfg(feature = "mupdf")]
            Pix::Mu(p) => p.width(),
            Pix::Raw { width, .. } => *width,
        }
    }
    pub fn height(&self) -> u32 {
        match self {
            #[cfg(feature = "mupdf")]
            Pix::Mu(p) => p.height(),
            Pix::Raw { height, .. } => *height,
        }
    }
    pub fn samples(&self) -> &[u8] {
        match self {
            #[cfg(feature = "mupdf")]
            Pix::Mu(p) => p.samples(),
            Pix::Raw { samples, .. } => samples,
        }
    }
    /// `pix.tobytes("png")`
    pub fn png(&self) -> Res<Vec<u8>> {
        match self {
            #[cfg(feature = "mupdf")]
            Pix::Mu(p) => mu::png(p),
            Pix::Raw {
                width,
                height,
                gray,
                samples,
            } => {
                use image::ImageEncoder;
                let mut out = vec![];
                image::codecs::png::PngEncoder::new(&mut out).write_image(
                    samples,
                    *width,
                    *height,
                    if *gray {
                        image::ExtendedColorType::L8
                    } else {
                        image::ExtendedColorType::Rgb8
                    },
                )?;
                Ok(out)
            }
        }
    }
}
