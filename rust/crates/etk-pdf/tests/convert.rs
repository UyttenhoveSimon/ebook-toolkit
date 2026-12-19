//! Golden test: every convert() call of the 1.x Python PDF test suite must give the same stats and the same
//! EPUB members as ebook-toolkit 1.1 did (fixtures generated with it, now frozen); rendered images only need to
//! be valid PNGs.
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

fn fixtures() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"))
}

fn mask_uuid(b: &[u8]) -> Vec<u8> {
    let re = regex::bytes::Regex::new(r"urn:uuid:[0-9a-f-]{36}").unwrap();
    re.replace_all(b, &b""[..]).into_owned()
}

#[test]
fn python_test_suite_conversions() {
    let cases: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixtures().join("cases.json")).unwrap()).unwrap();
    let tmp = std::env::temp_dir().join(format!("etk-pdf-golden-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    // the only test in this binary: nothing else reads the environment meanwhile
    unsafe { std::env::set_var("EBOOK_TOOLKIT_DICT", fixtures().join("words")) };
    let mut bad = vec![];
    for c in cases.as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        match c["jobs"].as_str() {
            Some(j) => unsafe { std::env::set_var("EBOOK_TOOLKIT_JOBS", j) },
            None => unsafe { std::env::remove_var("EBOOK_TOOLKIT_JOBS") },
        }
        let pdf = fixtures().join(c["pdf"].as_str().unwrap());
        let out = tmp.join(format!("{name}.epub"));
        let st = etk_pdf::convert::convert(
            pdf.to_str().unwrap(),
            out.to_str().unwrap(),
            c["title"].as_str().unwrap(),
            c["author"].as_str().unwrap(),
            c["lang"].as_str().unwrap(),
        )
        .unwrap();
        let s = &c["stats"];
        let want = (
            s["chapters"].as_u64(),
            s["images"].as_u64(),
            s["words"].as_u64(),
            s["body"].as_f64(),
            s["running"].as_u64(),
        );
        let got = (
            Some(st.chapters as u64),
            Some(st.images as u64),
            Some(st.words as u64),
            Some(st.body),
            Some(st.running as u64),
        );
        if want != got {
            bad.push(format!("{name}: stats {got:?} != {want:?}"));
            continue;
        }
        let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
        let members = c["members"].as_object().unwrap();
        let mut want_names: Vec<&String> = members.keys().collect();
        let mut got_names: Vec<&String> = names.iter().collect();
        want_names.sort();
        got_names.sort();
        if want_names != got_names {
            bad.push(format!("{name}: members {got_names:?} != {want_names:?}"));
            continue;
        }
        for n in &names {
            let mut b = vec![];
            z.by_name(n).unwrap().read_to_end(&mut b).unwrap();
            // renders come from hayro, not from MuPDF as in 1.x: same files, other pixels
            if n.ends_with(".png") {
                if image::load_from_memory(&b).is_err() {
                    bad.push(format!("{name}: {n} is not a PNG"));
                }
                continue;
            }
            let h: String = Sha256::digest(mask_uuid(&b))
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect();
            if h != members[n].as_str().unwrap() {
                bad.push(format!("{name}: {n} differs"));
            }
        }
    }
    std::fs::remove_dir_all(&tmp).ok();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
