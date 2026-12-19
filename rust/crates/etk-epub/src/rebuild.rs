//! Rebuild any EPUB into a strictly valid EPUB 3 without changing its text (port of `epub/rebuild.py`).
//!
//! META (optional, e.g. exported from Calibre): `{"title", "authors", "language", "uuid", "cover"}`;
//! without it title/authors/language are read from the source OPF.
//!
//! Python used html5lib for documents that are not well-formed XML (html5ever here: same algorithm), Pillow to
//! verify/convert images (the `image` crate: images in other formats than JPEG/PNG/GIF are re-encoded, so their
//! bytes differ) and PyMuPDF to rasterise SVG images (the `mupdf` crate).
use crate::css::{self, Decl, Rule};
use crate::fix::entities_to_numeric;
use crate::reader::{normpath, unescape};
use crate::xml::{self, Doc, Slot};
use crate::zipfile::{Zip, decode_ignore, write_epub};
use etk_core::{pyre, pytext};
use fancy_regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const XHTML: &str = "http://www.w3.org/1999/xhtml";
const EPUBNS: &str = "http://www.idpf.org/2007/ops";

fn rx(p: &str) -> Regex {
    pyre::compile(p).unwrap()
}
fn rxf(p: &str) -> Regex {
    pyre::compile_full(p).unwrap()
}
fn rxs(p: &str) -> Regex {
    pyre::compile_start(p).unwrap()
}
fn found(r: &Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}
fn sub(r: &Regex, s: &str, rep: &str) -> String {
    pyre::replace_with(r, s, |_| rep.to_string()).0
}
fn group1(r: &Regex, s: &str) -> Option<String> {
    r.captures(s)
        .ok()
        .flatten()
        .and_then(|c| c.get(1).map(|m| m.as_str().to_string()))
}

macro_rules! re {
    ($name:ident, $f:ident, $p:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| $f($p));
    };
}

