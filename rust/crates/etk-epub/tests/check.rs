//! `compare` against Python's `check.compare` (fixtures/compare.json from the Python toolkit).
use etk_epub::check::compare_limit;

#[test]
fn compare_like_python() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    let cases: serde_json::Value =
        serde_json::from_slice(&std::fs::read(format!("{dir}compare.json")).unwrap()).unwrap();
    for c in cases.as_array().unwrap() {
        let (a, b, lim) = (
            c[0].as_str().unwrap(),
            c[1].as_str().unwrap(),
            c[2].as_u64().unwrap() as usize,
        );
        let (n0, n1, lost, diffs) =
            compare_limit(&format!("{dir}{a}.epub"), &format!("{dir}{b}.epub"), lim).unwrap();
        let got = serde_json::json!([
            [n0, n1, lost],
            diffs.iter().map(|(x, y)| [x, y]).collect::<Vec<_>>()
        ]);
        assert_eq!(
            got,
            serde_json::json!([c[3], c[4]]),
            "{a} vs {b} limit {lim}"
        );
    }
}
