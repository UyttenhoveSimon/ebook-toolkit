//! Edge cases of rebuild, ported from the 1.x Python test suite. The fixture EPUBs and expected outputs were
//! generated with ebook-toolkit 1.1 (Python) and are frozen.
mod common;
use common::{member, text};
use etk_epub::{check::words, rebuild::rebuild, rebuild::valid_selector, xml, zipfile::Zip};
use serde_json::json;

fn fx(n: &str) -> String {
    format!("{}/tests/fixtures/{n}", env!("CARGO_MANIFEST_DIR"))
}

fn run(name: &str, meta: Option<serde_json::Value>) -> (tempfile::TempDir, String) {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out.epub").to_str().unwrap().to_string();
    rebuild(&fx(name), &out, meta.as_ref()).unwrap();
    (d, out)
}

fn names(p: &str) -> Vec<String> {
    Zip::open(p).unwrap().namelist()
}

#[test]
fn zoo_rebuild() {
    let (_d, out) = run(
        "zoo.epub",
        Some(
            json!({"title": "Zoo", "authors": ["Z"], "language": "en", "cover": "/nonexistent/nope.jpg"}),
        ),
    );
    let ns = names(&out);
    for n in ns
        .iter()
        .filter(|n| n.ends_with(".xhtml") || n.ends_with(".opf") || n.ends_with(".ncx"))
    {
        xml::parse(member(&out, n).as_bytes()).unwrap();
    }
    assert!(
        !ns.iter().any(|n| n.contains("enc")),
        "encrypted resources dropped"
    );
    assert!(ns.iter().any(|n| n.ends_with(".png")) && ns.iter().any(|n| n.ends_with(".jpg")));
    let txt = text(&out);
    for w in [
        "orphan row",
        "orphan cell",
        "orphan item",
        "orphan term",
        "term def",
        "tail text in ul",
        "block in dl",
        "block in bold",
        "p in heading",
        "Moving text",
        "unknown text",
        "Target paragraph",
        "form text",
        "text in tbody",
        "block in tbody",
        "svg text no image",
    ] {
        assert!(txt.contains(w), "{w}");
    }
    assert_eq!(words(&fx("zoo.epub")).unwrap(), words(&out).unwrap());
    let css = member(&out, ns.iter().find(|n| n.ends_with(".css")).unwrap());
    assert!(
        css.contains("font-face")
            && !css.contains("missing.ttf")
            && !css.contains("@page")
            && css.contains("!important")
    );
    let doc1 = member(&out, "OEBPS/text/x0001.xhtml");
    assert!(
        doc1.contains("href=\"x0002.xhtml#target\"")
            && !doc1.contains("#nope")
            && doc1.contains("mailto:")
    );
    assert!(doc1.contains("id=\"dup_2\"") && doc1.contains("id=\"id_9start\""));
}

#[test]
fn minimal_epub() {
    let (_d, out) = run("min.epub", None);
    assert!(text(&out).contains("Only an html file."));
    let opf = member(&out, "OEBPS/content.opf");
    assert!(opf.contains("<dc:title>min</dc:title>") && opf.contains("Unknown"));
}

#[test]
fn toc_from_ncx_and_headings() {
    let (_d, out) = run("ncx.epub", None);
    assert!(member(&out, "OEBPS/nav.xhtml").contains("Part 0"));
    let (_d2, out2) = run("headings.epub", None);
    assert!(member(&out2, "OEBPS/nav.xhtml").contains("Head A"));
    let (_d3, out3) = run("notitle.epub", Some(json!({"title": "Fallback"})));
    assert!(member(&out3, "OEBPS/nav.xhtml").contains("Fallback"));
}

#[test]
fn nested_toc_depths() {
    let (_d, out) = run("nested_toc.epub", None);
    let n = member(&out, "OEBPS/nav.xhtml");
    assert!(n.contains("<ol>") && n.contains("A.1"));
}

#[test]
fn selectors() {
    for (sel, ok) in [
        ("p", true),
        ("div > p + span ~ a", true),
        ("a[href]", true),
        ("p:first-child", true),
        ("", false),
        ("h1 >> p", false),
        ("> p", false),
        ("p >", false),
        ("a[href", false),
        ("a(", false),
        (". x", false),
        ("p::", false),
        ("p {x}", false),
        ("p;", false),
    ] {
        assert_eq!(valid_selector(sel), ok, "{sel:?}");
    }
}

#[test]
fn empty_block_inside_inline_keeps_words_together() {
    let (_d, out) = run("empty_block.epub", None);
    assert_eq!(
        words(&fx("empty_block.epub")).unwrap(),
        words(&out).unwrap()
    );
    let h = member(&out, "OEBPS/text/x0001.xhtml");
    assert!(!h.contains("<div") && h.contains("<br/>"));
}

#[test]
fn font_referenced_twice_is_kept_once() {
    let (_d, out) = run("font_twice.epub", None);
    let ns = names(&out);
    let fonts: Vec<&String> = ns.iter().filter(|n| n.contains("/fonts/")).collect();
    let css = member(&out, ns.iter().find(|n| n.ends_with(".css")).unwrap());
    assert_eq!(fonts.len(), 1);
    assert_eq!(css.matches(fonts[0].rsplit_once('/').unwrap().1).count(), 2);
}
