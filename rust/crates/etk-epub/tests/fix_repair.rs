//! Port of the fix/repair tests (tests/test_epub.py, test_branches.py, test_branches2.py).
mod common;
use common::{PNG, dict_dir, html, make_epub, make_epub_with, member, no_system_words, text};
use etk_epub::{fix::fix, repair::reflow, xml, zipfile::Zip};

fn p(d: &tempfile::TempDir, f: &str) -> String {
    d.path().join(f).to_string_lossy().into_owned()
}

fn dicts(d: &tempfile::TempDir) -> String {
    no_system_words();
    std::fs::create_dir_all(d.path().join("dict")).unwrap();
    dict_dir(&d.path().join("dict"))
}

fn stat(st: &[(&str, usize)], k: &str) -> usize {
    st.iter().find(|(n, _)| *n == k).unwrap().1
}

#[test]
fn fix_structural() {
    let d = tempfile::tempdir().unwrap();
    let broken = r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>t</title></head><body><p>a&nbsp;b<p>unclosed &amp; & bare</body></html>"#;
    make_epub_with(
        &p(&d, "b.epub"),
        &[("a.xhtml", broken)],
        "T",
        &[("img.bin", PNG, "image/jpeg")],
        false,
    );
    let ch = fix(&p(&d, "b.epub"), &p(&d, "f.epub")).unwrap();
    assert!(
        ch.contains(&"mimetype".to_string()) && ch.iter().any(|c| c.starts_with("image:")),
        "{ch:?}"
    );
    assert!(ch.iter().any(|c| c.starts_with("reparse:")), "{ch:?}");
    assert_eq!(
        Zip::open(&p(&d, "f.epub")).unwrap().namelist()[0],
        "mimetype"
    );
    let x = member(&p(&d, "f.epub"), "OEBPS/a.xhtml");
    assert!(xml::parse_default(x.as_bytes()).is_ok());
    assert!(text(&p(&d, "f.epub")).contains("unclosed & & bare"));
}

