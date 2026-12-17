//! Structural EPUB repair without touching the prose (port of `epub/fix.py`).
//! - mimetype first, stored, exact content
//! - XHTML that is not well-formed: named entities -> numeric, then HTML-parse and re-serialise as XHTML
//! - images whose bytes do not match their name/media-type: renamed + media-type corrected, references updated
//! - manifest items whose file is missing: removed
//!
//! The last-resort HTML re-parse uses html5ever (WHATWG HTML) where Python used libxml2's HTML 4 parser: the
//! text is the same, the markup of those (rare) files may differ.
use crate::entities::NAME2CODEPOINT;
use crate::reader::normpath;
use crate::xml::{self, escape_attr, escape_text};
use crate::zipfile::{Zip, decode_ignore, write_epub};
use etk_core::pyre;
use fancy_regex::Regex;
use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::sync::LazyLock;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn rx(p: &str) -> Regex {
    pyre::compile(p).unwrap()
}

static ITEM: LazyLock<Regex> = LazyLock::new(|| rx(r"<item\b[^>]*>"));
static HREF: LazyLock<Regex> = LazyLock::new(|| rx(r#"href="([^"]+)""#));
static MEDIA: LazyLock<Regex> = LazyLock::new(|| rx(r#"media-type="([^"]+)""#));
static FULLPATH: LazyLock<Regex> = LazyLock::new(|| rx(r#"full-path="([^"]+)""#));
static IMG_EXT: LazyLock<Regex> = LazyLock::new(|| rx(r"(?i)\.(png|jpe?g|gif|webp)$"));
static ANY_EXT: LazyLock<Regex> = LazyLock::new(|| rx(r"\.[A-Za-z0-9_]{1,40}$"));
static UNSAFE: LazyLock<Regex> = LazyLock::new(|| rx(r"[^\w/.-]"));
static TEXTUAL: LazyLock<Regex> = LazyLock::new(|| rx(r"\.(x?html?|ncx|css|xml)$"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| rx(r"&([A-Za-z][A-Za-z0-9]*);"));
static BARE_AMP: LazyLock<Regex> =
    LazyLock::new(|| rx(r"&(?![A-Za-z][A-Za-z0-9]*;|#\d+;|#x[0-9A-Fa-f]+;)"));
static XML_DECL: LazyLock<Regex> = LazyLock::new(|| rx(r"<\?xml[^>]*\?>"));
static PREFIXED_TAG: LazyLock<Regex> = LazyLock::new(|| rx(r"</?[a-z]+:[a-z]+\b[^>]*>"));
static HTML_OPEN: LazyLock<Regex> = LazyLock::new(|| rx(r"^<html\b[^>]*>"));

const MAGIC: &[(&[u8], &str, &str)] = &[
    (b"\xff\xd8\xff", "image/jpeg", ".jpg"),
    (b"\x89PNG", "image/png", ".png"),
    (b"GIF8", "image/gif", ".gif"),
    (b"RIFF", "image/webp", ".webp"),
];

fn group1(r: &Regex, s: &str) -> Option<String> {
    r.captures(s).ok().flatten().map(|c| c[1].to_string())
}

fn sub(r: &Regex, s: &str, rep: &str) -> String {
    pyre::replace_with(r, s, |_| rep.to_string()).0
}

fn dirname(p: &str) -> &str {
    p.rfind('/').map_or("", |i| &p[..i])
}

fn basename(p: &str) -> &str {
    p.rfind('/').map_or(p, |i| &p[i + 1..])
}

fn posix_join(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// insertion-ordered map with Python dict semantics for `pop` + re-insert (moves to the end)
struct Files(Vec<(String, Vec<u8>)>);

impl Files {
    fn pos(&self, k: &str) -> Option<usize> {
        self.0.iter().position(|(n, _)| n == k)
    }
    fn get(&self, k: &str) -> Option<&Vec<u8>> {
        self.pos(k).map(|i| &self.0[i].1)
    }
    fn set(&mut self, k: &str, v: Vec<u8>) {
        match self.pos(k) {
            Some(i) => self.0[i].1 = v,
            None => self.0.push((k.to_string(), v)),
        }
    }
    fn pop(&mut self, k: &str) -> Option<Vec<u8>> {
        self.pos(k).map(|i| self.0.remove(i).1)
    }
}

pub fn entities_to_numeric(t: &str) -> String {
    pyre::replace_with(&NAMED, t, |c| {
        let name = &c[1];
        match NAME2CODEPOINT.iter().find(|(n, _)| *n == name) {
            Some((_, cp)) if !matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") => {
                format!("&#{cp};")
            }
            _ => c[0].to_string(),
        }
    })
    .0
}

fn replace_bytes(h: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() {
        return h.to_vec();
    }
    let (mut out, mut i) = (Vec::with_capacity(h.len()), 0);
    while i < h.len() {
        if h[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(h[i]);
            i += 1;
        }
    }
    out
}

/// an HTML element and its content as XML, tags lowercased (`etree.tostring(doc, method="xml")`)
fn html_to_xml(h: &Handle, out: &mut String) {
    match &h.data {
        NodeData::Element { name, attrs, .. } => {
            let tag = name.local.to_lowercase();
            out.push('<');
            out.push_str(&tag);
            for a in attrs.borrow().iter() {
                out.push(' ');
                if let Some(p) = &a.name.prefix {
                    out.push_str(p);
                    out.push(':');
                }
                out.push_str(&a.name.local);
                out.push_str("=\"");
                escape_attr(&a.value, out);
                out.push('"');
            }
            let kids = h.children.borrow();
            if kids.is_empty() {
                out.push_str("/>");
            } else {
                out.push('>');
                for c in kids.iter() {
                    html_to_xml(c, out);
                }
                out.push_str(&format!("</{tag}>"));
            }
        }
        NodeData::Text { contents } => escape_text(&contents.borrow(), out),
        NodeData::Comment { contents } => out.push_str(&format!("<!--{contents}-->")),
        _ => {}
    }
}

fn reparse(t2: &str) -> Res<Vec<u8>> {
    let t3 = sub(&PREFIXED_TAG, &sub(&XML_DECL, t2, ""), " ");
    let dom = html5ever::parse_document(RcDom::default(), Default::default()).one(t3);
    let root = dom
        .document
        .children
        .borrow()
        .iter()
        .find(|c| matches!(c.data, NodeData::Element { .. }))
        .cloned()
        .ok_or("no html element")?;
    let mut out = String::new();
    html_to_xml(&root, &mut out);
    let out = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n{}",
        sub(
            &HTML_OPEN,
            &out,
            "<html xmlns=\"http://www.w3.org/1999/xhtml\">"
        )
    );
    xml::parse_default(out.as_bytes())?; // must now be well-formed
    Ok(out.into_bytes())
}

/// Minimal structural repair of SRC into DST; returns the list of changes.
pub fn fix(src: &str, dst: &str) -> Res<Vec<String>> {
    let mut z = Zip::open(src)?;
    let namelist = z.namelist();
    let mut files = Files(vec![]);
    for n in &namelist {
        if !n.ends_with('/') && files.pos(n).is_none() {
            let b = z.read(n)?;
            files.0.push((n.clone(), b));
        }
    }
    let mut changes = Vec::new();
    let container = decode_ignore(files.get("META-INF/container.xml").map_or(&[][..], |v| v));
    let opf_path = match group1(&FULLPATH, &container) {
        Some(p) => p,
        None => files
            .0
            .iter()
            .map(|(n, _)| n.clone())
            .find(|n| n.ends_with(".opf"))
            .ok_or("no OPF")?,
    };
    let base = dirname(&opf_path).to_string();
    let mut opf = decode_ignore(
        files
            .get(&opf_path)
            .ok_or_else(|| format!("KeyError: {opf_path}"))?,
    );
    let full = |href: &str| {
        normpath(&posix_join(
            &base,
            &pyre::unquote(href.split('#').next().unwrap()),
        ))
    };

    // manifest items
    let items: Vec<String> = ITEM
        .find_iter(&opf)
        .flatten()
        .map(|m| m.as_str().to_string())
        .collect();
    for it in items {
        let Some(href) = group1(&HREF, &it) else {
            continue;
        };
        let mt = group1(&MEDIA, &it);
        let p = full(&href);
        let Some(data) = files.get(&p) else {
            opf = opf.replace(&it, "");
            changes.push(format!("drop-missing:{p}"));
            continue;
        };
        let Some(mt) = mt.filter(|m| m.starts_with("image/") && !m.contains("svg")) else {
            continue;
        };
        let Some(&(_, rtype, rext)) = MAGIC.iter().find(|(sig, _, _)| data.starts_with(sig)) else {
            continue;
        };
        // ".jpg" is tested as ".jp": every JPEG is "renamed" (to the same name, moved last), as in Python
        if rtype == mt && p.to_lowercase().ends_with(&rext.replace("jpg", "jp")) {
            continue;
        }
        let stem = if IMG_EXT.is_match(&p)? {
            sub(&ANY_EXT, &p, "")
        } else {
            p.clone()
        };
        let newp = sub(&UNSAFE, &stem, "_") + rext;
        let newhref = if base.is_empty() {
            newp.clone()
        } else {
            pyre::relpath(&newp, &base)
        };
        let moved = files.pop(&p).unwrap();
        files.set(&newp, moved);
        let new_it = it.replace(&href, &newhref).replace(&mt, rtype);
        opf = opf.replace(&it, &new_it);
        let oldname = basename(&p).to_string();
        let newname = basename(&newp).to_string();
        let mut variants = vec![oldname.clone()];
        let q = pyre::quote(&oldname);
        if q != oldname {
            variants.push(q);
        }
        for (n, t) in files.0.iter_mut() {
            if TEXTUAL.is_match(n)? && *n != opf_path {
                for v in &variants {
                    *t = replace_bytes(t, v.as_bytes(), newname.as_bytes());
                }
            }
        }
        changes.push(format!("image:{oldname}->{newname}"));
    }

    // XHTML well-formedness
    let items: Vec<String> = ITEM
        .find_iter(&opf)
        .flatten()
        .map(|m| m.as_str().to_string())
        .collect();
    for it in items {
        let (Some(href), Some(mt)) = (group1(&HREF, &it), group1(&MEDIA, &it)) else {
            continue;
        };
        if mt != "application/xhtml+xml" {
            continue;
        }
        let p = full(&href);
        let Some(raw) = files.get(&p) else { continue };
        if xml::parse_default(raw).is_ok() {
            continue;
        }
        let t2 = sub(
            &BARE_AMP,
            &entities_to_numeric(&decode_ignore(raw)),
            "&amp;",
        );
        if xml::parse_default(t2.as_bytes()).is_ok() {
            files.set(&p, t2.into_bytes());
            changes.push(format!("entities:{}", basename(&p)));
            continue;
        }
        let out = reparse(&t2)?;
        files.set(&p, out);
        changes.push(format!("reparse:{}", basename(&p)));
    }

    files.set(&opf_path, opf.into_bytes());
    if namelist.first().map(String::as_str) != Some("mimetype")
        || files.get("mimetype").map(Vec::as_slice) != Some(b"application/epub+zip")
    {
        changes.push("mimetype".into());
    }
    files.pop("mimetype");
    write_epub(dst, &files.0)?;
    Ok(changes)
}
