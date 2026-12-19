//! Spread splitting with MuPDF: a copy of the PDF with each half of a spread as its own page (PyMuPDF's
//! `show_pdf_page` with a clip). hayro shows the halves as virtual pages instead (`convert::spread_views`).
use crate::convert::{Toc, spread_views};
use crate::mu::{self, ctx, doc_ptr, page_ptr};
use crate::pdf::Doc;
use crate::types::{Rect, Res};
use mupdf::pdf::PdfDocument;
use mupdf_sys as sys;

fn page_obj(page: &mupdf::Page) -> *mut sys::pdf_obj {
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
    // the split copy is written with MuPDF, whatever engine reads it
    let srcdoc = Doc::open_mupdf(pdf)?;
    let src = srcdoc.mupdf().unwrap();
    let Some(views) = spread_views(&srcdoc)? else {
        return Ok(None);
    };
    let n = src.page_count()?;
    let mut halves: Vec<Vec<(f64, f64)>> = vec![vec![]; n as usize];
    for (src, x) in &views {
        halves[*src].extend(*x);
    }
    let out = PdfDocument::new();
    let (srcp, outp) = unsafe {
        (
            sys::pdf_document_from_fz_document(ctx(), doc_ptr(src)),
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
        let p = srcdoc.page(pno as usize)?;
        let h = p.bound().height();
        let obj = page_obj(p.mupdf().unwrap());
        let cb = cropbox(obj);
        let mbr = mu::rect_from_fz(mediabox(obj));
        let off = (cb.x0 as f64, cb.y0 as f64);
        let mut clips = vec![];
        for &(a, b) in &halves[pno as usize] {
            let r = Rect::new(a, 0.0, b, h);
            clips.push(
                Rect::new(r.x0 + off.0, r.y0 + off.1, r.x1 + off.0, r.y1 + off.1).intersect(&mbr),
            );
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
    let toc = srcdoc
        .toc()?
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
