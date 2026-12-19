//! High-level PDF -> EPUB conversion (port of `pdf/converter.py`).
use crate::builder::Builder;
use crate::mu::{self, Rect, Res, ctx, doc_ptr, page_ptr};
use crate::py::*;
use crate::writer::write_epub;
use mupdf::pdf::PdfDocument;
use mupdf::{Document, Page};
use mupdf_sys as sys;
use std::collections::HashMap;

/// [level, title, 1-based page (-1 when external or missing)]
pub type Toc = Vec<(i32, String, i64)>;

/// `doc.get_toc()`
pub fn get_toc(doc: &Document) -> Res<Toc> {
    fn walk(items: &[mupdf::Outline], lvl: i32, out: &mut Vec<(i32, String, i64)>) {
        for o in items {
            let title = if o.title.is_empty() {
                " ".to_string()
            } else {
                o.title.clone()
            };
            let page = match (&o.uri, &o.dest) {
                (Some(_), Some(d)) => d.loc.page_number as i64 + 1,
                (Some(u), None) if !external(u) => 0,
                _ => -1,
            };
            out.push((lvl, title, page));
            walk(&o.down, lvl + 1, out);
        }
    }
    let mut out = vec![];
    walk(&doc.outlines()?, 1, &mut out);
    Ok(out)
}

fn external(uri: &str) -> bool {
    let c = std::ffi::CString::new(uri).unwrap_or_default();
    unsafe { sys::fz_is_external_link(ctx(), c.as_ptr()) != 0 }
}

/// x of the gutter when a landscape page holds two book pages side by side, else None.
/// The gutter must cross no line of text, so splitting never cuts a line; stray 1-2 character OCR specks are ignored.
/// strict: both halves must hold text (used to recognise a spread document); else one side may be empty.
pub fn spread_gutter(page: &Page, strict: bool) -> Res<Option<f64>> {
    let pr = mu::bound(page);
    let (w, h) = (pr.width(), pr.height());
    if w < h * 1.15 {
        return Ok(None);
    }
    let mut lines = vec![];
    for b in mu::text_dict(page, 0, false)? {
        for l in b.lines {
            let t: String = l.spans.iter().map(|s| s.text.as_str()).collect();
            if len(strip(&t)) > 2 {
                lines.push(l.bbox);
            }
        }
    }
    let free: Vec<i64> = ((w * 0.3) as i64..=(w * 0.7) as i64)
        .filter(|&x| !lines.iter().any(|r| r.x0 < x as f64 && (x as f64) < r.x1))
        .collect();
    let Some(&x) = free.iter().min_by(|a, b| {
        ((**a as f64) - w / 2.0)
            .abs()
            .partial_cmp(&((**b as f64) - w / 2.0).abs())
            .unwrap()
    }) else {
        return Ok(None);
    };
    let left = lines.iter().filter(|r| r.x1 <= x as f64).count();
    let right = lines.iter().filter(|r| r.x0 >= x as f64).count();
    if strict && (left < 3 || right < 3) {
        return Ok(None);
    }
    Ok(Some(x as f64))
}

fn page_obj(page: &Page) -> *mut sys::pdf_obj {
    unsafe {
        let p = sys::pdf_page_from_fz_page(ctx(), page_ptr(page));
        if p.is_null() {
            std::ptr::null_mut()
        } else {
            (*p).obj
        }
    }
}

/// `JM_mediabox(page.obj)`
fn mediabox(obj: *mut sys::pdf_obj) -> sys::fz_rect {
    let r = unsafe { sys::pdf_to_rect(ctx(), inheritable(obj, c"MediaBox")) };
    let mut r = if rempty(&r) || rinf(&r) {
        sys::fz_rect {
            x0: 0.0,
            y0: 0.0,
            x1: 612.0,
            y1: 792.0,
        }
    } else {
        r
    };
    r = sys::fz_rect {
        x0: r.x0.min(r.x1),
        y0: r.y0.min(r.y1),
        x1: r.x0.max(r.x1),
        y1: r.y0.max(r.y1),
    };
    if r.x1 - r.x0 < 1.0 || r.y1 - r.y0 < 1.0 {
        r = sys::fz_rect {
            x0: 0.0,
            y0: 0.0,
            x1: 1.0,
            y1: 1.0,
        };
    }
    r
}