re!(SEL_CHARS, rxf, r#"[\w\s.#:,>+~*()\[\]=\"'|^$-]+"#);
re!(SEL_BRACES, rx, r"[{};]");
re!(COMBINATOR_WS, rx, r"\s*([>+~])\s*");
re!(DOUBLE_COMB, rx, r"[>+~]{2,}");
re!(
    SEL_BAD,
    rx,
    r"(^|[\s>+~])[.#]($|[\s>+~.#:])|::?$|::?[\s>+~]"
);
re!(WS, rx, r"\s+");
re!(URL_FN, rx, r#"url\(\s*['"]?([^'")]+)['"]?\s*\)"#);
re!(URL_ANY, rx, r"url\([^)]*\)");
re!(PROP_NAME, rxf, r"-?[a-z][a-z0-9-]*");
re!(VAL_BAD, rx, r"[{};\n\r<>=]|expression\(");
re!(TITLE_TAG, rx, r"(?is)<title[^>]*>(.*?)</title>");
re!(TAGS, rx, r"<[^>]+>");
re!(DOCTYPE, rx, r"(?is)<!DOCTYPE[^>]*>");
re!(
    SELF_CLOSING_RAW,
    rx,
    r"(?is)<(script|style|title|textarea)\b([^>]*)/>"
);
re!(
    SELF_CLOSING_BLOCK,
    rx,
    r"(?is)<(a|div|span|p|i|b|em|strong|td|th|li|section)\b([^>]*)/>"
);
re!(CSS_LINK, rx, r#"(?is)<link[^>]+rel=["']?stylesheet[^>]*>"#);
re!(LINK_HREF, rx, r#"href=["']([^"']+)"#);
re!(STYLE_BLOCK, rx, r"(?is)<style[^>]*>(.*?)</style>");
re!(DIGITS, rxf, r"\d+");
re!(INT, rxf, r"-?\d+");
re!(CLASS_OK, rxf, r"[A-Za-z_][\w-]*");
re!(ID_BAD, rx, r"[^\w.-]");
re!(ID_START, rxs, r"[A-Za-z_]");
re!(EXTERNAL, rxs, r"(?i)^(https?|mailto|ftp):");
re!(SCHEME, rxs, r"^\w+:");
re!(PCT_BAD, rx, r"%(?![0-9A-Fa-f]{2})");
re!(HOST_OK, rxf, r"[A-Za-z0-9.-]+");
re!(CTRL, rx, r"[\x00-\x08\x0b\x0c\x0e-\x1f\x{fffe}\x{ffff}]");
re!(DC_TITLE, rx, r"(?s)<dc:title[^>]*>(.*?)</dc:title>");
re!(DC_CREATOR, rx, r"(?s)<dc:creator[^>]*>(.*?)</dc:creator>");
re!(DC_LANG, rx, r"<dc:language[^>]*>([^<]+)</dc:language>");
re!(FULLPATH, rx, r#"full-path="([^"]+)""#);
re!(ITEM, rx, r"<(?:\w+:)?item\b[^>]*>");
re!(ATTR, rx, r#"([\w:-]+)="([^"]*)""#);
re!(ITEMREF, rx, r#"<(?:\w+:)?itemref\b[^>]*idref="([^"]+)""#);
re!(HTML_NAME, rx, r"(?i)\.x?html?$");
re!(ENC_URI, rx, r#"URI="([^"]+)""#);
re!(SPINE_TOC, rx, r#"<(?:\w+:)?spine\b[^>]*toc="([^"]+)""#);
static LANGRX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*\n?\z").unwrap());

const INLINE: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "br", "cite", "code", "dfn", "em", "i", "img", "kbd", "mark",
    "q", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr", "ruby",
    "rt", "rp", "del", "ins",
];
const BLOCK: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "div",
    "dl",
    "dt",
    "dd",
    "figure",
    "figcaption",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "caption",
    "colgroup",
    "col",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "ul",
    "main",
];
const RENAME: &[(&str, Option<&str>)] = &[
    ("center", Some("div")),
    ("font", Some("span")),
    ("big", Some("span")),
    ("tt", Some("code")),
    ("strike", Some("s")),
    ("blink", Some("span")),
    ("acronym", Some("abbr")),
    ("listing", Some("pre")),
    ("xmp", Some("pre")),
    ("plaintext", Some("pre")),
    ("dir", Some("ul")),
    ("menu", Some("ul")),
    ("image", Some("img")),
    ("nobr", Some("span")),
    ("marquee", Some("div")),
    ("frame", None),
    ("frameset", None),
    ("iframe", None),
    ("object", None),
    ("embed", None),
    ("script", None),
    ("style", None),
    ("link", None),
    ("meta", None),
    ("form", Some("div")),
    ("input", None),
    ("button", Some("span")),
    ("select", None),
    ("textarea", None),
    ("label", Some("span")),
    ("fieldset", Some("div")),
    ("legend", Some("div")),
    ("basefont", None),
    ("noscript", Some("div")),
    ("audio", None),
    ("video", None),
    ("source", None),
    ("canvas", None),
    ("map", None),
    ("area", None),
    ("math", None),
    ("body", Some("div")),
    ("html", Some("div")),
    ("head", None),
    ("title", None),
    ("article", Some("div")),
    ("header", Some("div")),
    ("footer", Some("div")),
    ("main", Some("div")),
    ("aside", Some("div")),
    ("address", Some("div")),
    ("figure", Some("div")),
    ("figcaption", Some("div")),
    ("nav", Some("div")),
    ("section", Some("div")),
    ("hgroup", Some("div")),
    ("summary", Some("div")),
    ("details", Some("div")),
    ("picture", Some("span")),
    ("template", None),
    ("dialog", Some("div")),
    ("time", Some("span")),
    ("data", Some("span")),
    ("output", Some("span")),
];

fn attr_ok(tag: &str) -> &'static [&'static str] {
    match tag {
        "a" => &["href"],
        "img" => &["src", "alt", "width", "height"],
        "td" | "th" => &["colspan", "rowspan"],
        "ol" => &["start", "reversed"],
        "li" => &["value"],
        "col" | "colgroup" => &["span"],
        "q" | "blockquote" | "del" | "ins" => &["cite"],
        _ => &[],
    }
}

fn is_in(t: &str, l: &[&str]) -> bool {
    l.contains(&t)
}

/// `html.escape(s, quote)`
pub fn escape(s: &str, quote: bool) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' if quote => o.push_str("&quot;"),
            '\'' if quote => o.push_str("&#x27;"),
            c => o.push(c),
        }
    }
    o
}

fn dirname(p: &str) -> &str {
    p.rfind('/').map_or("", |i| &p[..i])
}
fn basename(p: &str) -> &str {
    p.rfind('/').map_or(p, |i| &p[i + 1..])
}
fn pjoin(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// `resolve(frm_dir, href)`: (path, fragment)
fn resolve(frm: &str, href: &str) -> (Option<String>, String) {
    let h = unescape(href);
    let h = pytext::strip(&h);
    let (path, frag) = h.split_once('#').unwrap_or((h, ""));
    let path = pyre::unquote(path);
    if path.is_empty() {
        return (None, frag.to_string());
    }
    let p = if frm.is_empty() {
        normpath(&path)
    } else {
        normpath(&pjoin(frm, &path))
    };
    (Some(p), frag.to_string())
}

/// Conservative CSS selector grammar check (EPUBCheck rejects invalid rules).
pub fn valid_selector(sel: &str) -> bool {
    if sel.is_empty() || !found(&SEL_CHARS, sel) || found(&SEL_BRACES, sel) {
        return false;
    }
    for part in sel.split(',') {
        let p = pyre::subn(&COMBINATOR_WS, r"\1", pytext::strip(part)).0;
        let (Some(first), Some(last)) = (p.chars().next(), p.chars().last()) else {
            return false;
        };
        if ">+~".contains(first) || ">+~".contains(last) || found(&DOUBLE_COMB, &p) {
            return false;
        }
        if p.matches('[').count() != p.matches(']').count()
            || p.matches('(').count() != p.matches(')').count()
        {
            return false;
        }
        if found(&SEL_BAD, &p) {
            return false;
        }
    }
    true
}

/// `el.tag.split("}")[-1].lower()` (None for comments etc.)
fn tag(d: &Doc, id: usize) -> Option<String> {
    d.is_element(id).then(|| d.localname(id).to_lowercase())
}
fn tag_is(d: &Doc, id: usize, l: &[&str]) -> bool {
    tag(d, id).is_some_and(|t| l.contains(&t.as_str()))
}
fn tag_of(d: &Doc, id: Option<usize>) -> String {
    id.and_then(|i| tag(d, i)).unwrap_or_default()
}
fn element_kids(d: &Doc, id: usize) -> Vec<usize> {
    d.nodes[id]
        .children
        .iter()
        .copied()
        .filter(|&c| d.is_element(c))
        .collect()
}
fn append_slot(d: &mut Doc, id: usize, s: Slot, t: &str) {
    let v = d.get(id, s).unwrap_or("").to_string() + t;
    d.set(id, s, Some(v));
}
fn has_text(t: Option<&str>) -> bool {
    t.is_some_and(|t| !pytext::strip(t).is_empty())
}

fn unwrap(d: &mut Doc, el: usize) {
    let Some(parent) = d.parent(el) else { return };
    let idx = d.index(parent, el);
    let prev = d.previous(el);
    if let Some(t) = d.nodes[el].text.clone().filter(|t| !t.is_empty()) {
        match prev {
            Some(p) => append_slot(d, p, Slot::Tail, &t),
            None => append_slot(d, parent, Slot::Text, &t),
        }
    }
    let children = d.nodes[el].children.clone();
    for (i, &c) in children.iter().enumerate() {
        d.insert(parent, idx + i, c);
    }
    let last = children.last().copied().or_else(|| d.previous(el));
    if let Some(t) = d.nodes[el].tail.clone().filter(|t| !t.is_empty()) {
        match last {
            Some(l) => append_slot(d, l, Slot::Tail, &t),
            None => append_slot(d, parent, Slot::Text, &t),
        }
    }
    d.remove(el);
}

fn drop_keep_tail(d: &mut Doc, el: usize) {
    let Some(parent) = d.parent(el) else { return };
    let prev = d.previous(el);
    if let Some(t) = d.nodes[el].tail.clone().filter(|t| !t.is_empty()) {
        match prev {
            Some(p) => append_slot(d, p, Slot::Tail, &t),
            None => append_slot(d, parent, Slot::Text, &t),
        }
    }
    d.remove(el);
}

/// `etree.cleanup_namespaces`: drop declarations that no element or attribute uses
fn cleanup_namespaces(d: &mut Doc) {
    let mut used: HashSet<(usize, String)> = HashSet::new();
    for el in d.iter(d.root) {
        if !d.is_element(el) {
            continue;
        }
        // element names are unprefixed and in no namespace by now: only attributes use declarations
        let mut prefixes: Vec<String> = vec![];
        for (k, _) in d.attrs(el) {
            if let Some((p, _)) = k.split_once(':')
                && p != "xml"
            {
                prefixes.push(format!("xmlns:{p}"));
            }
        }
        for key in prefixes {
            let mut cur = Some(el);
            while let Some(c) = cur {
                if d.ns_decls(c).iter().any(|(k, _)| *k == key) {
                    used.insert((c, key));
                    break;
                }
                cur = d.nodes[c].parent;
            }
        }
    }
    for el in d.iter(d.root) {
        if let Some(ns) = d.ns_decls_mut(el) {
            ns.retain(|(k, _)| used.contains(&(el, k.clone())));
        }
    }
}

struct Meta {
    title: String,
    authors: Vec<String>,
    language: String,
    uuid: Option<String>,
    cover: Option<String>,
}

/// manifest id -> (path, media type, properties)
type ManifestItem = (String, (Option<String>, String, String));

struct DocEntry {
    tree: Doc,
    body: usize,
    title: String,
    css: Vec<Option<String>>,
    inline_css: String,
}

/// new names and the assets taken so far, in the order Python's dicts keep them
struct Assets<'a> {
    data: &'a HashMap<String, Vec<u8>>,
    encrypted: HashSet<String>,
    renames: HashMap<String, String>,
    counter: [usize; 4],
    /// old path, new path, media type, bytes
    images: Vec<(String, String, String, Vec<u8>)>,
    fonts: Vec<(String, String, String, Vec<u8>)>,
    /// old path, new path, cleaned css (None while being cleaned)
    css_out: Vec<(String, String, Option<String>)>,
}

impl Assets<'_> {
    fn newname(&mut self, old: &str, kind: usize, ext: &str) -> String {
        self.counter[kind] += 1;
        let (folder, k) = [
            ("text", "x"),
            ("images", "i"),
            ("styles", "c"),
            ("fonts", "f"),
        ][kind];
        let n = format!("{folder}/{k}{:04}{ext}", self.counter[kind]);
        self.renames.insert(old.to_string(), n.clone());
        n
    }

    fn take_image(&mut self, old: &str) -> Option<String> {
        if let Some(i) = self.images.iter().find(|i| i.0 == old) {
            return Some(i.1.clone());
        }
        let raw = self.data.get(old)?;
        if self.encrypted.contains(old) {
            return None;
        }
        let (raw, ext, mt) = convert_image(raw)?;
        let nn = self.newname(old, 1, ext);
        self.images
            .push((old.to_string(), nn.clone(), mt.to_string(), raw));
        Some(nn)
    }

    fn take_font(&mut self, old: &str) -> Option<String> {
        if let Some(f) = self.fonts.iter().find(|f| f.0 == old) {
            return Some(f.1.clone());
        }
        let raw = self.data.get(old)?.clone();
        if self.encrypted.contains(old) {
            return None;
        }
        let b = basename(old);
        let ext = b
            .rfind('.')
            .filter(|&i| i > 0 && !b[..i].chars().all(|c| c == '.'))
            .map_or(String::new(), |i| b[i..].to_lowercase());
        let mt = match ext.as_str() {
            ".ttf" => "font/ttf",
            ".otf" => "font/otf",
            ".woff" => "font/woff",
            ".woff2" => "font/woff2",
            _ => return None,
        };
        let nn = self.newname(old, 3, &ext);
        self.fonts
            .push((old.to_string(), nn.clone(), mt.to_string(), raw));
        Some(nn)
    }

    fn take_css(&mut self, old: &str) -> Option<String> {
        if let Some(c) = self.css_out.iter().find(|c| c.0 == old) {
            return Some(c.1.clone());
        }
        let raw = self.data.get(old)?;
        let txt = decode_ignore(raw);
        let nn = self.newname(old, 2, ".css");
        self.css_out.push((old.to_string(), nn.clone(), None));
        let cleaned = self.clean_css(&txt, dirname(old), dirname(&nn));
        if let Some(c) = self.css_out.iter_mut().find(|c| c.0 == old) {
            c.2 = Some(cleaned);
        }
        Some(nn)
    }

    fn clean_css(&mut self, text: &str, frm: &str, new_dir: &str) -> String {
        let mut out: Vec<String> = vec![];
        for r in css::parse_stylesheet(text) {
            match r {
                Rule::Error => {}
                Rule::At {
                    lower_keyword,
                    prelude,
                    content,
                } => {
                    if lower_keyword == "font-face"
                        && let Some(content) = content.as_ref().filter(|c| !c.is_empty())
                    {
                        let mut good: Option<Vec<String>> = Some(vec![]);
                        for d in css::parse_declaration_list(content) {
                            let Decl::Declaration {
                                name,
                                lower_name,
                                value,
                                ..
                            } = d
                            else {
                                continue;
                            };
                            let mut val = pytext::strip(&css::serialize(&value)).to_string();
                            if lower_name == "src" {
                                let urls: Vec<String> = URL_FN
                                    .captures_iter(val.as_str())
                                    .flatten()
                                    .map(|c| c[1].to_string())
                                    .collect();
                                let mut new = vec![];
                                for u in urls {
                                    let (p, _) = resolve(frm, &u);
                                    if let Some(nn) = p.and_then(|p| self.take_font(&p)) {
                                        new.push(format!(
                                            "url(\"{}\")",
                                            pyre::relpath(&nn, new_dir)
                                        ));
                                    }
                                }
                                if new.is_empty() {
                                    good = None;
                                    break;
                                }
                                val = new.join(", ");
                            }
                            good.as_mut().unwrap().push(format!("{name}: {val}"));
                        }
                        if let Some(g) = good.filter(|g| !g.is_empty()) {
                            out.push(format!("@font-face {{ {} }}", g.join("; ")));
                        }
                    } else if lower_keyword == "media"
                        && let Some(content) = content
                    {
                        let inner = self.clean_css(&css::serialize(&content), frm, new_dir);
                        if !pytext::strip(&inner).is_empty() {
                            out.push(format!(
                                "@media {} {{ {inner} }}",
                                pytext::strip(&css::serialize(&prelude))
                            ));
                        }
                    }
                }
                Rule::Qualified { prelude, content } => {
                    let sel = pytext::strip(&sub(&WS, &css::serialize(&prelude), " ")).to_string();
                    if !valid_selector(&sel) {
                        continue;
                    }
                    let mut good = vec![];
                    for d in css::parse_declaration_list(&content) {
                        let Decl::Declaration {
                            lower_name,
                            value,
                            important,
                            ..
                        } = d
                        else {
                            continue;
                        };
                        if !found(&PROP_NAME, &lower_name) {
                            continue;
                        }
                        if lower_name == "direction"
                            || lower_name == "unicode-bidi"
                            || [
                                "-webkit-", "-moz-", "-ms-", "-o-", "-epub-", "-adobe-", "-kobo",
                            ]
                            .iter()
                            .any(|p| lower_name.starts_with(p))
                        {
                            continue;
                        }
                        let mut val = pytext::strip(&css::serialize(&value)).to_string();
                        if val.is_empty() || found(&VAL_BAD, &sub(&URL_ANY, &val, "")) {
                            continue;
                        }
                        if val.contains("url(") {
                            val = pyre::replace_with(&URL_FN, &val, |c| {
                                let (p, _) = resolve(frm, &c[1]);
                                match p.and_then(|p| self.take_image(&p)) {
                                    Some(nn) => format!("url(\"{}\")", pyre::relpath(&nn, new_dir)),
                                    None => "none".into(),
                                }
                            })
                            .0;
                        }
                        good.push(format!(
                            "{lower_name}: {val}{}",
                            if important { " !important" } else { "" }
                        ));
                    }
                    if !good.is_empty() {
                        out.push(format!("{sel} {{ {} }}", good.join("; ")));
                    }
                }
            }
        }
        out.join("\n")
    }
}

/// Verify an image decodes completely; SVG is rasterised to PNG, other formats re-encoded as PNG.
/// Returns (bytes, extension, media type), or None to drop it.
fn convert_image(raw: &[u8]) -> Option<(Vec<u8>, &'static str, &'static str)> {
    use image::ImageFormat as F;
    let (raw, ext, mt, fmt) = if raw.starts_with(b"\xff\xd8\xff") {
        (raw.to_vec(), ".jpg", "image/jpeg", Some(F::Jpeg))
    } else if raw.starts_with(b"\x89PNG") {
        (raw.to_vec(), ".png", "image/png", Some(F::Png))
    } else if raw.starts_with(b"GIF8") {
        (raw.to_vec(), ".gif", "image/gif", Some(F::Gif))
    } else if raw[..raw.len().min(2000)].windows(4).any(|w| w == b"<svg") {
        (render_svg(raw)?, ".png", "image/png", Some(F::Png))
    } else {
        (raw.to_vec(), "", "", None)
    };
    match fmt {
        Some(f) => {
            if f == F::Jpeg && !jpeg_complete(&raw) {
                return None;
            }
            image::load_from_memory_with_format(&raw, f).ok()?;
            Some((raw, ext, mt))
        }
        None => {
            let im = image::load_from_memory(&raw).ok()?;
            let im = match im {
                image::DynamicImage::ImageLuma8(_) | image::DynamicImage::ImageRgb8(_) => im,
                other => image::DynamicImage::ImageRgb8(other.to_rgb8()),
            };
            let mut buf = std::io::Cursor::new(Vec::new());
            im.write_to(&mut buf, F::Png).ok()?;
            Some((buf.into_inner(), ".png", "image/png"))
        }
    }
}

/// The image crate pads a truncated JPEG with grey where PIL raises "image file is truncated": require the scan data
/// after the last start-of-scan marker to reach an end-of-image marker.
fn jpeg_complete(raw: &[u8]) -> bool {
    let sos = raw.windows(2).rposition(|w| w == b"\xff\xda");
    sos.is_some_and(|i| raw[i..].windows(2).any(|w| w == b"\xff\xd9"))
}

/// An SVG image as PNG, white background, the long side at least 1200 px (as 2.x did with MuPDF)
#[cfg(not(feature = "mupdf"))]
fn render_svg(raw: &[u8]) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    static FONTS: std::sync::LazyLock<usvg::FontdbResolver> =
        std::sync::LazyLock::new(usvg::FontdbResolver::system);
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            // an EPUB's SVG must not read local files
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
        font: &*FONTS,
    };
    let tree = usvg::Tree::from_data(raw, &usvg::Options::default(), &resolvers).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let zoom = (1200.0 / w.max(h).max(1.0)).max(1.0);
    // fz_round_rect
    let (pw, ph) = (
        (w * zoom - 0.001).ceil() as u32,
        (h * zoom - 0.001).ceil() as u32,
    );
    let mut pix = tiny_skia::Pixmap::new(pw.max(1), ph.max(1))?;
    pix.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(zoom, zoom),
        &mut pix.as_mut(),
    );
    // opaque on white: drop the alpha channel
    let rgb: Vec<u8> = pix
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let im = image::RgbImage::from_raw(pix.width(), pix.height(), rgb)?;
    let mut out = std::io::Cursor::new(Vec::new());
    im.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// PyMuPDF: `pg.get_pixmap(matrix=Matrix(zoom, zoom), alpha=False).tobytes("png")` with the long side >= 1200 px
