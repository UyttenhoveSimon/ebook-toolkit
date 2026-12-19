//! Page-by-page check that every PDF page's body text is present in the EPUB (port of `qa/verify.py`).
use crate::builder::{Builder, head_key};
use crate::pdf::Doc;
use crate::py::*;
use crate::types::Res;
use etk_core::pyre::repr;
use std::collections::{HashMap, HashSet};
use std::io::Read;

re!(JOIN, rx, r"(\w)[-\u00ad]\s*(\w)");
re!(WORDS, rx, r"\w+");
re!(TAG, rx, r"<[^>]+>");
re!(CHAPTER, rx, r"ch\d+\.xhtml$");
re!(DIGITS, rx, r"\d+");
re!(WORD2, rx, r"[^\W\d_]{2,}");
re!(HYPH_END, rx, r"[-\u00ad]$");
re!(LEAK, rx, r"<h\d>(?:\d{1,4}|[ivxlc]{1,6}) [^<]{3,80}</h\d>");
re!(CTRL, rx, r"[\x00-\x08\x0b\x0c\x0e-\x1f]");

const K: usize = 4;

fn toks(s: &str) -> Vec<String> {
    let s = sub(&JOIN, r"\1\2", s).to_lowercase();
    WORDS
        .find_iter(&s)
        .flatten()
        .map(|m| m.as_str().to_string())
        .collect()
}

fn shingles(t: &[String]) -> Vec<String> {
    if t.len() < K {
        vec![]
    } else {
        (0..=t.len() - K)
            .map(|i| t[i..i + K].join("\u{0}"))
            .collect()
    }
}

pub struct Report {
    pub pages_checked: usize,
    pub below97: Vec<(usize, f64, String)>,
    pub dropped_prose: Vec<(usize, String)>,
    pub leaked_heads: Vec<String>,
    pub xml_errors: Vec<(String, String)>,
    pub ctrl_chars: usize,
    pub raw_pdf_words: usize,
    pub epub_words: usize,
    pub dropped_furniture: Vec<(String, i64)>,
}

