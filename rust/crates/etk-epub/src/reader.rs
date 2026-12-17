//! Read the text of an EPUB in reading (spine) order (port of `epub/reader.py`).
use crate::zipfile::{Zip, decode_ignore};
use etk_core::pytext;
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

/// One block of text: (kind, text, file). kind is p/li/blockquote/div/td/pre/dd/dt/tr/section, or "h".
pub type Block = (String, String, String);

static ITEM_ID_HREF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<(?:\w+:)?item\b[^>]*?\bid="([^"]+)"[^>]*?href="([^"]+)""#).unwrap()
});
static ITEM_HREF_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<(?:\w+:)?item\b[^>]*?href="([^"]+)"[^>]*?\bid="([^"]+)""#).unwrap()
});
static ITEMREF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<(?:\w+:)?itemref\b[^>]*idref="([^"]+)""#).unwrap());
static TEXTFILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.(x?html?|xml)$").unwrap());
static SKIP_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<(script|style|head)\b").unwrap());
static BR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?is)<br{}*/?>", pytext::S)).unwrap());
static OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<(p|h[1-6]|li|blockquote|div|td|tr|section|dd|dt|pre)\b[^>]*>").unwrap()
});
static CLOSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?is)</(p|h[1-6]|li|blockquote|div|td|tr|section|dd|dt|pre){}*>",
        pytext::S
    ))
    .unwrap()
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("{}+", pytext::S)).unwrap());

/// `os.path.normpath` (POSIX).
pub fn normpath(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let initial = if p.starts_with("//") && !p.starts_with("///") {
        2
    } else if p.starts_with('/') {
        1
    } else {
        0
    };
    let mut out: Vec<&str> = Vec::new();
    for c in p.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c != ".." || (initial == 0 && out.is_empty()) || out.last() == Some(&"..") {
            out.push(c);
        } else if !out.is_empty() {
            out.pop();
        }
    }
    let s = "/".repeat(initial) + &out.join("/");
    if s.is_empty() { ".".into() } else { s }
}

/// `os.path.join(a, b)` (POSIX, two parts).
fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// `os.path.dirname` (POSIX).
fn dirname(p: &str) -> &str {
    let head = &p[..p.rfind('/').map_or(0, |i| i + 1)];
    let t = head.trim_end_matches('/');
    if t.is_empty() { head } else { t }
}

/// `html.unescape`.
pub fn unescape(s: &str) -> String {
    htmlize::unescape(s).into_owned()
}

/// `re.sub(r"(?is)<(script|style|head)\b.*?</\1>", " ", t)` (the regex crate has no back-references).
fn drop_skipped(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut pos = 0;
    let lower = t.to_ascii_lowercase(); // same byte offsets as t
    while let Some(m) = SKIP_OPEN.find_at(t, pos) {
        let name = &lower[m.start() + 1..m.end()];
        let close = format!("</{name}>");
        match lower[m.end()..].find(&close) {
            Some(k) => {
                out.push_str(&t[pos..m.start()]);
                out.push(' ');
                pos = m.end() + k + close.len();
            }
            None => {
                // no closing tag: the regex fails here and scanning resumes one char later
                let next = m.start() + t[m.start()..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&t[pos..next]);
                pos = next;
            }
        }
    }
    out.push_str(&t[pos..]);
    out
}

fn spine_order(z: &mut Zip, names: &[String]) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    if let Some(opf) = names.iter().find(|n| n.ends_with(".opf")).cloned() {
        let o = decode_ignore(&z.read(&opf).unwrap_or_default());
        let base = dirname(&opf);
        let mut items: HashMap<String, String> = HashMap::new();
        for c in ITEM_ID_HREF.captures_iter(&o) {
            items.insert(c[1].to_string(), c[2].to_string());
        }
        for c in ITEM_HREF_ID.captures_iter(&o) {
            items.insert(c[2].to_string(), c[1].to_string());
        }
        for c in ITEMREF.captures_iter(&o) {
            if let Some(h) = items.get(&c[1]) {
                let un = unescape(h);
                let path = un.split('#').next().unwrap_or("");
                let dec = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
                let p = normpath(&join(base, &dec)).replace('\\', "/");
                if names.contains(&p) && !order.contains(&p) {
                    order.push(p);
                }
            }
        }
    }
    if order.is_empty() {
        order = names
            .iter()
            .filter(|n| TEXTFILE.is_match(n) && !n.contains("META-INF") && !n.ends_with(".opf"))
            .cloned()
            .collect();
        order.sort();
    }
    order
}

fn kind(tag: &str) -> &str {
    match tag {
        "p" | "li" | "blockquote" | "div" | "td" | "pre" | "dd" | "dt" | "tr" | "section" => tag,
        t if t.starts_with('h') => "h",
        _ => "div",
    }
}

pub fn spine_text(path: &str) -> Result<Vec<Block>, Box<dyn std::error::Error>> {
    let mut z = Zip::open(path)?;
    let names = z.namelist();
    let order = spine_order(&mut z, &names);
    let mut blocks = Vec::new();
    for n in order {
        let t = decode_ignore(&z.read(&n)?);
        let t = drop_skipped(&t);
        let t = BR.replace_all(&t, " ");
        let t = OPEN.replace_all(&t, |c: &regex::Captures| {
            format!("\x01{}\x02", c[1].to_lowercase())
        });
        let t = CLOSE.replace_all(&t, "\x01");
        let t = unescape(&TAG.replace_all(&t, ""));
        for seg in t.split('\x01') {
            let (tag, txt) = match seg.split_once('\x02') {
                Some((a, b)) => (a, b),
                None => ("div", seg),
            };
            let txt = WS.replace_all(txt, " ");
            let txt = pytext::strip(&txt);
            if !txt.is_empty() {
                blocks.push((kind(tag).to_string(), txt.to_string(), n.clone()));
            }
        }
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normpath_like_python() {
        assert_eq!(normpath("OEBPS/../a//b/./c"), "a/b/c");
        assert_eq!(normpath("../x"), "../x");
        assert_eq!(normpath(""), ".");
        assert_eq!(join("OEBPS", "text/a.xhtml"), "OEBPS/text/a.xhtml");
        assert_eq!(dirname("OEBPS/content.opf"), "OEBPS");
        assert_eq!(dirname("content.opf"), "");
    }
    #[test]
    fn skipped_elements_without_backreferences() {
        assert_eq!(
            drop_skipped("a<STYLE x>p{}</style>b<script>1"),
            "a b<script>1"
        );
    }
}