#[cfg(feature = "mupdf")]
fn render_svg(raw: &[u8]) -> Option<Vec<u8>> {
    use mupdf::{Colorspace, Document, ImageFormat, Matrix};
    let doc = Document::from_bytes(raw, "svg").ok()?;
    let pg = doc.load_page(0).ok()?;
    let r = pg.bounds().ok()?;
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    let zoom = (1200.0 / w.max(h).max(1.0)).max(1.0);
    let pix = pg
        .to_pixmap(
            &Matrix::new_scale(zoom, zoom),
            &Colorspace::device_rgb(),
            false,
            true,
        )
        .ok()?;
    let mut out = Vec::new();
    pix.write_to(&mut out, ImageFormat::PNG).ok()?;
    Some(out)
}

fn parse_doc(raw: &[u8], p: &str) -> DocEntry {
    let txt0 = decode_ignore(raw);
    let head_title = group1(&TITLE_TAG, &txt0);
    let txt = sub(&DOCTYPE, &entities_to_numeric(&txt0), "");
    let mut parsed: Option<(Doc, usize)> = None;
    if let Ok(mut d) = xml::parse(txt.as_bytes()) {
        for e in d.iter(d.root) {
            if d.is_element(e) {
                let l = d.localname(e).to_lowercase();
                d.set_name(e, &l);
            }
        }
        cleanup_namespaces(&mut d);
        let body = d
            .iter(d.root)
            .into_iter()
            .skip(1)
            .find(|&e| d.is_element(e) && d.name(e) == "body");
        if let Some(b) = body {
            parsed = Some((d, b));
        }
    }
    let (tree, body) = parsed.unwrap_or_else(|| {
        let t2 = pyre::subn(&SELF_CLOSING_RAW, r"<\1\2></\1>", &txt).0;
        let t2 = pyre::subn(&SELF_CLOSING_BLOCK, r"<\1\2></\1>", &t2).0;
        let d = crate::html::parse(&t2);
        let b = d
            .iter(d.root)
            .into_iter()
            .skip(1)
            .find(|&e| d.is_element(e) && d.name(e) == "body")
            .unwrap();
        (d, b)
    });
    let hrefs: Vec<String> = CSS_LINK
        .find_iter(&txt)
        .flatten()
        .filter_map(|l| group1(&LINK_HREF, l.as_str()))
        .collect();
    let styles: Vec<String> = STYLE_BLOCK
        .captures_iter(txt.as_str())
        .flatten()
        .map(|c| c[1].to_string())
        .collect();
    DocEntry {
        tree,
        body,
        title: head_title.map_or(String::new(), |t| {
            pytext::strip(&unescape(&sub(&TAGS, &t, ""))).to_string()
        }),
        css: hrefs.iter().map(|h| resolve(dirname(p), h).0).collect(),
        inline_css: styles.join("\n"),
    }
}

