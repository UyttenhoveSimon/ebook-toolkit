//! Port of tests/test_correct.py.
mod common;
use common::{make_epub, member, text};
use etk_epub::correct::correct;
use serde_json::{Value, json};

fn run(dir: &tempfile::TempDir, body: &str, fx: Value) -> Result<(usize, String), String> {
    let src = dir.path().join("a.epub").to_string_lossy().to_string();
    let out = dir.path().join("b.epub").to_string_lossy().to_string();
    make_epub(&src, &[("a.xhtml", body)]);
    correct(&src, &out, &fx)
        .map(|(n, _)| (n, out))
        .map_err(|e| e.to_string())
}

const BODY: &str = "<p>13 C.n. Me^bryHOB.  «KpacHbm Teppop»</p><p>The colIege was <i>open</i>.</p><p>twice</p><p>twice</p><pre>keep colIege</pre>";

#[test]
fn blocks_and_finds() {
    let d = tempfile::tempdir().unwrap();
    let fx = json!([["13 C.n. Me^bryHOB. «KpacHbm Teppop»", "13 С.П. Мельгунов. «Красный террор»"],
        {"find": "colIege", "replace": "college"}, ["twice", "two times"]]);
    let (n, out) = run(&d, BODY, fx).unwrap();
    assert_eq!(n, 4);
    let t = text(&out);
    assert!(t.contains("С.П. Мельгунов. «Красный террор»") && t.contains("The college was open"));
    assert_eq!(t.matches("two times").count(), 2);
    assert!(t.contains("keep colIege"));
}

#[test]
fn refuses_partial_application() {
    let d = tempfile::tempdir().unwrap();
    assert!(
        run(&d, BODY, json!([["no such paragraph", "x"]]))
            .unwrap_err()
            .contains("block not found")
    );
    assert!(
        run(&d, BODY, json!([{"find": "twice", "replace": "x"}]))
            .unwrap_err()
            .contains("2 hits, expected 1")
    );
    assert!(
        run(&d, BODY, json!([["The colIege was open.", "x"]]))
            .unwrap_err()
            .contains("inline markup")
    );
    assert_eq!(
        run(
            &d,
            BODY,
            json!([{"find": "twice", "replace": "x", "count": 2}])
        )
        .unwrap()
        .0,
        2
    );
}

#[test]
fn space_insertions_across_inline_markup() {
    let d = tempfile::tempdir().unwrap();
    let fx = json!([{"find": "ofRelaxation", "replace": "of Relaxation"}, {"find": "thearm", "replace": "the arm"}]);
    let (n, out) = run(
        &d,
        "<p>Chapter of<i>Relaxation</i> and the<b>arm</b> again.</p><p>the arm</p>",
        fx,
    )
    .unwrap();
    assert_eq!(n, 2);
    let x = member(&out, "OEBPS/a.xhtml");
    assert!(x.contains("of <i>Relaxation</i>") && x.contains("the <b>arm</b>"));
}

#[test]
fn whole_word_finds() {
    let d = tempfile::tempdir().unwrap();
    let (n, out) = run(
        &d,
        "<p>diat is immediately diat.</p>",
        json!([{"find": "diat", "replace": "that", "count": 2, "word": true}]),
    )
    .unwrap();
    assert_eq!(n, 1);
    assert!(text(&out).contains("that is immediately that."));
}

#[test]
fn null_pair_deletes_the_block() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p>before</p><p> [111] </p><div><p>x</p>tail text<p>[112]</p></div>";
    let (n, out) = run(&d, body, json!([["[111]", null], ["[112]", null]])).unwrap();
    assert_eq!(n, 2);
    let t = text(&out);
    assert!(
        !t.contains("[111]")
            && !t.contains("[112]")
            && t.contains("before")
            && t.contains("tail text")
    );
}

#[test]
fn space_deletion_across_inline_markup() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p>may dama<span>g</span>\ne your machine</p><p>a damag e here</p>";
    let (n, out) = run(
        &d,
        body,
        json!([{"find": "damag e", "replace": "damage", "count": 2}]),
    )
    .unwrap();
    assert_eq!(n, 2);
    let x = member(&out, "OEBPS/a.xhtml");
    assert!(x.contains("dama<span>g</span>e your machine") && x.contains("a damage here"));
}

