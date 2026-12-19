//! page_lines / split_spreads goldens captured from ebook-toolkit 1.1 (Python) and its PDF unit tests, now frozen.
use etk_pdf::builder::{Builder, headlike};
use etk_pdf::extract::{
    PLine, merge_baseline, merge_dropcaps, new_id, norm_key, order_columns, strip_leader,
};
use etk_pdf::layout::{merge_rects, table_regions};
#[cfg(feature = "mupdf")]
use etk_pdf::mu;
use etk_pdf::text::wordy;
use etk_pdf::types::Rect;
use std::path::Path;

fn fixtures() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"))
}

fn json(name: &str) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(fixtures().join(name)).unwrap()).unwrap()
}

/// golden lines from PyMuPDF
#[cfg(feature = "mupdf")]
#[test]
fn page_lines_like_python() {
    use etk_pdf::extract::page_lines;
    for c in json("lines.json").as_array().unwrap() {
        let doc = etk_pdf::pdf::Doc::open_mupdf(
            fixtures()
                .join(c["pdf"].as_str().unwrap())
                .to_str()
                .unwrap(),
        )
        .unwrap();
        let page = doc.page(c["page"].as_i64().unwrap() as usize).unwrap();
        let got: Vec<(String, bool)> = page_lines(&page)
            .unwrap()
            .into_iter()
            .map(|l| (l.text, l.toc))
            .collect();
        let want: Vec<(String, bool)> = c["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (l[0].as_str().unwrap().to_string(), l[1].as_bool().unwrap()))
            .collect();
        assert_eq!(got, want, "{}", c["name"]);
    }
}

#[cfg(feature = "mupdf")]
#[test]
fn split_spreads_like_python() {
    for c in json("spreads.json").as_array().unwrap() {
        let pdf = fixtures().join(c["pdf"].as_str().unwrap());
        let res = etk_pdf::convert::split_spreads(pdf.to_str().unwrap()).unwrap();
        match (c["pages"].as_array(), res) {
            (None, None) => {}
            (Some(want), Some((path, _))) => {
                let doc = mupdf::Document::open(path.to_str().unwrap()).unwrap();
                let got: Vec<String> = (0..doc.page_count().unwrap())
                    .map(|i| mu::plain_text(&doc.load_page(i).unwrap()).unwrap())
                    .collect();
                std::fs::remove_file(&path).ok();
                let want: Vec<&str> = want.iter().map(|p| p.as_str().unwrap()).collect();
                assert_eq!(got, want, "{}", c["name"]);
            }
            (w, r) => panic!(
                "{}: python split {} rust split {}",
                c["name"],
                w.is_some(),
                r.is_some()
            ),
        }
    }
}

/// hayro shows spreads as virtual pages: the same words per page as the split copy, but for punctuation
/// straddling the cut (its ink edge depends on the substitute font's outline)
#[cfg(feature = "hayro")]
#[test]
fn spread_views_like_split_spreads() {
    let words = |s: &str| {
        s.split_whitespace()
            .filter(|w| w.chars().any(char::is_alphanumeric))
            .map(String::from)
            .collect::<Vec<_>>()
    };
    for c in json("spreads.json").as_array().unwrap() {
        let pdf = fixtures().join(c["pdf"].as_str().unwrap());
        let mut doc = etk_pdf::pdf::Doc::open_hayro(pdf.to_str().unwrap()).unwrap();
        let views = etk_pdf::convert::spread_views(&doc).unwrap();
        match (c["pages"].as_array(), views) {
            (None, None) => {}
            (Some(want), Some(v)) => {
                doc.set_views(v);
                let got: Vec<Vec<String>> = (0..doc.page_count().unwrap())
                    .map(|i| words(&doc.page(i).unwrap().plain_text().unwrap()))
                    .collect();
                let want: Vec<Vec<String>> =
                    want.iter().map(|p| words(p.as_str().unwrap())).collect();
                assert_eq!(got, want, "{}", c["name"]);
            }
            (w, r) => panic!(
                "{}: python split {} views {}",
                c["name"],
                w.is_some(),
                r.is_some()
            ),
        }
    }
}

fn line(t: &str, r: (f64, f64, f64, f64), size: f64) -> PLine {
    PLine {
        id: new_id(),
        text: t.into(),
        bbox: Rect::new(r.0, r.1, r.2, r.3),
        size,
        bold: false,
        ital: false,
        mono: false,
        block: 1,
        dir: (1.0, 0.0),
        sp0: false,
        sp1: false,
        toc: false,
        aside: false,
    }
}

#[test]
fn helpers() {
    assert_eq!(norm_key(" Page 12 "), "page #");
    assert_eq!(strip_leader("Introduction ........ 12"), "Introduction");
    assert_eq!(strip_leader("No leader here 12"), "No leader here 12");
    assert!(wordy("This is a real sentence") && !wordy("12 ~~ 34 |") && !wordy(""));
    let rs = merge_rects(
        vec![
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rect::new(12.0, 0.0, 20.0, 10.0),
            Rect::new(100.0, 100.0, 110.0, 110.0),
        ],
        6.0,
    );
    assert_eq!(rs.len(), 2);
    let merged = merge_baseline(vec![
        line("our", (10.0, 10.0, 30.0, 20.0), 10.0),
        line("the", (32.0, 10.0, 45.0, 20.0), 10.0),
        line(
            "far away column text here",
            (200.0, 10.0, 400.0, 20.0),
            10.0,
        ),
    ]);
    assert_eq!(
        merged.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["our the", "far away column text here"]
    );
    let dc = merge_dropcaps(vec![
        line("I", (10.0, 10.0, 30.0, 50.0), 32.0),
        line("n the start", (34.0, 12.0, 200.0, 22.0), 10.0),
        line("next line", (34.0, 26.0, 200.0, 36.0), 10.0),
        line("more", (34.0, 40.0, 200.0, 50.0), 10.0),
        line("x", (10.0, 60.0, 20.0, 70.0), 10.0),
    ]);
    assert_eq!(dc[0].text, "In the start");
    let mut rows = vec![];
    for r in 0..4 {
        for (c, v) in ["a1", "1.0", "2.0"].iter().enumerate() {
            let (c, r) = (c as f64, r as f64);
            rows.push(line(
                v,
                (
                    10.0 + c * 60.0,
                    10.0 + r * 14.0,
                    40.0 + c * 60.0,
                    20.0 + r * 14.0,
                ),
                10.0,
            ));
        }
    }
    assert!(!table_regions(&rows).is_empty());
}

#[test]
fn builder_units() {
    let doc = etk_pdf::pdf::Doc::open(
        fixtures()
            .join(json("lines.json")[0]["pdf"].as_str().unwrap())
            .to_str()
            .unwrap(),
    )
    .unwrap();
    let mut b = Builder::new(&doc, "en");
    b.body = 10.0;
    let l = |t: &str, size: f64, bold: bool| PLine {
        bold,
        ..line(t, (0.0, 0.0, 10.0, 10.0), size)
    };
    assert_eq!(b.heading_level(&l("Big Title", 17.0, false)), 1);
    assert_eq!(b.heading_level(&l("Smaller Title", 13.0, false)), 2);
    assert_eq!(b.heading_level(&l("Bold Heading", 10.0, true)), 3);
    assert_eq!(b.heading_level(&l("lowercase start", 17.0, false)), 0);
    assert_eq!(b.heading_level(&l("12 ~~ 34", 17.0, false)), 0);
    assert_eq!(b.heading_level(&l("Ends with comma,", 17.0, false)), 0);
    assert_eq!(b.heading_level(&l("Two. Sentences here", 17.0, false)), 0);
    assert_eq!(etk_pdf::builder::head_key("xii Preface"), "preface");
}

#[test]
fn headlike_cases() {
    assert!(headlike("228 PART 5: Title"));
    assert!(headlike("The Feature Book 104") && headlike("12 Chapter Three"));
    assert!(!headlike(
        "speculation. Other publications were listed in Chapter 1"
    ));
    assert!(!headlike(
        "9 Adapted from James Maccaro, “The Early Chartists:"
    ));
    assert!(!headlike("[1] The following declarations about the"));
    assert!(!headlike("Translated into English by Hadding Scott, 2012"));
}

/// Full-width prose above a quotation box (line geometry of a scanned page): the main column must stay in one piece.
#[test]
fn box_below_full_width_prose_is_not_woven_into_it() {
    let l = |x0: f64, x1: f64, y: f64, t: &str| {
        line(&format!("{t} some words here"), (x0, y, x1, y + 12.0), 10.0)
    };
    let top = vec![
        l(19.0, 357.0, 72.0, "t0"),
        l(19.0, 140.0, 90.0, "t1"),
        l(31.0, 357.0, 107.0, "t2"),
        l(18.0, 357.0, 124.0, "t3"),
        l(18.0, 357.0, 140.0, "t4"),
        l(19.0, 357.0, 158.0, "t5"),
        l(19.0, 246.0, 175.0, "t6"),
        l(19.0, 179.0, 195.0, "t7"),
        l(31.0, 357.0, 212.0, "t8"),
        l(18.0, 357.0, 229.0, "t9"),
        l(18.0, 357.0, 245.0, "t10"),
        l(18.0, 236.0, 264.0, "t11"),
        l(31.0, 357.0, 280.0, "t12"),
        l(18.0, 357.0, 299.0, "t13"),
        l(18.0, 357.0, 316.0, "t14"),
    ];
    let main: Vec<PLine> = (0..16)
        .map(|k| l(18.0, 213.0, 335.0 + 17.0 * k as f64, &format!("m{k}")))
        .collect();
    let bx: Vec<PLine> = (0..9)
        .map(|k| l(242.0, 420.0, 372.0 + 17.0 * k as f64, &format!("b{k}")))
        .collect();
    let mut lines: Vec<PLine> = top.iter().chain(&main).chain(&bx).cloned().collect();
    lines.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
    let out: Vec<String> = order_columns(lines, Rect::new(0.0, 0.0, 498.0, 655.0))
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert_eq!(
        out[..15],
        top.iter().map(|l| l.text.clone()).collect::<Vec<_>>()[..]
    );
    let i = out.iter().position(|t| *t == main[0].text).unwrap();
    assert_eq!(
        out[i..i + 16],
        main.iter().map(|l| l.text.clone()).collect::<Vec<_>>()[..]
    );
}