/// svg wrappers holding a single <image> become <img>; other SVG keeps only its text
fn replace_svgs(d: &mut Doc, body: usize) {
    for svg in d.iter(body) {
        if tag(d, svg).as_deref() != Some("svg") {
            continue;
        }
        let imgs: Vec<usize> = d
            .iter(svg)
            .into_iter()
            .filter(|&e| tag(d, e).as_deref() == Some("image"))
            .collect();
        let mut href = None;
        if let Some(&i) = imgs.first() {
            for (k, v) in d.attrs(i) {
                if k.ends_with("href") {
                    href = Some(v.clone());
                }
            }
        }
        let parent = d.parent(svg);
        if let Some(h) = href.filter(|h| !h.is_empty()) {
            let new = d.new_element("img");
            d.set_attr(new, "src", &h);
            d.set_attr(new, "alt", "");
            d.nodes[new].tail = d.nodes[svg].tail.clone();
            if let Some(p) = parent {
                d.replace(p, svg, new);
            }
        } else if let Some(p) = parent {
            let words = pytext::split(&d.itertext(svg)).join(" ");
            if !words.is_empty() {
                let sp = d.new_element("span");
                d.nodes[sp].text = Some(words);
                d.nodes[sp].tail = d.nodes[svg].tail.clone();
                d.replace(p, svg, sp);
            } else {
                drop_keep_tail(d, svg);
            }
        }
    }
}

fn sanitise_elements(d: &mut Doc, body: usize) {
    for el in d.iter(body) {
        if !d.is_element(el) {
            if d.parent(el).is_some() {
                drop_keep_tail(d, el);
            }
            continue;
        }
        if el == body {
            continue;
        }
        let t = tag(d, el).unwrap();
        if let Some(&(_, r)) = RENAME.iter().find(|(k, _)| *k == t) {
            match r {
                None => {
                    if is_in(
                        &t,
                        &[
                            "script", "style", "head", "title", "meta", "link", "template",
                        ],
                    ) {
                        drop_keep_tail(d, el);
                    } else {
                        unwrap(d, el);
                    }
                }
                Some(r) => d.set_name(el, r),
            }
        } else if !is_in(&t, INLINE) && !is_in(&t, BLOCK) {
            unwrap(d, el);
        }
    }
}

fn sanitise_attributes(d: &mut Doc, body: usize) {
    for el in d.iter(body) {
        let t = tag(d, el).unwrap_or_default();
        let ok = |k: &str| {
            ["id", "class", "title", "lang", "dir"].contains(&k) || attr_ok(&t).contains(&k)
        };
        for (k, v) in d.attrs(el).to_vec() {
            let kk = if k == "xml:lang" {
                "lang".to_string()
            } else {
                k.rsplit_once(':').map_or(k.clone(), |(_, l)| l.to_string())
            };
            if !ok(&kk) {
                d.del_attr(el, &k);
                continue;
            }
            if kk != k {
                d.del_attr(el, &k);
                d.set_attr(el, &kk, &v);
            }
        }
        let isdigit = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric()))
        };
        if is_in(&t, &["td", "th"]) {
            for a in ["colspan", "rowspan"] {
                if d.attr(el, a).is_some_and(|v| !v.is_empty() && !isdigit(v)) {
                    d.del_attr(el, a);
                }
            }
        }
        for a in ["width", "height"] {
            if d.attr(el, a)
                .is_some_and(|v| !v.is_empty() && !found(&DIGITS, v))
            {
                d.del_attr(el, a);
            }
        }
        if d.attr(el, "lang")
            .is_some_and(|v| !v.is_empty() && !found(&LANGRX, v))
        {
            d.del_attr(el, "lang");
        }
        if d.attr(el, "dir")
            .is_some_and(|v| !v.is_empty() && !["ltr", "rtl", "auto"].contains(&v))
        {
            d.del_attr(el, "dir");
        }
        if d.attr(el, "start")
            .is_some_and(|v| !v.is_empty() && !found(&INT, v))
        {
            d.del_attr(el, "start");
        }
        if d.attr(el, "value")
            .is_some_and(|v| !found(&INT, v) || t != "li")
        {
            d.del_attr(el, "value");
        }
        if let Some(c) = d
            .attr(el, "class")
            .filter(|c| !c.is_empty())
            .map(str::to_string)
        {
            let parts: Vec<String> = WS
                .split(&c)
                .flatten()
                .filter(|x| found(&CLASS_OK, x))
                .map(str::to_string)
                .collect();
            let v = if parts.is_empty() {
                "x".to_string()
            } else {
                parts.join(" ")
            };
            d.set_attr(el, "class", &v);
        }
        if t == "img" && d.attr(el, "alt").is_none() {
            d.set_attr(el, "alt", "");
        }
        if d.attr(el, "reversed").is_some() {
            d.set_attr(el, "reversed", "reversed");
        }
    }
}

