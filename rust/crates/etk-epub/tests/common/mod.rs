//! Test EPUBs, as `tests/conftest.py` builds them.
#![allow(dead_code)]
use etk_epub::zipfile::{Zip, decode_ignore, write_epub};

const XHTML: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>{t}</title></head><body>{b}</body></html>";

/// docs: (file name, body html); written under OEBPS/ with a minimal OPF
pub fn make_epub(path: &str, docs: &[(&str, &str)]) {
    let mut files: Vec<(String, Vec<u8>)> = vec![(
        "META-INF/container.xml".into(),
        b"<?xml version=\"1.0\"?><container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>".to_vec(),
    )];
    let (mut items, mut refs) = (String::new(), String::new());
    for (k, (fn_, body)) in docs.iter().enumerate() {
        let x = XHTML
            .replace("{t}", &format!("Doc {k}"))
            .replace("{b}", body);
        files.push((format!("OEBPS/{fn_}"), x.into_bytes()));
        items +=
            &format!("<item id=\"d{k}\" href=\"{fn_}\" media-type=\"application/xhtml+xml\"/>");
        refs += &format!("<itemref idref=\"d{k}\"/>");
    }
    let opf = format!(
        "<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"id\">x</dc:identifier><dc:title>T</dc:title><dc:language>en</dc:language></metadata><manifest>{items}</manifest><spine>{refs}</spine></package>"
    );
    files.push(("OEBPS/content.opf".into(), opf.into_bytes()));
    write_epub(path, &files).unwrap();
}

/// one member as text
pub fn member(path: &str, name: &str) -> String {
    decode_ignore(&Zip::open(path).unwrap().read(name).unwrap())
}

/// text of every .xhtml member, tags removed, whitespace collapsed
pub fn text(path: &str) -> String {
    let mut z = Zip::open(path).unwrap();
    let mut names = z.namelist();
    names.sort();
    let tag = regex::Regex::new(r"<[^>]+>").unwrap();
    let all: Vec<String> = names
        .iter()
        .filter(|n| n.ends_with(".xhtml"))
        .map(|n| {
            etk_epub::reader::unescape(&tag.replace_all(&decode_ignore(&z.read(n).unwrap()), " "))
        })
        .collect();
    all.join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
