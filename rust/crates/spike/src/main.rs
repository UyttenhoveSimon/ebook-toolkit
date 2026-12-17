//! Spike: dump raw text lines of PDF pages (as PyMuPDF get_text("dict", sort=True) gives them) to compare
//! MuPDF-through-Rust with PyMuPDF. Output: one line per text line, tab separated:
//! page, x0, y0, x1, y1, size, fonts, text
use mupdf::{Document, TextPageFlags};
use std::env;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = env::args().collect();
    let doc = Document::open(&a[1])?;
    let n = doc.page_count()?;
    let (from, to) = if a.len() > 3 {
        (a[2].parse()?, a[3].parse::<i32>()?.min(n))
    } else {
        (0, n)
    };
    let flags = TextPageFlags::PRESERVE_LIGATURES | TextPageFlags::PRESERVE_WHITESPACE;
    for p in from..to {
        let page = doc.load_page(p)?;
        let tp = page.to_display_list(false)?.to_text_page(flags)?;
        let mut blocks: Vec<_> = tp.blocks().collect();
        if env::var("DBG").is_ok() {
            eprintln!(
                "p{p} blocks {} lines {} text {:?}",
                blocks.len(),
                blocks.iter().map(|b| b.lines().count()).sum::<usize>(),
                tp.to_text().map(|t| t.len())
            );
        }
        blocks.sort_by(|a, b| {
            let (ra, rb) = (a.bounds(), b.bounds());
            (ra.y1, ra.x0).partial_cmp(&(rb.y1, rb.x0)).unwrap()
        });
        for b in blocks {
            for l in b.lines() {
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                let (mut text, mut fonts, mut size) = (String::new(), Vec::<String>::new(), 0f32);
                for c in l.chars() {
                    let q = c.quad();
                    for pt in [q.ul, q.ur, q.ll, q.lr] {
                        x0 = x0.min(pt.x);
                        y0 = y0.min(pt.y);
                        x1 = x1.max(pt.x);
                        y1 = y1.max(pt.y);
                    }
                    if let Some(ch) = c.char() {
                        text.push(ch);
                    }
                    if !c.char().is_some_and(char::is_whitespace) {
                        size = size.max(c.size());
                    }
                    if let Some(f) = c.font() {
                        let name = f.name().to_string();
                        if fonts.last() != Some(&name) {
                            fonts.push(name);
                        }
                    }
                }
                if text.trim().is_empty() {
                    continue;
                }
                println!(
                    "{p}\t{x0:.1}\t{y0:.1}\t{x1:.1}\t{y1:.1}\t{size:.1}\t{}\t{}",
                    fonts.join(","),
                    text.trim_end()
                );
            }
        }
    }
    Ok(())
}