/// `urllib.parse.quote(s, safe=":/?#[]@!$&'()*+,;=%~-._")`
fn quote_url(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b":/?#[]@!$&'()*+,;=%~-._".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// the checked external link, or None to drop the href
fn external_href(href: &str) -> Option<String> {
    let h = sub(&WS, href, "").replace('\\', "/");
    let h = sub(&PCT_BAD, &quote_url(&h), "%25");
    // urllib.parse.urlsplit: scheme, then a //netloc up to the first / ? #
    let rest = h.split_once(':').map_or(h.as_str(), |(_, r)| r);
    let netloc = rest
        .strip_prefix("//")
        .map(|r| &r[..r.find(['/', '?', '#']).unwrap_or(r.len())])
        .unwrap_or("");
    if netloc.contains('[') != netloc.contains(']') {
        return None;
    }
    let low = h.to_lowercase();
    if netloc.is_empty() && !low.starts_with("mailto:") {
        return None;
    }
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = if let Some((_, b)) = hostinfo.split_once('[') {
        b.split_once(']').map_or(b, |(x, _)| x).to_lowercase()
    } else {
        hostinfo
            .split_once(':')
            .map_or(hostinfo, |(x, _)| x)
            .to_lowercase()
    };
    if (low.starts_with("http") || low.starts_with("ftp")) && !found(&HOST_OK, &host) {
        return None;
    }
    Some(quote_url(&h))
}

/// new `<tr><td>text</td></tr>`
fn row_with(d: &mut Doc, text: Option<String>) -> (usize, usize) {
    let tr = d.new_element("tr");
    let td = d.new_element("td");
    d.append(tr, td);
    d.nodes[td].text = text;
    (tr, td)
}

/// Move text sitting directly inside a table section into its own row/cell instead of losing it.
fn wrap_loose_text(d: &mut Doc, el: usize) -> bool {
    let mut changed = false;
    if has_text(d.nodes[el].text.as_deref()) {
        let t = pytext::strip(d.nodes[el].text.as_deref().unwrap()).to_string();
        let (tr, _) = row_with(d, Some(t));
        d.nodes[el].text = None;
        d.insert(el, 0, tr);
        changed = true;
    }
    for c in d.nodes[el].children.clone() {
        if has_text(d.nodes[c].tail.as_deref()) {
            let t = pytext::strip(d.nodes[c].tail.as_deref().unwrap()).to_string();
            let (tr, _) = row_with(d, Some(t));
            d.nodes[c].tail = None;
            let i = d.index(el, c) + 1;
            d.insert(el, i, tr);
            changed = true;
        }
    }
    changed
}

/// Make a table valid HTML: known children only, loose content kept in rows, sections in the required order.
fn fix_table(d: &mut Doc, el: usize) -> bool {
    let mut changed = wrap_loose_text(d, el);
    for c in d.nodes[el].children.clone() {
        if d.is_element(c)
            && !tag_is(
                d,
                c,
                &["caption", "colgroup", "thead", "tbody", "tfoot", "tr"],
            )
        {
            let (tr, td) = row_with(d, None);
            d.replace(el, c, tr);
            d.append(td, c);
            changed = true;
        }
    }
    let kids = element_kids(d, el);
    if !kids
        .iter()
        .any(|&c| tag_is(d, c, &["tr", "tbody", "thead", "tfoot"]))
    {
        d.set_name(el, "div");
        return true;
    }
    let of = |d: &Doc, t: &str| {
        kids.iter()
            .copied()
            .filter(|&c| tag(d, c).as_deref() == Some(t))
            .collect::<Vec<_>>()
    };
    let (caption, cols, heads, feet) = (
        of(d, "caption"),
        of(d, "colgroup"),
        of(d, "thead"),
        of(d, "tfoot"),
    );
    for &extra in caption.iter().skip(1) {
        d.set_name(extra, "tbody");
        let (inner, td) = row_with(d, None);
        d.nodes[td].text = d.nodes[extra].text.take();
        for g in d.nodes[extra].children.clone() {
            d.append(td, g);
        }
        d.append(extra, inner);
    }
    let extras: Vec<usize> = heads
        .iter()
        .skip(1)
        .chain(feet.iter().skip(1))
        .copied()
        .collect();
    for &x in &extras {
        d.set_name(x, "tbody");
    }
    let mut body_parts: Vec<usize> = kids
        .iter()
        .copied()
        .filter(|&c| {
            tag_is(d, c, &["tbody", "tr"])
                || extras.contains(&c)
                || caption.iter().skip(1).any(|&x| x == c)
        })
        .collect();
    if body_parts.iter().any(|&c| tag_is(d, c, &["tbody"]))
        && body_parts.iter().any(|&c| tag_is(d, c, &["tr"]))
    {
        let (mut grouped, mut run) = (vec![], None);
        for c in body_parts {
            if tag_is(d, c, &["tr"]) {
                let r = *run.get_or_insert_with(|| {
                    let r = d.new_element("tbody");
                    grouped.push(r);
                    r
                });
                d.append(r, c);
            } else {
                run = None;
                grouped.push(c);
            }
        }
        body_parts = grouped;
    }
    let mut order: Vec<usize> = caption.iter().take(1).copied().collect();
    order.extend(cols);
    order.extend(heads.iter().take(1));
    order.extend(body_parts);
    order.extend(feet.iter().take(1));
    if order != element_kids(d, el) {
        for c in element_kids(d, el) {
            d.remove(c);
        }
        for c in order {
            d.append(el, c);
        }
        changed = true;
    }
    changed
}

fn wrap_children(d: &mut Doc, el: usize, keep: &[&str], wrapper: &str) -> bool {
    let mut changed = false;
    for c in d.nodes[el].children.clone() {
        if d.is_element(c) && !tag_is(d, c, keep) {
            let w = d.new_element(wrapper);
            d.replace(el, c, w);
            d.append(w, c);
            changed = true;
        }
    }
    if has_text(d.nodes[el].text.as_deref()) {
        let w = d.new_element(wrapper);
        d.nodes[w].text = d.nodes[el].text.take();
        d.insert(el, 0, w);
        changed = true;
    }
    for c in d.nodes[el].children.clone() {
        if has_text(d.nodes[c].tail.as_deref()) {
            let w = d.new_element(wrapper);
            d.nodes[w].text = d.nodes[c].tail.take();
            let i = d.index(el, c) + 1;
            d.insert(el, i, w);
            changed = true;
        }
    }
    changed
}

fn fix_structure(d: &mut Doc, body: usize) {
    const PHRASE_HOLDERS: &[&str] = &["p", "h1", "h2", "h3", "h4", "h5", "h6", "dt"];
    const LISTS: &[&str] = &["ul", "ol"];
    let (mut changed, mut rounds) = (true, 0);
    while changed && rounds < 8 {
        changed = false;
        rounds += 1;
        for el in d.iter(body) {
            if d.parent(el).is_none() && el != body {
                continue; // detached earlier in this round
            }
            let t = tag(d, el).unwrap_or_default();
            let kids = element_kids(d, el);
            let kidtags: HashSet<String> = kids.iter().filter_map(|&c| tag(d, c)).collect();
            let has_block = kidtags.iter().any(|k| is_in(k, BLOCK));
            // an empty block inside phrasing content is only a line break: keep the parent inline
            if (is_in(&t, INLINE) || is_in(&t, PHRASE_HOLDERS)) && has_block {
                let mut emptied = false;
                for &c in &kids {
                    let ct = tag(d, c).unwrap_or_default();
                    if is_in(&ct, BLOCK)
                        && ct != "br"
                        && d.nodes[c].children.is_empty()
                        && !has_text(d.nodes[c].text.as_deref())
                    {
                        let br = d.new_element("br");
                        d.nodes[br].tail = d.nodes[c].tail.clone();
                        d.replace(el, c, br);
                        emptied = true;
                    }
                }
                if emptied {
                    changed = true;
                    continue;
                }
            }
            // inline element containing block content -> make it a div (a may stay transparent only in flow parents)
            if is_in(&t, INLINE) && !["a", "img", "br"].contains(&t.as_str()) && has_block {
                d.set_name(el, "div");
                changed = true;
                continue;
            }
            if t == "a" && has_block {
                let par = d.parent(el);
                if par.is_some()
                    && (is_in(&tag_of(d, par), INLINE)
                        || is_in(
                            &tag_of(d, par),
                            &["p", "h1", "h2", "h3", "h4", "h5", "h6", "dt", "pre"],
                        ))
                {
                    unwrap(d, el);
                    changed = true;
                    continue;
                }
            }
            // paragraphs / headings may hold only phrasing content
            if is_in(&t, &["p", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "dt"])
                && kidtags.iter().any(|k| is_in(k, BLOCK) && k != "br")
            {
                d.set_name(el, "div");
                changed = true;
                continue;
            }
            // lists: only li children; stray text/elements get wrapped
            if is_in(&t, LISTS) {
                if wrap_children(d, el, &["li"], "li") {
                    changed = true;
                }
                if d.nodes[el].children.is_empty() {
                    let li = d.new_element("li");
                    d.nodes[li].text = Some(String::new());
                    d.append(el, li);
                }
            }
            if t == "li" && !is_in(&tag_of(d, d.parent(el)), LISTS) {
                d.set_name(el, "div");
                changed = true;
            }
            if t == "dl" {
                if wrap_children(d, el, &["dt", "dd", "div"], "dd") {
                    changed = true;
                }
                let tags: Vec<String> = element_kids(d, el)
                    .iter()
                    .filter_map(|&c| tag(d, c))
                    .collect();
                if tags.is_empty()
                    || tags[0] == "dd"
                    || tags.last().unwrap() == "dt"
                    || !(tags.contains(&"dt".into()) && tags.contains(&"dd".into()))
                {
                    d.set_name(el, "div");
                    for c in d.nodes[el].children.clone() {
                        if tag_is(d, c, &["dt", "dd"]) {
                            d.set_name(c, "div");
                        }
                    }
                    changed = true;
                }
            }
            if is_in(&t, &["dt", "dd"]) && tag_of(d, d.parent(el)) != "dl" {
                d.set_name(el, "div");
                changed = true;
            }
            if t == "table" && fix_table(d, el) {
                changed = true;
            }
            if is_in(&t, &["thead", "tbody", "tfoot"]) {
                for c in d.nodes[el].children.clone() {
                    if d.is_element(c) && !tag_is(d, c, &["tr"]) {
                        let (tr, td) = row_with(d, None);
                        d.replace(el, c, tr);
                        d.append(td, c);
                        changed = true;
                    }
                }
                if wrap_loose_text(d, el) {
                    changed = true;
                }
                if d.nodes[el].children.is_empty() {
                    d.remove(el);
                    changed = true;
                }
            }
            if t == "tr" {
                for c in d.nodes[el].children.clone() {
                    if d.is_element(c) && !tag_is(d, c, &["td", "th"]) {
                        let td = d.new_element("td");
                        d.replace(el, c, td);
                        d.append(td, c);
                        changed = true;
                    }
                }
                if has_text(d.nodes[el].text.as_deref()) {
                    let td = d.new_element("td");
                    d.nodes[td].text = d.nodes[el].text.take();
                    d.insert(el, 0, td);
                    changed = true;
                }
                if !element_kids(d, el)
                    .iter()
                    .any(|&c| tag_is(d, c, &["td", "th"]))
                {
                    let td = d.new_element("td");
                    d.append(el, td);
                    changed = true;
                }
                if !is_in(
                    &tag_of(d, d.parent(el)),
                    &["table", "thead", "tbody", "tfoot"],
                ) {
                    d.set_name(el, "div");
                    for c in d.nodes[el].children.clone() {
                        if tag_is(d, c, &["td", "th"]) {
                            d.set_name(c, "div");
                        }
                    }
                    changed = true;
                }
            }
            if is_in(&t, &["td", "th"]) && tag_of(d, d.parent(el)) != "tr" {
                d.set_name(el, "div");
                changed = true;
            }
            if is_in(
                &t,
                &["caption", "colgroup", "col", "thead", "tbody", "tfoot"],
            ) && !is_in(&tag_of(d, d.parent(el)), &["table", "colgroup"])
            {
                d.set_name(el, "div");
                changed = true;
            }
            if t == "hr"
                && (!d.nodes[el].children.is_empty() || has_text(d.nodes[el].text.as_deref()))
            {
                d.set_name(el, "div");
                changed = true;
            }
        }
    }
}

fn norm_ws(s: &str) -> String {
    pytext::strip(&sub(&WS, s, " ")).to_string()
}

/// TOC entries (depth, label, target doc, fragment) from the source nav or NCX
fn source_toc(
    data: &HashMap<String, Vec<u8>>,
    manifest: &[ManifestItem],
    names: &[String],
    opf: &str,
    docs: &HashMap<String, DocEntry>,
) -> Vec<(usize, String, String, String)> {
    let mut toc = vec![];
    let nav_item = manifest
        .iter()
        .map(|(_, v)| v)
        .find(|v| v.2.split_whitespace().any(|x| x == "nav"));
    if let Some((Some(np), _, _)) = nav_item
        && let Some(raw) = data.get(np)
    {
        let nd = crate::html::parse(&decode_ignore(raw));
        let all: Vec<usize> = nd
            .iter(nd.root)
            .into_iter()
            .filter(|&e| nd.is_element(e) && nd.name(e) == "nav")
            .collect();
        let tocs: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&n| {
                nd.attrs(n)
                    .iter()
                    .any(|(k, v)| k.ends_with("type") && v.contains("toc"))
            })
            .collect();
        let navs = if tocs.is_empty() { all } else { tocs };
        if let Some(&nav) = navs.first() {
            for a in nd.iter(nav) {
                if !(nd.is_element(a) && nd.name(a) == "a") {
                    continue;
                }
                let (tp, frag) = resolve(dirname(np), nd.attr(a, "href").unwrap_or(""));
                let lbl = norm_ws(&nd.itertext(a));
                if let Some(tp) = tp.filter(|t| docs.contains_key(t))
                    && !lbl.is_empty()
                {
                    let mut depth = -1i64;
                    let mut cur = nd.parent(a);
                    while let Some(c) = cur {
                        if tag(&nd, c).as_deref() == Some("ol") {
                            depth += 1;
                        }
                        cur = nd.parent(c);
                    }
                    toc.push((depth.max(0) as usize, lbl, tp, frag));
                }
            }
        }
    }
    if toc.is_empty() {
        let ncx_id = group1(&SPINE_TOC, opf);
        let ncxp = match ncx_id.and_then(|i| {
            manifest
                .iter()
                .find(|(k, _)| *k == i)
                .map(|(_, v)| v.0.clone())
        }) {
            Some(p) => p,
            None => names.iter().find(|n| n.ends_with(".ncx")).cloned(),
        };
        if let Some(ncxp) = ncxp
            && let Some(raw) = data.get(&ncxp)
            && let Ok(nx) = xml::parse_recover(raw)
        {
            fn walk(
                nx: &Doc,
                node: usize,
                depth: usize,
                ncxp: &str,
                docs: &HashMap<String, DocEntry>,
                toc: &mut Vec<(usize, String, String, String)>,
            ) {
                for &np in &nx.nodes[node].children {
                    if !nx.is_element(np) || !nx.name(np).ends_with("navPoint") {
                        continue;
                    }
                    let lbl: Vec<String> = nx.nodes[np]
                        .children
                        .iter()
                        .filter(|&&t| nx.is_element(t) && nx.name(t).ends_with("navLabel"))
                        .map(|&t| nx.itertext(t))
                        .collect();
                    let lbl = pytext::strip(&lbl.join(" ")).to_string();
                    let src = nx.nodes[np]
                        .children
                        .iter()
                        .find(|&&c| nx.is_element(c) && nx.name(c).ends_with("content"))
                        .and_then(|&c| nx.attr(c, "src"));
                    if let Some(src) = src {
                        let (tp, frag) = resolve(dirname(ncxp), src);
                        if let Some(tp) = tp.filter(|t| docs.contains_key(t))
                            && !lbl.is_empty()
                        {
                            toc.push((depth, sub(&WS, &lbl, " "), tp, frag));
                        }
                    }
                    walk(nx, np, depth + 1, ncxp, docs, toc);
                }
            }
            if let Some(navmap) = nx
                .iter(nx.root)
                .into_iter()
                .find(|&c| nx.is_element(c) && nx.name(c).ends_with("navMap"))
            {
                walk(&nx, navmap, 0, &ncxp, docs, &mut toc);
            }
        }
    }
    toc
}

