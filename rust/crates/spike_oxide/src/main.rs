//! Spike: pdf_oxide text lines in the spike's TSV format (page, x0, y0, x1, y1, -, -, text), PDF coordinates.
use pdf_oxide::PdfDocument;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().collect();
    let doc = PdfDocument::open(&a[1])?;
    let n = doc.page_count()?;
    let (from, to) = (a[2].parse::<usize>()?, a[3].parse::<usize>()?.min(n));
    for p in from..to {
        let lines = match doc.extract_text_lines(p) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("p{p}: {e}");
                continue;
            }
        };
        for l in lines {
            if l.text.trim().is_empty() {
                continue;
            }
            let r = l.bbox;
            println!(
                "{p}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t-\t-\t{}",
                r.x,
                r.y,
                r.x + r.width,
                r.y + r.height,
                l.text.trim_end()
            );
        }
    }
    Ok(())
}
