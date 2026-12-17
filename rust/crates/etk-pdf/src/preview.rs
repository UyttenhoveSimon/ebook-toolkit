//! Sample pages of an EPUB rendered at e-reader size into one contact sheet (port of `util/render.py`;
//! needs calibre's ebook-convert).
use crate::mu::Res;
use image::{Rgb, RgbImage, imageops};

/// Kobo Libra 2 screen
pub const PAGE_SIZE: (&str, &str) = ("4.3x5.7", "inch");

/// Render pages at FRACTIONS of the book into a 3x2 sheet; returns the page indexes used.
pub fn montage(epub: &str, out_png: &str) -> Res<Vec<usize>> {
    let fractions = [0.1, 0.2, 0.3, 0.45, 0.6, 0.75];
    let td = tempfile::tempdir()?;
    let pdf = td.path().join("render.pdf");
    let st = std::process::Command::new("ebook-convert")
        .arg(epub)
        .arg(&pdf)
        .args([
            "--custom-size",
            PAGE_SIZE.0,
            "--unit",
            PAGE_SIZE.1,
            "--pdf-default-font-size",
            "16",
        ])
        .output()?;
    if !st.status.success() {
        return Err(format!(
            "ebook-convert failed: {}",
            String::from_utf8_lossy(&st.stderr)
        )
        .into());
    }
    let d = mupdf::Document::open(pdf.to_str().unwrap())?;
    let n = d.page_count()? as usize;
    let idx: Vec<usize> = fractions
        .iter()
        .map(|f| (n - 1).min((f * n as f64) as usize))
        .collect();
    let (w, h) = (300u32, 400u32);
    let mut sheet = RgbImage::from_pixel(w * 3, h * 2, Rgb([255, 255, 255]));
    let s = 60.0 / 72.0;
    for (k, &p) in idx.iter().enumerate().take(6) {
        let page = d.load_page(p as i32)?;
        let pix = crate::mu::render(&page, [s, 0.0, 0.0, s, 0.0, 0.0], None, false)?;
        let (pw, ph) = (pix.width(), pix.height());
        let img = RgbImage::from_raw(pw, ph, pix.samples().to_vec()).ok_or("bad pixmap")?;
        // keep proportions, centred in the cell (insert_image's default)
        let scale = (w as f64 / pw as f64).min(h as f64 / ph as f64);
        let (tw, th) = (
            ((pw as f64 * scale).round() as u32).max(1),
            ((ph as f64 * scale).round() as u32).max(1),
        );
        let img = imageops::resize(&img, tw, th, imageops::FilterType::Triangle);
        let (x0, y0) = ((k as u32 % 3) * w, (k as u32 / 3) * h);
        imageops::overlay(
            &mut sheet,
            &img,
            (x0 + (w - tw) / 2) as i64,
            (y0 + (h - th) / 2) as i64,
        );
        for x in x0..x0 + w {
            sheet.put_pixel(x, y0, Rgb([0, 0, 0]));
            sheet.put_pixel(x, y0 + h - 1, Rgb([0, 0, 0]));
        }
        for y in y0..y0 + h {
            sheet.put_pixel(x0, y, Rgb([0, 0, 0]));
            sheet.put_pixel(x0 + w - 1, y, Rgb([0, 0, 0]));
        }
    }
    sheet.save(out_png)?;
    Ok(idx)
}