/// `JM_cropbox(page.obj)` (top-left coordinates)
fn cropbox(obj: *mut sys::pdf_obj) -> sys::fz_rect {
    let mb = mediabox(obj);
    let mut cb = unsafe { sys::pdf_to_rect(ctx(), inheritable(obj, c"CropBox")) };
    if rinf(&cb) || rempty(&cb) {
        cb = mb;
    }
    let (y0, y1) = (
        (mb.y1 as f64 - cb.y1 as f64) as f32,
        (mb.y1 as f64 - cb.y0 as f64) as f32,
    );
    sys::fz_rect {
        x0: cb.x0,
        y0,
        x1: cb.x1,
        y1,
    }
}

fn rempty(r: &sys::fz_rect) -> bool {
    r.x0 >= r.x1 || r.y0 >= r.y1
}
fn rinf(r: &sys::fz_rect) -> bool {
    r.x0 == mu::MIN_INF as f32
        && r.y0 == mu::MIN_INF as f32
        && r.x1 == mu::MAX_INF as f32
        && r.y1 == mu::MAX_INF as f32
}

fn inheritable(obj: *mut sys::pdf_obj, key: &std::ffi::CStr) -> *mut sys::pdf_obj {
    unsafe { sys::pdf_dict_gets_inheritable(ctx(), obj, key.as_ptr()) }
}

/// a number as Python's `f"{x:g}"` writes it, read back as a PDF real
fn g(x: f64) -> f32 {
    format!("{x:.5e}").parse().unwrap()
}