/// Check that the body text of every PDF page is present in the EPUB.
pub fn verify(pdf: &str, epub: &str) -> Res<Report> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(epub)?)?;
    let mut names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
    let mut members: HashMap<String, Vec<u8>> = HashMap::new();
    for n in &names {
        let mut b = vec![];
        z.by_name(n)?.read_to_end(&mut b)?;
        members.insert(n.clone(), b);
    }
    let text = |n: &str| String::from_utf8_lossy(&members[n]).into_owned();
    let mut sorted = names.clone();
    sorted.sort();
    let et: Vec<String> = sorted
        .iter()
        .filter(|n| found(&CHAPTER, n))
        .map(|n| etk_epub::reader::unescape(&sub(&TAG, " ", &text(n))))
        .collect();
    let etok = toks(&et.join(" "));
    let eshing: HashSet<String> = shingles(&etok).into_iter().collect();

    // hayro reads a spread book as its single pages, as the conversion does; with MuPDF the caller passes
    // the split copy (`split-spreads`)
    #[cfg(feature = "hayro")]
    let doc = if crate::pdf::hayro_engine() {
        crate::convert::open_spread(pdf)?.0
    } else {
        Doc::open(pdf)?
    };
    #[cfg(not(feature = "hayro"))]
    let doc = Doc::open(pdf)?;
    let mut b = Builder::new(&doc, "en");
    b.analyse()?;
    let (mut bad, mut tot_p, mut prose, mut raw_words) = (vec![], 0, vec![], 0);
    let mut dropped = Counter::<String>::default();
    let mut heads = Counter::<String>::default();
    for l in b.pages.iter().flatten() {
        heads.add(head_key(&l.text), 1);
    }
    for pno in 0..b.pages.len() {
        let page = doc.page(pno)?;
        let h = b.rects[pno].height();
        for l in &b.pages[pno] {
            if b.is_furniture(l, h, pno) {
                let key: String = sub(&DIGITS, "#", &l.text).chars().take(70).collect();
                dropped.add(key, 1);
                // a dropped line reading like prose, not repeated elsewhere and absent from the EPUB = lost text
                let sh = shingles(&toks(&l.text));
                let inside = l.bbox.y1 <= h + 1.0 && l.bbox.y0 >= -1.0 && l.size >= b.body * 0.75;
                if inside
                    && WORD2.find_iter(&l.text).flatten().count() >= 5
                    && heads.get(&head_key(&l.text)) < 3
                    && !sh.is_empty()
                    && (sh.iter().filter(|s| eshing.contains(*s)).count() as f64)
                        < 0.5 * sh.len() as f64
                {
                    prose.push((pno + 1, strip(&l.text).chars().take(80).collect::<String>()));
                }
            }
        }
        raw_words += b.pages[pno]
            .iter()
            .map(|l| split(&l.text).len())
            .sum::<usize>();
        let (figs, _) = b.page_figs(&page, pno)?;
        let body: Vec<crate::extract::PLine> = b.pages[pno]
            .iter()
            .filter(|l| !b.is_furniture(l, h, pno))
            .filter(|l| {
                !figs
                    .iter()
                    .any(|r| r.intersect(&l.bbox).area() > 0.6 * l.bbox.area())
            })
            .cloned()
            .collect();
        let pt = toks(
            &body
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        );
        if pt.len() < K + 3 {
            continue;
        }
        tot_p += 1;
        let mut sh = vec![];
        for l in &body {
            let mut lt = toks(&if b.scanned_doc {
                b.ocr_text(&l.text)
            } else {
                l.text.clone()
            });
            if found(&HYPH_END, strip(&l.text)) {
                lt.pop();
            }
            if first(&l.text, pystr::c_islower) && !lt.is_empty() {
                lt.remove(0);
            }
            sh.extend(shingles(&lt));
        }
        if sh.is_empty() {
            continue;
        }
        let cov = sh.iter().filter(|s| eshing.contains(*s)).count() as f64 / sh.len() as f64;
        if cov < 0.97 {
            let r: f64 = format!("{cov:.3}").parse().unwrap();
            bad.push((
                pno + 1,
                r,
                pt.iter().take(12).cloned().collect::<Vec<_>>().join(" "),
            ));
        }
    }
    let xhtml: Vec<String> = names
        .iter()
        .filter(|n| n.ends_with(".xhtml"))
        .map(|n| text(n))
        .collect();
    let leak = LEAK
        .find_iter(&xhtml.join(" "))
        .flatten()
        .map(|m| m.as_str().to_string())
        .collect();
    names.retain(|n| n.ends_with(".xhtml") || n.ends_with(".opf") || n.ends_with(".xml"));
    let mut xmlerr = vec![];
    for n in &names {
        if let Err(e) = etk_epub::xml::parse(&members[n]) {
            xmlerr.push((n.clone(), format!("{e:?}").chars().take(80).collect()));
        }
    }
    let ctrl = xhtml.iter().map(|t| CTRL.find_iter(t).count()).sum();
    let mut df: Vec<(String, i64)> = dropped.items().map(|(k, c)| (k.clone(), c)).collect();
    df.sort_by_key(|x| -x.1);
    df.truncate(25);
    Ok(Report {
        pages_checked: tot_p,
        below97: bad,
        dropped_prose: prose,
        leaked_heads: leak,
        xml_errors: xmlerr,
        ctrl_chars: ctrl,
        raw_pdf_words: raw_words,
        epub_words: etok.len(),
        dropped_furniture: df,
    })
}

fn pylist<T>(v: &[T], f: impl Fn(&T) -> String) -> String {
    format!("[{}]", v.iter().map(f).collect::<Vec<_>>().join(", "))
}

/// `format_report(r)`
pub fn format_report(r: &Report) -> String {
    let mut out = vec![
        format!(
            "xml_errors={} ctrl_chars={} {}",
            r.xml_errors.len(),
            r.ctrl_chars,
            pylist(
                &r.xml_errors[..r.xml_errors.len().min(3)],
                |(a, b)| format!("({}, {})", repr(a), repr(b))
            )
        ),
        format!(
            "raw_pdf_words={} epub_words={}",
            r.raw_pdf_words, r.epub_words
        ),
        format!(
            "dropped_furniture: {}",
            pylist(&r.dropped_furniture, |(a, c)| format!("({}, {c})", repr(a)))
        ),
        format!(
            "pages_checked={} below97={} leaked_heads={} dropped_prose={}",
            r.pages_checked,
            r.below97.len(),
            r.leaked_heads.len(),
            r.dropped_prose.len()
        ),
    ];
    out.extend(
        r.dropped_prose
            .iter()
            .take(60)
            .map(|(p, t)| format!("  lost  {p} {t}")),
    );
    out.extend(
        r.below97
            .iter()
            .take(60)
            .map(|(p, c, t)| format!("  page {p} {} {t}", etk_core::pyjson::float_repr(*c))),
    );
    out.extend(
        r.leaked_heads
            .iter()
            .take(10)
            .map(|x| format!("  leak {x}")),
    );
    out.join("\n")
}