/// RFC 4122 version 5 UUID in the URL namespace (`uuid.uuid5(uuid.NAMESPACE_URL, name)`)
fn uuid5_url(name: &str) -> String {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, name.as_bytes()).to_string()
}

fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil from days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// Rebuild SRC into a strictly valid EPUB 3 at DST; returns the stats as Python's `json.dumps` prints them.
pub fn rebuild(src: &str, dst: &str, meta: Option<&Value>) -> Res<String> {
    let mget = |k: &str| meta.and_then(|m| m.get(k));
    let mstr = |k: &str| {
        mget(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let mut z = Zip::open(src)?;
    let names: Vec<String> = z
        .namelist()
        .into_iter()
        .filter(|n| !n.ends_with('/'))
        .collect();
    let mut data: HashMap<String, Vec<u8>> = HashMap::new();
    for n in &names {
        if !data.contains_key(n) {
            let b = z.read(n)?;
            data.insert(n.clone(), b);
        }
    }

    // ---------- locate OPF, spine, TOC
    let cont = data
        .get("META-INF/container.xml")
        .map_or(String::new(), |b| decode_ignore(b));
    let opf_path = match group1(&FULLPATH, &cont).filter(|p| data.contains_key(p)) {
        Some(p) => p,
        None => names
            .iter()
            .find(|n| n.to_lowercase().ends_with(".opf"))
            .cloned()
            .ok_or("StopIteration: no OPF")?,
    };
    let base = dirname(&opf_path).to_string();
    let opf = decode_ignore(&data[&opf_path]);
    let title = mstr("title").unwrap_or_else(|| match group1(&DC_TITLE, &opf) {
        Some(t) => pytext::strip(&unescape(&sub(&TAGS, &t, ""))).to_string(),
        None => {
            let b = basename(src);
            b.rfind('.')
                .filter(|&i| i > 0)
                .map_or(b, |i| &b[..i])
                .to_string()
        }
    });
    let authors: Vec<String> = match mget("authors")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    {
        Some(a) => a
            .iter()
            .map(|x| x.as_str().unwrap_or("").to_string())
            .collect(),
        None => {
            let v: Vec<String> = DC_CREATOR
                .captures_iter(opf.as_str())
                .flatten()
                .map(|c| pytext::strip(&unescape(&sub(&TAGS, &c[1], ""))).to_string())
                .collect();
            if v.is_empty() {
                vec!["Unknown".into()]
            } else {
                v
            }
        }
    };
    let language = mstr("language").unwrap_or_else(|| match group1(&DC_LANG, &opf) {
        Some(l) => pytext::strip(&l).split('-').next().unwrap().to_string(),
        None => "en".into(),
    });
    let meta = Meta {
        title,
        authors,
        language,
        uuid: mstr("uuid"),
        cover: mstr("cover"),
    };

    // manifest: id -> (path, media type, properties), in first-insertion order
    let mut manifest: Vec<ManifestItem> = vec![];
    for it in ITEM.find_iter(&opf).flatten() {
        let mut a: Vec<(String, String)> = vec![];
        for c in ATTR.captures_iter(it.as_str()).flatten() {
            let (k, v) = (c[1].to_string(), c[2].to_string());
            match a.iter_mut().find(|x| x.0 == k) {
                Some(x) => x.1 = v,
                None => a.push((k, v)),
            }
        }
        let g = |k: &str| a.iter().find(|x| x.0 == k).map(|x| x.1.clone());
        if let (Some(href), Some(id)) = (g("href"), g("id")) {
            let v = (
                resolve(&base, &href).0,
                g("media-type").unwrap_or_default(),
                g("properties").unwrap_or_default(),
            );
            match manifest.iter_mut().find(|x| x.0 == id) {
                Some(x) => x.1 = v,
                None => manifest.push((id, v)),
            }
        }
    }
    let mut spine: Vec<String> = vec![];
    for c in ITEMREF.captures_iter(opf.as_str()).flatten() {
        if let Some((_, (Some(p), _, _))) = manifest.iter().find(|x| x.0 == c[1])
            && data.contains_key(p)
            && !spine.contains(p)
        {
            spine.push(p.clone());
        }
    }
    if spine.is_empty() {
        spine = names
            .iter()
            .filter(|n| found(&HTML_NAME, n))
            .cloned()
            .collect();
        spine.sort();
        spine.dedup();
    }
    let mut encrypted = HashSet::new();
    if let Some(e) = data.get("META-INF/encryption.xml") {
        for c in ENC_URI.captures_iter(decode_ignore(e).as_str()).flatten() {
            encrypted.insert(normpath(&pyre::unquote(&c[1])));
        }
    }
    let mut assets = Assets {
        data: &data,
        encrypted,
        renames: HashMap::new(),
        counter: [0; 4],
        images: vec![],
        fonts: vec![],
        css_out: vec![],
    };
    for p in &spine {
        assets.newname(p, 0, ".xhtml");
    }

    // ---------- XHTML sanitiser
    let mut docs: HashMap<String, DocEntry> = HashMap::new();
    for p in &spine {
        let mut e = parse_doc(&data[p], p);
        replace_svgs(&mut e.tree, e.body);
        sanitise_elements(&mut e.tree, e.body);
        sanitise_attributes(&mut e.tree, e.body);
        docs.insert(p.clone(), e);
    }

    // ---------- ids (valid NCName, unique per file) and link targets
    let mut idmap: HashMap<(String, String), String> = HashMap::new();
    for p in &spine {
        let e = docs.get_mut(p).unwrap();
        let mut seen: HashSet<String> = HashSet::new();
        for el in e.tree.iter(e.body) {
            let Some(v) = e.tree.attr(el, "id").map(str::to_string) else {
                continue;
            };
            let mut nid = sub(&ID_BAD, &v, "_");
            if !found(&ID_START, &nid) {
                nid = format!("id_{nid}");
            }
            let (base_id, mut k) = (nid.clone(), 2);
            while seen.contains(&nid) {
                nid = format!("{base_id}_{k}");
                k += 1;
            }
            seen.insert(nid.clone());
            idmap.entry((p.clone(), v)).or_insert_with(|| nid.clone());
            e.tree.set_attr(el, "id", &nid);
        }
    }
    let doc_keys: HashSet<String> = docs.keys().cloned().collect();
    for p in &spine {
        let pdir = dirname(p).to_string();
        let mydir = dirname(&assets.renames[p]).to_string();
        let mut e = docs.remove(p).unwrap();
        let (d, body) = (&mut e.tree, e.body);
        for el in d.iter(body) {
            let t = tag(d, el).unwrap_or_default();
            if t == "a"
                && let Some(href) = d.attr(el, "href").map(|h| pytext::strip(h).to_string())
            {
                if found(&EXTERNAL, &href) {
                    match external_href(&href) {
                        Some(h) => d.set_attr(el, "href", &h),
                        None => d.del_attr(el, "href"),
                    }
                    continue;
                }
                let (tp, frag) = match href.strip_prefix('#') {
                    Some(f) => (Some(p.clone()), f.to_string()),
                    None => resolve(&pdir, &href),
                };
                let Some(tp) = tp.filter(|t| doc_keys.contains(t)) else {
                    d.del_attr(el, "href");
                    continue;
                };
                let frag = pyre::unquote(&frag);
                let nf = if frag.is_empty() {
                    None
                } else {
                    idmap.get(&(tp.clone(), frag))
                };
                let rel = pyre::relpath(&assets.renames[&tp], &mydir);
                d.set_attr(
                    el,
                    "href",
                    &(rel + &nf.map_or(String::new(), |n| format!("#{n}"))),
                );
            } else if t == "img" {
                let src = d.attr(el, "src").unwrap_or("").to_string();
                let ip = if found(&SCHEME, &src) {
                    None
                } else {
                    resolve(&pdir, &src).0
                };
                match ip.and_then(|ip| assets.take_image(&ip)) {
                    Some(nn) => d.set_attr(el, "src", &pyre::relpath(&nn, &mydir)),
                    None => drop_keep_tail(d, el),
                }
            }
        }
        // nested links: unwrap inner <a>
        for a in d.iter(body) {
            if !(d.is_element(a) && d.name(a) == "a") {
                continue;
            }
            let mut anc = d.parent(a);
            while let Some(x) = anc.filter(|&x| x != body) {
                if tag(d, x).as_deref() == Some("a") {
                    unwrap(d, a);
                    break;
                }
                anc = d.parent(x);
            }
        }
        docs.insert(p.clone(), e);
    }

    // ---------- structural validity fixes
    for p in &spine {
        let e = docs.get_mut(p).unwrap();
        fix_structure(&mut e.tree, e.body);
    }
    for p in &spine {
        let e = docs.get_mut(p).unwrap();
        let d = &mut e.tree;
        for el in d.iter(e.body) {
            if d.is_element(el)
                && d.attr(el, "value").is_some()
                && (tag(d, el).as_deref() != Some("li") || tag_of(d, d.parent(el)) != "ol")
            {
                d.del_attr(el, "value");
            }
        }
    }

    // ---------- final id inventory; strip fragments that point nowhere
    let mut docids: HashMap<String, HashSet<String>> = HashMap::new();
    let mut idorder: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for p in &spine {
        let e = &docs[p];
        let order: Vec<String> = e
            .tree
            .iter(e.body)
            .into_iter()
            .filter(|&x| e.tree.is_element(x))
            .filter_map(|x| {
                e.tree
                    .attr(x, "id")
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            })
            .collect();
        idorder.insert(
            p.clone(),
            order
                .iter()
                .enumerate()
                .map(|(i, v)| (v.clone(), i))
                .collect(),
        );
        docids.insert(p.clone(), order.into_iter().collect());
    }
    let back: HashMap<String, String> = spine
        .iter()
        .map(|p| (assets.renames[p].clone(), p.clone()))
        .collect();
    for p in &spine {
        let ndir = dirname(&assets.renames[p]).to_string();
        let own = basename(&assets.renames[p]).to_string();
        let e = docs.get_mut(p).unwrap();
        let d = &mut e.tree;
        for a in d.iter(e.body) {
            if !(d.is_element(a) && d.name(a) == "a") {
                continue;
            }
            let Some(h) = d
                .attr(a, "href")
                .filter(|h| !h.is_empty() && !found(&SCHEME, h))
                .map(str::to_string)
            else {
                continue;
            };
            let (path, frag) = h.split_once('#').unwrap_or((&h, ""));
            let tgt = if path.is_empty() {
                Some(p.clone())
            } else {
                back.get(&normpath(&pjoin(&ndir, path))).cloned()
            };
            let Some(tgt) = tgt else {
                d.del_attr(a, "href");
                continue;
            };
            if !frag.is_empty() && !docids[&tgt].contains(frag) {
                let v = if path.is_empty() {
                    own.clone()
                } else {
                    path.to_string()
                };
                d.set_attr(a, "href", &v);
            }
        }
    }

    // ---------- write
    let mut out: Vec<(String, Vec<u8>)> = vec![(
        "META-INF/container.xml".into(),
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>".to_vec(),
    )];
    let lang = if meta.language.is_empty() {
        "en".to_string()
    } else {
        meta.language.clone()
    };
    let (mut items, mut spine_ids) = (vec![], vec![]);

    let mut toc = source_toc(&data, &manifest, &names, &opf, &docs);
    if toc.is_empty() {
        for p in &spine {
            let e = &docs[p];
            let h = e
                .tree
                .iter(e.body)
                .into_iter()
                .find(|&x| tag_is(&e.tree, x, &["h1", "h2", "h3"]))
                .map_or(String::new(), |x| norm_ws(&e.tree.itertext(x)));
            let l = if h.is_empty() { e.title.clone() } else { h };
            if !l.is_empty() {
                toc.push((0, l.chars().take(120).collect(), p.clone(), String::new()));
            }
        }
    }
    if toc.is_empty() {
        toc = vec![(
            0,
            meta.title.clone(),
            spine.first().cloned().ok_or("IndexError: empty spine")?,
            String::new(),
        )];
    }

    // stylesheets
    for p in &spine {
        for c in docs[p].css.clone().into_iter().flatten() {
            assets.take_css(&c);
        }
    }

    let mut cover: Option<Vec<u8>> = None;
    if let Some(cp) = &meta.cover
        && let Ok(raw) = std::fs::read(cp)
        && (!raw.starts_with(b"\xff\xd8\xff") || jpeg_complete(&raw))
        && let Ok(im) = image::load_from_memory(&raw)
    {
        cover = Some(if raw.starts_with(b"\xff\xd8\xff") {
            raw
        } else {
            let mut buf = std::io::Cursor::new(Vec::new());
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90)
                .encode_image(&image::DynamicImage::ImageRgb8(im.to_rgb8()))?;
            buf.into_inner()
        });
    }

    let xml_head = |lang: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"{XHTML}\" xmlns:epub=\"{EPUBNS}\" lang=\"{lang}\" xml:lang=\"{lang}\">"
        )
    };
    for (i, p) in spine.iter().enumerate() {
        let nn = assets.renames[p].clone();
        let ndir = dirname(&nn).to_string();
        let (title, css_links, inline) = {
            let e = &docs[p];
            (
                if e.title.is_empty() {
                    meta.title.clone()
                } else {
                    e.title.clone()
                },
                e.css.clone(),
                e.inline_css.clone(),
            )
        };
        let mut head = vec![
            "<meta charset=\"utf-8\"/>".to_string(),
            format!("<title>{}</title>", escape(&title, true)),
        ];
        for c in css_links.into_iter().flatten() {
            if let Some((_, n, _)) = assets.css_out.iter().find(|x| x.0 == c) {
                head.push(format!(
                    "<link rel=\"stylesheet\" type=\"text/css\" href=\"{}\"/>",
                    pyre::relpath(n, &ndir)
                ));
            }
        }
        if !pytext::strip(&inline).is_empty() {
            let st = assets.clean_css(&inline, dirname(p), &ndir);
            if !pytext::strip(&st).is_empty() {
                head.push(format!("<style>{}</style>", escape(&st, false)));
            }
        }
        let e = docs.get_mut(p).unwrap();
        e.tree.set_name(e.body, "body");
        let bx = sub(&CTRL, &e.tree.subtree_string(e.body), "");
        let doc = format!(
            "{}<head>{}</head>{bx}</html>",
            xml_head(&lang),
            head.concat()
        );
        xml::parse_default(doc.as_bytes()).map_err(|er| format!("{nn}: {er}"))?;
        out.push((format!("OEBPS/{nn}"), doc.into_bytes()));
        items.push(format!(
            "<item id=\"x{i:04}\" href=\"{nn}\" media-type=\"application/xhtml+xml\"/>"
        ));
        spine_ids.push(format!("x{i:04}"));
    }
    for (k, (_, nn, css)) in assets.css_out.iter().enumerate() {
        let body = css
            .clone()
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "/* empty */".into());
        out.push((format!("OEBPS/{nn}"), body.into_bytes()));
        items.push(format!(
            "<item id=\"c{k:04}\" href=\"{nn}\" media-type=\"text/css\"/>"
        ));
    }
    for (k, (_, nn, mt, raw)) in assets.images.iter().enumerate() {
        out.push((format!("OEBPS/{nn}"), raw.clone()));
        items.push(format!(
            "<item id=\"i{k:04}\" href=\"{nn}\" media-type=\"{mt}\"/>"
        ));
    }
    for (k, (_, nn, mt, raw)) in assets.fonts.iter().enumerate() {
        out.push((format!("OEBPS/{nn}"), raw.clone()));
        items.push(format!(
            "<item id=\"f{k:04}\" href=\"{nn}\" media-type=\"{mt}\"/>"
        ));
    }
    let tt = escape(&meta.title, true);
    if let Some(c) = &cover {
        out.push(("OEBPS/images/cover.jpg".into(), c.clone()));
        items.push("<item id=\"cover-image\" href=\"images/cover.jpg\" media-type=\"image/jpeg\" properties=\"cover-image\"/>".into());
        out.push((
            "OEBPS/text/cover.xhtml".into(),
            format!("{}<head><meta charset=\"utf-8\"/><title>{tt}</title><style>body{{margin:0;text-align:center}}img{{max-width:100%;max-height:100%}}</style></head><body><div><img src=\"../images/cover.jpg\" alt=\"{tt}\"/></div></body></html>", xml_head(&lang)).into_bytes(),
        ));
        items.push(
            "<item id=\"cover\" href=\"text/cover.xhtml\" media-type=\"application/xhtml+xml\"/>"
                .into(),
        );
    }

    // nav + ncx
    let toc_nf = |tp: &str, frag: &str| -> Option<String> {
        if frag.is_empty() {
            None
        } else {
            idmap.get(&(tp.to_string(), pyre::unquote(frag))).cloned()
        }
    };
    let toc_href = |tp: &str, frag: &str| {
        let nf = toc_nf(tp, frag).filter(|n| docids.get(tp).is_some_and(|s| s.contains(n)));
        pyre::relpath(&assets.renames[tp], "") + &nf.map_or(String::new(), |n| format!("#{n}"))
    };
    // reading order of TOC entries must follow the spine
    let tockey = |e: &(usize, String, String, String)| {
        let nf = toc_nf(&e.2, &e.3);
        let pos = nf
            .and_then(|n| idorder.get(&e.2).and_then(|m| m.get(&n).copied()))
            .map_or(-1, |x| x as i64);
        (spine.iter().position(|s| *s == e.2).unwrap(), pos)
    };
    let keys: Vec<(usize, i64)> = toc.iter().map(tockey).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    if keys != sorted {
        let mut t: Vec<_> = toc.clone();
        t.sort_by_key(tockey);
        toc = t.into_iter().map(|(_, l, tp, f)| (0, l, tp, f)).collect();
    }
    // drop duplicate entries (same label, same target)
    let mut seen = HashSet::new();
    toc.retain(|e| seen.insert((e.1.clone(), toc_href(&e.2, &e.3))));

    // nested ol from flat (depth) list
    let mut nav = vec!["<ol>".to_string()];
    let (mut depth, mut first) = (0usize, true);
    for (dpt, lbl, tp, frag) in &toc {
        let dpt = if first { 0 } else { (*dpt).min(depth + 1) };
        if first {
            nav.push("<li>".into());
        } else if dpt > depth {
            nav.push("<ol><li>".into());
        } else {
            nav.push("</li>".into());
            for _ in 0..depth - dpt {
                nav.push("</ol></li>".into());
            }
            nav.push("<li>".into());
        }
        nav.push(format!(
            "<a href=\"{}\">{}</a>",
            escape(&toc_href(tp, frag), true),
            escape(lbl, true)
        ));
        depth = dpt;
        first = false;
    }
    nav.push("</li>".into());
    for _ in 0..depth {
        nav.push("</ol></li>".into());
    }
    nav.push("</ol>".into());
    let navdoc = format!(
        "{}<head><meta charset=\"utf-8\"/><title>{tt}</title></head><body><nav epub:type=\"toc\" id=\"toc\"><h1>{tt}</h1>{}</nav></body></html>",
        xml_head(&lang),
        nav.concat()
    );
    xml::parse_default(navdoc.as_bytes())?;
    out.push(("OEBPS/nav.xhtml".into(), navdoc.into_bytes()));
    items.push("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>".into());

    let uid = format!(
        "urn:uuid:{}",
        meta.uuid.clone().unwrap_or_else(|| uuid5_url(src))
    );
    let (mut nps, mut po): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for (k, (_, lbl, tp, frag)) in toc.iter().enumerate() {
        let tgt = toc_href(tp, frag);
        if !po.contains(&tgt) {
            po.push(tgt.clone());
        }
        let order = po.iter().position(|x| *x == tgt).unwrap() + 1;
        nps.push(format!(
            "<navPoint id=\"np{}\" playOrder=\"{order}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/></navPoint>",
            k + 1,
            escape(lbl, true),
            escape(&tgt, true)
        ));
    }
    let ncx = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><head><meta name=\"dtb:uid\" content=\"{uid}\"/><meta name=\"dtb:depth\" content=\"1\"/><meta name=\"dtb:totalPageCount\" content=\"0\"/><meta name=\"dtb:maxPageNumber\" content=\"0\"/></head><docTitle><text>{tt}</text></docTitle><navMap>{}</navMap></ncx>",
        nps.concat()
    );
    out.push(("OEBPS/toc.ncx".into(), ncx.into_bytes()));
    items
        .push("<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>".into());

    let creators: String = meta
        .authors
        .iter()
        .enumerate()
        .map(|(k, a)| format!("<dc:creator id=\"cr{k}\">{}</dc:creator>", escape(a, true)))
        .collect();
    let opf_out = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uid\" xml:lang=\"{lang}\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"uid\">{uid}</dc:identifier><dc:title>{tt}</dc:title>{creators}<dc:language>{lang}</dc:language><meta property=\"dcterms:modified\">{}</meta>{}</metadata><manifest>{}</manifest><spine toc=\"ncx\">{}{}</spine></package>",
        utc_now(),
        if cover.is_some() {
            "<meta name=\"cover\" content=\"cover-image\"/>"
        } else {
            ""
        },
        items.concat(),
        if cover.is_some() {
            "<itemref idref=\"cover\" linear=\"yes\"/>"
        } else {
            ""
        },
        spine_ids
            .iter()
            .map(|i| format!("<itemref idref=\"{i}\"/>"))
            .collect::<String>()
    );
    out.push(("OEBPS/content.opf".into(), opf_out.into_bytes()));
    write_epub(dst, &out)?;
    Ok(format!(
        "{{\"docs\": {}, \"images\": {}, \"css\": {}, \"fonts\": {}, \"toc\": {}}}",
        spine.len(),
        assets.images.len(),
        assets.css_out.len(),
        assets.fonts.len(),
        toc.len()
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn render_svg_scales_to_1200_on_white() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <rect x="100" y="0" width="100" height="100" fill="#ff0000"/>
            <image href="/etc/hosts" width="10" height="10"/>
            <text x="10" y="50" font-size="20">Hi</text></svg>"##;
        let png = super::render_svg(svg).unwrap();
        let im = image::load_from_memory(&png).unwrap().to_rgb8();
        assert_eq!(im.dimensions(), (1200, 600));
        assert_eq!(im.get_pixel(1100, 300).0, [255, 0, 0]);
        assert_eq!(im.get_pixel(5, 5).0, [255, 255, 255]);
    }
}