#[test]
fn retag_then_fix_text_inside() {
    let d = tempfile::tempdir().unwrap();
    let body = "<pre>A note, liv.XXI here.</pre><pre>Another note.</pre>";
    let fx = json!([{"retag": "pre", "to": "p", "count": 2}, {"find": "liv.XXI", "replace": "liv. XXI"}]);
    let (n, out) = run(&d, body, fx).unwrap();
    assert_eq!(n, 3);
    let x = member(&out, "OEBPS/a.xhtml");
    assert!(!x.contains("<pre") && x.contains("<p>A note, liv. XXI here.</p>"));
    assert!(
        run(&d, body, json!([{"retag": "pre", "to": "p", "count": 3}]))
            .unwrap_err()
            .contains("retag 'pre': 2 hits, expected 3")
    );
}

#[test]
fn space_in_find_matches_source_line_breaks() {
    let d = tempfile::tempdir().unwrap();
    let fx = json!([{"find": "Romein 161BC,were", "replace": "Rome in 161BC, were"}]);
    let (n, out) = run(
        &d,
        "<p>Thefirstknown Jews in Romein\n161BC,were here.</p>",
        fx,
    )
    .unwrap();
    assert_eq!(n, 1);
    assert!(text(&out).contains("Rome in 161BC, were here."));
}

#[test]
fn regex_corrections() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p>In the 1 8th century and in 1 968 ( 1 ) and 1 950s.</p>";
    let fx = json!([{"regex": r"(?<![\d,.])1 (\d{3}s?|\dth)\b", "replace": r"1\1", "count": 3}]);
    let (n, out) = run(&d, body, fx).unwrap();
    assert_eq!(n, 1);
    assert!(text(&out).contains("In the 18th century and in 1968 ( 1 ) and 1950s."));
    let fx = json!([{"regex": r"(?<![\d,.])1 (\d{3}s?|\dth)\b", "replace": r"1\1", "count": 4}]);
    assert!(
        run(&d, body, fx)
            .unwrap_err()
            .contains("3 hits, expected 4")
    );
}

#[test]
fn drop_inline_elements() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p>nos minutes<sub>z </sub>valent cher, <i>x</i>campaign and <sub>2</sub></p>";
    let fx =
        json!([{"drop": "sub", "text": "z", "count": 1}, {"drop": "i", "text": "x", "count": 1}]);
    let (n, out) = run(&d, body, fx).unwrap();
    assert_eq!(n, 2);
    assert!(text(&out).contains("nos minutes valent cher, campaign and 2"));
    assert!(
        run(&d, body, json!([{"drop": "sub", "text": "q"}]))
            .unwrap_err()
            .contains("drop sub:'q': 0 hits, expected 1")
    );
}

#[test]
fn join_paragraph_cut_by_page_break() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p>The market was <i>very</i></p>\n<p>volatile that year.</p>\n<p>Next.</p><p>hyphen- </p><p>ated</p>";
    let fx = json!([{"join": "volatile that", "count": 1}, {"join": "ated", "sep": "", "count": 1}, {"find": "hyphen-", "replace": "hyphen"}]);
    let (n, out) = run(&d, body, fx).unwrap();
    assert_eq!(n, 3);
    let x = member(&out, "OEBPS/a.xhtml");
    assert!(
        x.contains("<p>The market was <i>very</i> volatile that year.</p>")
            && x.contains("<p>hyphenated</p>")
    );
    assert_eq!(x.matches("<p>").count(), 3);
    let fx = json!([{"join": "Next.", "count": 1}, {"join": "volatile", "count": 1}, {"join": "Next.", "count": 1}]);
    assert!(
        run(&d, body, fx)
            .unwrap_err()
            .contains("join 'Next.': 0 hits, expected 1")
    );
}

#[test]
fn insert_block_and_retag_by_text() {
    let d = tempfile::tempdir().unwrap();
    let body = "<h1>Title</h1><p>»So«, sagte sie.</p><h1>2 Next chapter</h1><p>4 Line 177</p>";
    let fx = json!([
        {"insert": "1 First chapter", "before": "»So«, sagte", "tag": "h2", "count": 1},
        {"retag": "h1", "to": "h2", "text": "2 Next", "count": 1},
        {"retag": "p", "to": "h2", "text": "4 Line 177", "count": 1}
    ]);
    let (_, out) = run(&d, body, fx).unwrap();
    let x = member(&out, "OEBPS/a.xhtml");
    assert!(x.contains("<h1>Title</h1><h2>1 First chapter</h2>\n<p>»So«, sagte sie.</p><h2>2 Next chapter</h2><h2>4 Line 177</h2>"), "{x}");
}

