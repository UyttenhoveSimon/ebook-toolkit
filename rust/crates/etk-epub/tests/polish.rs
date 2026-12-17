//! Port of tests/test_polish.py.
mod common;
use common::{dict_dir, make_epub, text};
use etk_epub::polish::polish;

const EN: &str = "<p>He had [[74]] spent half an hour there ’ s nothing, it won ’ t be voluntary. [[5]]</p>\
<p>[[6]] The subjective cri- teria and the two- thirds rule, pre- and post-war.</p>\
<p>You can’t slip up on um; you’ve swore ’t if you didn’t. A zorbleh- quux remains, fat- but fine.</p><pre>keep [[1]] it</pre>";

fn p(d: &tempfile::TempDir, f: &str) -> String {
    d.path().join(f).to_string_lossy().into_owned()
}

#[test]
fn polish_en() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("dict")).unwrap();
    let dic = dict_dir(&d.path().join("dict"));
    make_epub(&p(&d, "a.epub"), &[("a.xhtml", EN)]);
    let fx = polish(
        &p(&d, "a.epub"),
        &p(&d, "b.epub"),
        &dic,
        "en",
        Some(&p(&d, "b.log")),
    )
    .unwrap();
    let t = text(&p(&d, "b.epub"));
    for s in [
        "had spent",
        "there’s nothing",
        "won’t be voluntary.",
        "criteria",
        "two-thirds",
        "pre- and post-war",
    ] {
        assert!(t.contains(s), "{s}");
    }
    for s in ["swore ’t", "zorbleh- quux", "fat- but", "keep [[1]] it"] {
        assert!(t.contains(s), "{s}");
    }
    assert!(!t.contains("[[6]]"));
    assert_eq!(
        (fx["page_marker"], fx["apostrophe"], fx["hyphen"]),
        (3, 2, 2)
    );
    assert!(
        std::fs::read_to_string(p(&d, "b.log"))
            .unwrap()
            .contains("page_marker")
    );
    let z = etk_epub::zipfile::Zip::open(&p(&d, "b.epub")).unwrap();
    assert_eq!(z.namelist()[0], "mimetype");
}

#[test]
fn polish_fr_and_dashes() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("dict")).unwrap();
    let dic = dict_dir(&d.path().join("dict"));
    let body = "<p>Il dit que l ’ homme et qu’ il était par- dessus tout, celui\u{2212}ci, 3 \u{2212} 2.</p>".to_string()
        + &"<p>Mike\u{fffd} when\u{fffd} and inside\u{fffd} yes.</p>".repeat(4);
    make_epub(
        &p(&d, "f.epub"),
        &[("a.xhtml", &body), ("bad.xhtml", "<p>broken")],
    );
    let fx = polish(&p(&d, "f.epub"), &p(&d, "g.epub"), &dic, "fr", None).unwrap();
    let t = text(&p(&d, "g.epub"));
    for s in [
        "l’homme",
        "qu’il",
        "par-dessus",
        "Mike—when—and inside—yes.",
        "celui-ci, 3 \u{2212} 2",
    ] {
        assert!(t.contains(s), "{s}");
    }
    assert_eq!((fx["dash"], fx["minus"]), (12, 1));
}

#[test]
fn polish_leaves_scattered_replacement_chars() {
    let d = tempfile::tempdir().unwrap();
    make_epub(
        &p(&d, "r.epub"),
        &[("a.xhtml", "<p>diversit\u{fffd}r the\u{fffd}' together</p>")],
    );
    assert!(
        polish(
            &p(&d, "r.epub"),
            &p(&d, "s.epub"),
            &p(&d, "nodict"),
            "en",
            None
        )
        .unwrap()
        .is_empty()
    );
}
