//! High-level PDF -> EPUB conversion (port of `pdf/converter.py`).
use crate::builder::Builder;
use crate::pdf::{Doc, Page, View};
use crate::py::*;
use crate::types::Res;
use crate::writer::write_epub;
use std::collections::HashMap;

pub use crate::pdf::Toc;
#[cfg(feature = "mupdf")]
pub use crate::split::split_spreads;

/// `doc.get_toc()`
pub fn get_toc(doc: &Doc) -> Res<Toc> {
    doc.toc()
}

/// x of the gutter when a landscape page holds two book pages side by side, else None.
/// The gutter must cross no line of text, so splitting never cuts a line; stray 1-2 character OCR specks are ignored.
/// strict: both halves must hold text (used to recognise a spread document); else one side may be empty.
pub fn spread_gutter(page: &Page<'_>, strict: bool) -> Res<Option<f64>> {
    let pr = page.bound();
    let (w, h) = (pr.width(), pr.height());
    if w < h * 1.15 {
        return Ok(None);
    }
    let mut lines = vec![];
    for b in page.text_dict(0, false)? {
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

/// The pages of a spread book as single pages: (source page, x range of the half, None for a whole page);
/// None when not a spread book.
pub fn spread_views(doc: &Doc) -> Res<Option<Vec<View>>> {
    let n = doc.page_count()?;
    let (mut gut, mut text_pages) = (vec![], 0);
    for pno in 0..n {
        let p = doc.page(pno)?;
        gut.push(spread_gutter(&p, true)?);
        text_pages += !strip(&p.plain_text()?).is_empty() as usize;
    }
    if (gut.iter().filter(|g| g.is_some()).count() as f64) < 3f64.max(0.3 * text_pages as f64) {
        return Ok(None);
    }
    let mut views = vec![];
    for (pno, g) in gut.into_iter().enumerate() {
        let p = doc.page(pno)?;
        let w = p.bound().width();
        let gg = match g {
            Some(x) => Some(x),
            None => spread_gutter(&p, false)?,
        };
        match gg.filter(|&g| g != 0.0) {
            Some(g) if p.rotation() == 0 => {
                views.push((pno, Some((0.0, g))));
                views.push((pno, Some((g, w))));
            }
            _ => views.push((pno, None)),
        }
    }
    Ok(Some(views))
}

/// The TOC of a document shown as `views`: entries move to the first view of their page.
pub fn views_toc(toc: Toc, views: &[(usize, Option<(f64, f64)>)]) -> Toc {
    let mut first: Vec<Option<usize>> = vec![];
    for (i, (src, _)) in views.iter().enumerate() {
        if first.len() <= *src {
            first.resize(*src + 1, None);
        }
        first[*src].get_or_insert(i);
    }
    toc.into_iter()
        .map(|(lvl, t, pg)| {
            let to = (1 <= pg && pg as usize <= first.len())
                .then(|| first[pg as usize - 1])
                .flatten();
            (lvl, t, to.map_or(pg, |i| i as i64 + 1))
        })
        .collect()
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

/// Open PDF with hayro, a spread book as its single pages (virtual pages: no split copy), with the TOC
/// remapped to them (None when not a spread book).
#[cfg(feature = "hayro")]
pub fn open_spread(pdf: &str) -> Res<(Doc, Option<Toc>)> {
    let mut doc = Doc::open_hayro(pdf)?;
    let toc = match spread_views(&doc)? {
        Some(v) => {
            let toc = views_toc(doc.toc()?, &v);
            doc.set_views(v);
            Some(toc)
        }
        None => None,
    };
    Ok((doc, toc))
}

/// Convert one PDF into an EPUB 3 file.
pub fn convert(pdf: &str, out: &str, title: &str, author: &str, lang: &str) -> Res<Stats> {
    #[cfg(feature = "hayro")]
    if crate::pdf::hayro_engine() {
        let (doc, toc) = open_spread(pdf)?;
        return convert_with(&doc, toc, out, title, author, lang);
    }
    #[cfg(feature = "mupdf")]
    {
        match split_spreads(pdf)? {
            Some((path, toc)) => {
                let r = convert_doc(path.to_str().unwrap(), Some(toc), out, title, author, lang);
                let _ = std::fs::remove_file(&path);
                r
            }
            None => convert_doc(pdf, None, out, title, author, lang),
        }
    }
    #[cfg(not(feature = "mupdf"))]
    unreachable!("hayro_engine() is always true without MuPDF")
}

re!(
    JUNK,
    rx,
    r"(?i)\.(pdf|tif+|jpe?g|png|html?)$|^[\w-]*\d{3,}[\w-]*$"
);
re!(TAGS, rx, "<[^>]+>");

#[cfg(feature = "mupdf")]
fn convert_doc(
    pdf: &str,
    toc: Option<Toc>,
    out: &str,
    title: &str,
    author: &str,
    lang: &str,
) -> Res<Stats> {
    convert_with(&Doc::open(pdf)?, toc, out, title, author, lang)
}

fn convert_with(
    doc: &Doc,
    toc: Option<Toc>,
    out: &str,
    title: &str,
    author: &str,
    lang: &str,
) -> Res<Stats> {
    let pdf = doc.path();
    let n = doc.page_count()?;
    let mut b = Builder::new(doc, lang);
    b.analyse()?;
    let toc = match toc {
        Some(t) => t,
        None => get_toc(doc)?,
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
    let cover = doc
        .page(0)?
        .render([2.0, 0.0, 0.0, 2.0, 0.0, 0.0], None, true)?
        .png()?;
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