/// A copy of PDF with two-page spreads split into single pages, and its remapped TOC; None when not a spread book.
pub fn split_spreads(pdf: &str) -> Res<Option<(std::path::PathBuf, Toc)>> {
    let src = Document::open(pdf)?;
    let n = src.page_count()?;
    let (mut gut, mut text_pages) = (vec![], 0);
    for pno in 0..n {
        let p = src.load_page(pno)?;
        gut.push(spread_gutter(&p, true)?);
        text_pages += !strip(&mu::plain_text(&p)?).is_empty() as usize;
    }
    if (gut.iter().filter(|g| g.is_some()).count() as f64) < 3f64.max(0.3 * text_pages as f64) {
        return Ok(None);
    }
    let out = PdfDocument::new();
    let (srcp, outp) = unsafe {
        (
            sys::pdf_document_from_fz_document(ctx(), doc_ptr(&src)),
            sys::pdf_document_from_fz_document(ctx(), doc_ptr(&out)),
        )
    };
    if srcp.is_null() {
        return Ok(None);
    }
    let mut first = vec![];
    let mut count = 0;
    for pno in 0..n {
        first.push(count);
        let p = src.load_page(pno)?;
        let pr = mu::bound(&p);
        let (w, h) = (pr.width(), pr.height());
        let gg = match gut[pno as usize] {
            Some(x) => Some(x),
            None => spread_gutter(&p, false)?,
        };
        let obj = page_obj(&p);
        let cb = cropbox(obj);
        let mbr = mu::rect_from_fz(mediabox(obj));
        let off = (cb.x0 as f64, cb.y0 as f64);
        let mut clips = vec![];
        if let Some(g) = gg.filter(|&g| g != 0.0)
            && mu::rotation(&p) == 0
        {
            for r in [Rect::new(0.0, 0.0, g, h), Rect::new(g, 0.0, w, h)] {
                clips.push(
                    Rect::new(r.x0 + off.0, r.y0 + off.1, r.x1 + off.0, r.y1 + off.1)
                        .intersect(&mbr),
                );
            }
        }
        if clips.iter().any(|c| c.is_empty()) {
            clips.clear();
        }
        let parts: Vec<Option<Rect>> = if clips.is_empty() {
            vec![None]
        } else {
            clips.into_iter().map(Some).collect()
        };
        for clip in parts {
            let mut err = std::ptr::null_mut();
            unsafe { sys::mupdf_pdf_graft_page(ctx(), outp, count, srcp, pno, &mut err) };
            mu::check(err, "graft page")?;
            if let Some(c) = clip {
                let np = out.load_page(count)?;
                let nobj = page_obj(&np);
                let mb = mediabox(nobj);
                let (mx0, my0, mx1, my1) = (mb.x0 as f64, mb.y0 as f64, mb.x1 as f64, mb.y1 as f64);
                let r = (c.x0, my1 - c.y1, c.x1, my1 - c.y0);
                if !(mx0 <= r.0 && r.0 < r.2 && r.2 <= mx1 && my0 <= r.1 && r.1 < r.3 && r.3 <= my1)
                {
                    return Err("CropBox not in MediaBox".into());
                }
                unsafe {
                    let arr = sys::pdf_new_array(ctx(), outp, 4);
                    for v in [r.0, r.1, r.2, r.3] {
                        sys::pdf_array_push_real(ctx(), arr, g(v) as f64);
                    }
                    sys::pdf_dict_puts(ctx(), nobj, c"CropBox".as_ptr(), arr);
                    sys::pdf_drop_obj(ctx(), arr);
                }
            }
            count += 1;
        }
    }
    let toc = get_toc(&src)?
        .into_iter()
        .map(|(lvl, t, pg)| {
            (
                lvl,
                t,
                if 1 <= pg && pg as usize <= first.len() {
                    first[pg as usize - 1] as i64 + 1
                } else {
                    pg
                },
            )
        })
        .collect();
    let path = std::env::temp_dir().join(format!(
        "etk-split-{}-{}.pdf",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    out.save(path.to_str().unwrap())?;
    Ok(Some((path, toc)))
}

#[derive(Debug)]
pub struct Stats {
    pub chapters: usize,
    pub images: usize,
    pub words: usize,
    pub body: f64,
    /// no text at all: Python's body is then the int 10
    pub body_default: bool,
    pub running: usize,
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let body = if self.body_default {
            "10".to_string()
        } else {
            format!("{:?}", self.body)
        };
        write!(
            f,
            "chapters={} images={} words={} body={body} running={}",
            self.chapters, self.images, self.words, self.running
        )
    }
}

/// Convert one PDF into an EPUB 3 file.
pub fn convert(pdf: &str, out: &str, title: &str, author: &str, lang: &str) -> Res<Stats> {
    match split_spreads(pdf)? {
        Some((path, toc)) => {
            let r = convert_doc(path.to_str().unwrap(), Some(toc), out, title, author, lang);
            let _ = std::fs::remove_file(&path);
            r
        }
        None => convert_doc(pdf, None, out, title, author, lang),
    }
}

re!(
    JUNK,
    rx,
    r"(?i)\.(pdf|tif+|jpe?g|png|html?)$|^[\w-]*\d{3,}[\w-]*$"
);
re!(TAGS, rx, "<[^>]+>");

fn convert_doc(
    pdf: &str,
    toc: Option<Toc>,
    out: &str,
    title: &str,
    author: &str,
    lang: &str,
) -> Res<Stats> {
    let doc = Document::open(pdf)?;
    let n = doc.page_count()? as usize;
    let mut b = Builder::new(&doc, lang);
    b.analyse()?;
    let toc = match toc {
        Some(t) => t,
        None => get_toc(&doc)?,
    };
    let top = toc.iter().map(|t| t.0).min().unwrap_or(1);
    let mut toc_pages: HashMap<usize, Option<String>> = HashMap::new();
    for (lvl, t, pg) in &toc {
        if *lvl == top
            && 1 <= *pg
            && *pg as usize <= n
            && !toc_pages.contains_key(&(*pg as usize - 1))
        {
            toc_pages.insert(*pg as usize - 1, Some(strip(t).to_string()));
        }
    }
    let junk = toc_pages
        .values()
        .filter(|t| found(&JUNK, t.as_deref().unwrap_or("")))
        .count();
    if toc_pages.len() < 3
        || toc_pages.len() as f64 > 0.5 * n as f64
        || junk as f64 > 0.3 * toc_pages.len() as f64
    {
        toc_pages = (0..n).step_by(25).map(|p| (p, None)).collect();
    }
    let chapters = b.build(&toc_pages, Some(pdf))?;
    let p0 = doc.load_page(0)?;
    let cover = mu::png(&mu::render(
        &p0,
        [2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
        None,
        true,
    )?)?;
    write_epub(out, title, author, lang, &chapters, &b.images, &cover)?;
    let words = chapters
        .iter()
        .map(|(_, c)| split(&sub(&TAGS, "", &c.concat())).len())
        .sum();
    Ok(Stats {
        chapters: chapters.len(),
        images: b.images.len(),
        words,
        body: b.body,
        body_default: b.body_default,
        running: b.running.len(),
    })
}
