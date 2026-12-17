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

/// the test dictionaries of tests/conftest.py (`word count` lines, most frequent first)
pub fn dict_dir(dir: &std::path::Path) -> String {
    let langs: [(&str, &[&str]); 4] = [
        (
            "en",
            &[
                "the",
                "of",
                "and",
                "to",
                "in",
                "a",
                "is",
                "was",
                "it",
                "that",
                "for",
                "with",
                "as",
                "his",
                "on",
                "be",
                "at",
                "by",
                "this",
                "had",
                "not",
                "are",
                "but",
                "from",
                "or",
                "have",
                "times",
                "best",
                "worst",
                "age",
                "wisdom",
                "foolishness",
                "epoch",
                "belief",
                "incredulity",
                "season",
                "light",
                "darkness",
                "spring",
                "hope",
                "winter",
                "despair",
                "exchanges",
                "effect",
                "effects",
                "together",
                "level",
                "market",
                "trading",
                "order",
                "orders",
                "price",
                "prices",
                "number",
                "stock",
                "stocks",
                "section",
                "chapter",
                "figure",
                "table",
                "book",
                "reader",
                "story",
                "college",
                "bills",
                "hell",
                "different",
                "office",
                "benefit",
                "people",
                "because",
                "however",
                "between",
                "before",
                "after",
                "during",
                "should",
                "would",
                "could",
                "their",
                "there",
                "these",
                "those",
                "where",
                "which",
                "while",
                "about",
                "other",
                "into",
                "over",
                "under",
                "again",
                "further",
                "then",
                "once",
                "here",
                "when",
                "why",
                "how",
                "all",
                "any",
                "both",
                "each",
                "few",
                "more",
                "most",
                "some",
                "such",
                "only",
                "own",
                "same",
                "than",
                "too",
                "very",
                "can",
                "will",
                "just",
                "don",
                "college",
                "students",
                "effective",
                "really",
                "unparalleled",
                "realistically",
                "cornwallis",
                "rudimentary",
                "investment",
                "fortunate",
                "majority",
                "important",
                "journalism",
                "advertising",
                "criteria",
                "two",
                "thirds",
                "two-thirds",
            ],
        ),
        (
            "fr",
            &[
                "le",
                "la",
                "les",
                "de",
                "des",
                "et",
                "est",
                "un",
                "une",
                "que",
                "qui",
                "dans",
                "en",
                "du",
                "pour",
                "pas",
                "au",
                "sur",
                "il",
                "elle",
                "ne",
                "se",
                "plus",
                "par",
                "temps",
                "était",
                "avait",
                "été",
                "autre",
                "comme",
                "tout",
                "tous",
                "livre",
                "chapitre",
                "page",
                "monde",
                "homme",
                "femme",
                "jour",
                "nuit",
                "montagne",
                "vallée",
                "maison",
                "était",
                "pendant",
                "leur",
                "fait",
                "faire",
                "dire",
                "voir",
                "quelque",
                "chose",
                "par",
                "dessus",
                "par-dessus",
            ],
        ),
        ("de", &["der", "die", "das", "und", "ist"]),
        ("it", &["il", "di", "che", "la"]),
    ];
    for (lang, words) in langs {
        let s: String = words
            .iter()
            .enumerate()
            .map(|(i, w)| format!("{w} {}\n", 100000 - i * 10))
            .collect();
        std::fs::write(dir.join(format!("{lang}.txt")), s).unwrap();
    }
    dir.to_string_lossy().into_owned()
}