#[test]
fn split_numbered_items_out_of_one_block() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p class=\"li\" id=\"q\">1. Who? 2. Why? 3. Where?</p><p>Was <i>machte</i> 2. er?</p>";
    let fx = json!([{"split": " 2. ", "count": 1}, {"split": " 3. ", "count": 1}]);
    let (n, out) = run(&d, body, fx).unwrap();
    assert_eq!(n, 2);
    let x = member(&out, "OEBPS/a.xhtml");
    assert!(x.contains("<p class=\"li\" id=\"q\">1. Who?</p>\n<p class=\"li\">2. Why?</p>\n<p class=\"li\">3. Where?</p><p>Was"), "{x}");
}

#[test]
fn drop_figure_by_image_file() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p>a</p><div class=\"fig\"><img src=\"../images/i0026.png\" alt=\"\"/></div><div class=\"fig\"><img src=\"../images/i0027.png\" alt=\"\"/></div><p>b</p>";
    let (_, out) = run(&d, body, json!([{"drop": "div", "src": "i0026.png", "count": 1}])).unwrap();
    let x = member(&out, "OEBPS/a.xhtml");
    assert!(!x.contains("i0026") && x.contains("i0027"), "{x}");
    assert!(
        run(&d, body, json!([{"drop": "div", "src": "0026.png", "count": 1}]))
            .unwrap_err()
            .contains("drop div:'0026.png': 0 hits, expected 1")
    );
}

#[test]
fn join_skips_blank_spacer_blocks() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p>one that can combine</p><p/><p><b> </b></p><p><img src=\"x.png\"/></p><p>solid strategies</p><p/><p>style.</p>";
    let fx = json!([{"join": "solid strategies", "count": 1}, {"join": "style.", "count": 1}]);
    let (_, out) = run(&d, body, fx).unwrap();
    let x = member(&out, "OEBPS/a.xhtml");
    // the image block stops the walk back; the empty <p/> between the last halves is skipped
    assert!(x.contains("<p>one that can combine</p><p/><p><b> </b></p><p><img src=\"x.png\"/> solid strategies style.</p>"), "{x}");
}

#[test]
fn join_key_ignores_spacing_fixed_before() {
    let d = tempfile::tempdir().unwrap();
    let fx = json!([{"regex": r"(?<=\w) - (?=\w)", "replace": "-"}, {"join": "cost - effective"}]);
    let (n, out) = run(&d, "<p>the most</p><p>cost - effective way</p>", fx).unwrap();
    assert_eq!(n, 2);
    assert!(member(&out, "OEBPS/a.xhtml").contains("<p>the most cost-effective way</p>"));
}

#[test]
fn line_break_hyphen_across_inline_markup() {
    let d = tempfile::tempdir().unwrap();
    let fx = json!([{"find": "tribu- nals", "replace": "tribunals"}, {"find": "pro- tests", "replace": "protests"}]);
    let (n, out) = run(
        &d,
        "<p><i>these tribu-</i> <i>nals</i> and pro- tests</p>",
        fx,
    )
    .unwrap();
    assert_eq!(n, 2);
    assert!(member(&out, "OEBPS/a.xhtml").contains("<i>these tribu</i><i>nals</i> and protests"));
}

#[test]
fn trim_stray_dots_before_a_block_across_markup() {
    let d = tempfile::tempdir().unwrap();
    let body = "<p>. <b> Time and Politics</b></p><p><span>.<br/> Quand il fallut</span></p><p>Keep. this</p>";
    let fx = json!([{"trim": "Time and Politics", "count": 1}, {"trim": "Quand il", "count": 1}]);
    let (n, out) = run(&d, body, fx).unwrap();
    assert_eq!(n, 2);
    let x = member(&out, "OEBPS/a.xhtml");
    assert!(x.contains("<b>Time and Politics</b>") && x.contains("<span><br") && x.contains(">Quand il fallut</span>") && !x.contains(".<br"), "{x}");
    assert!(run(&d, body, json!([{"trim": "Keep this", "count": 1}])).unwrap_err().contains("trim 'Keep this': 0 hits, expected 1"));
}