#[test]
fn fix_clean_book_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    make_epub(&p(&d, "ok.epub"), &[("a.xhtml", "<p>fine</p>")]);
    assert!(
        fix(&p(&d, "ok.epub"), &p(&d, "ok2.epub"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn fix_missing_items_and_entities() {
    let d = tempfile::tempdir().unwrap();
    let ent = r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>t</title></head><body><p>a&eacute;b</p></body></html>"#;
    make_epub_with(
        &p(&d, "f.epub"),
        &[("a.xhtml", ent)],
        "T",
        &[("style.css", b"p{}", "text/css")],
        true,
    );
    // add manifest items whose files are missing
    let mut z = Zip::open(&p(&d, "f.epub")).unwrap();
    let files: Vec<(String, Vec<u8>)> = z
        .namelist()
        .into_iter()
        .map(|n| {
            let mut b = z.read(&n).unwrap();
            if n.ends_with(".opf") {
                b = String::from_utf8(b)
                    .unwrap()
                    .replace("<manifest>", r#"<manifest><item id="gone" href="gone.png" media-type="image/png"/><item href="noid.png"/>"#)
                    .into_bytes();
            }
            (n, b)
        })
        .collect();
    etk_epub::zipfile::write_epub(&p(&d, "g.epub"), &files).unwrap();
    let ch = fix(&p(&d, "g.epub"), &p(&d, "out.epub")).unwrap();
    assert!(
        ch.iter().any(|c| c.starts_with("drop-missing"))
            && ch.iter().any(|c| c.starts_with("entities:")),
        "{ch:?}"
    );
    assert!(member(&p(&d, "out.epub"), "OEBPS/a.xhtml").contains("a&#233;b"));
}

const DAMAGED: &str = "
<p>48 Laws of Power</p>
<p>The longer the days of rain, the more the sun is craved by the people of the city. But too many</p>
<p>appearances will cause your value to drop and you will be forgotten by everyone in the end.</p>
<p>It was a rudimen- tary design that every reader in the college would immediately recognise and</p>
<p>understand at once when reading this long paragraph of text about the market and the stocks.</p>
<p>He withdrew his savings and took the money out in $5 bil s for the col ege students.</p>
<p>T R A D E L I K E A W I Z A R D</p>
<p>T R A D E L I K E A W I Z A R D</p>
<p>T R A D E L I K E A W I Z A R D</p>
<p>c12.indd 5 1/29/10 8:19:42 AM</p>
<p>The last paragraph ends cleanly. c12.indd 6 1/29/10 8:19:42 AM</p>
<p>prices, 12–14</p>
<p>see also markets</p>
<p>a short</p>
<p>verse line</p>
";

#[test]
fn repair_reflow() {
    let d = tempfile::tempdir().unwrap();
    let dic = dicts(&d);
    let body = DAMAGED.to_string() + &"<p>48 Laws of Power</p>".repeat(16);
    make_epub_with(
        &p(&d, "dam.epub"),
        &[("a.xhtml", &body)],
        "The 48 Laws of Power",
        &[],
        true,
    );
    let st = reflow(
        &p(&d, "dam.epub"),
        &p(&d, "rep.epub"),
        &dic,
        "en",
        &p(&d, "rep.log"),
    )
    .unwrap();
    assert!(
        stat(&st, "merged") >= 2 && stat(&st, "dropped") >= 3,
        "{st:?}"
    );
    let t = text(&p(&d, "rep.epub"));
    for s in [
        "too many appearances",
        "rudimentary design",
        "bills",
        "college",
        "The last paragraph ends cleanly.",
    ] {
        assert!(t.contains(s), "{s}: {t}");
    }
    for s in ["T R A D E", ".indd", "48 Laws of Power"] {
        assert!(!t.contains(s), "{s}: {t}");
    }
    assert!(
        std::fs::read_to_string(p(&d, "rep.log"))
            .unwrap()
            .contains("MERGE")
    );
}

const REPAIR: &str = r#"
<p>A paragraph with <b>inline</b> markup that is cut in the middle of the sentence and goes</p>
<p>on in the next paragraph with <i>more inline</i> markup until it finally reaches the end.</p>
<p>The market makers and the traders of the stock exchange decided that the price was a fortu-</p>
<p>nate accident for everybody who was involved in the trading of the day and the night.</p>
<p>The traders of the market discussed the price of the stocks with the brokers of the maj</p>
<p>ority of the investors who came to the market every single day of the trading week.</p>
<p>the late Earl of Essex once told the queen</p><p>that her conditions were all as crooked</p><p>as her carcass and it cost him his</p><p>head in the end of the whole affair.</p>
<ul><li><p>in a list item the paragraph is not merged with</p></li></ul><p>the next one at all because it is in a list item.</p>
<table><tr><td><p>cell text that does not end</p></td></tr></table>
<div><p>first in a div that does not end with any punctuation at all here</p><img src="x.png" alt=""/><p>after the image it goes on and on for a while.</p></div>
<pre>code- block</pre>
<p>7</p><p>c12.indd 7</p>
<p>X 1 Ad Title X</p>
<p>The price is 12 THE AD TITLE BOOK of the year and the col ege is open.</p>
"#;

#[test]
fn repair_branches() {
    let d = tempfile::tempdir().unwrap();
    let dic = dicts(&d);
    let docs = [
        ("a.xhtml", REPAIR),
        ("broken.xhtml", "<html><body><p>not well formed"),
    ];
    make_epub_with(&p(&d, "r.epub"), &docs, "The Ad Title Book", &[], true);
    let st = reflow(
        &p(&d, "r.epub"),
        &p(&d, "o.epub"),
        &dic,
        "en",
        &p(&d, "o.log"),
    )
    .unwrap();
    let t = text(&p(&d, "o.epub"));
    for s in [
        "goes on in the next paragraph",
        "fortunate accident",
        "majority of the investors",
        "told the queen that her conditions were all as crooked as her carcass",
        "code- block",
        "college",
    ] {
        assert!(t.contains(s), "{s}: {t}");
    }
    assert!(
        !t.contains("c12.indd")
            && !format!(" {t} ").contains(" 7 ")
            && !t.contains("THE AD TITLE BOOK"),
        "{t}"
    );
    assert!(stat(&st, "merged") >= 4);
}

#[test]
fn repair_inline_dehyph() {
    let d = tempfile::tempdir().unwrap();
    let dic = dicts(&d);
    let body = "<p>The traders of the market discussed the price with <i>the market</i> fortu-</p>\
<p>nate brokers of the city who came to the market every single day of the week.</p>\
<p>The traders of the market discussed the price with the <i>fortu-</i></p>\
<p>nate brokers of the city who came to the market every single day of the week.</p>\
<p></p><p>lower case text after an empty paragraph goes on.</p>";
    make_epub(&p(&d, "d.epub"), &[("a.xhtml", body)]);
    reflow(&p(&d, "d.epub"), &p(&d, "o.epub"), &dic, "en", &p(&d, "l")).unwrap();
    let h = html(&p(&d, "o.epub"));
    assert!(
        h.contains("fortunate brokers") && h.contains("<i>fortu</i>nate brokers"),
        "{h}"
    );
}
