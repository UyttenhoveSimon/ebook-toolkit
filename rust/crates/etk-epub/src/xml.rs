//! A small XML tree with lxml's data model (element `text` and `tail`) and lxml/libxml2 serialisation, so the
//! port of code written against `lxml.etree` writes byte-identical files.
//!
//! Parsing follows `etree.fromstring(raw, etree.XMLParser(huge_tree=True, resolve_entities=False))`:
//! line ends normalised, CDATA folded into text, character and predefined entity references resolved, other
//! entity references kept as nodes when the document has a DOCTYPE (an error otherwise), attribute values
//! whitespace-normalised. Serialisation follows `etree.tostring(root, xml_declaration=True, encoding="utf-8")`:
//! the root element only (no DOCTYPE, no nodes outside the root), namespace declarations before attributes.

use std::fmt;

#[derive(Debug)]
pub struct XmlError(pub String);

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for XmlError {}

fn err<T>(m: impl Into<String>) -> Result<T, XmlError> {
    Err(XmlError(m.into()))
}

#[derive(Debug, Clone)]
pub enum Kind {
    /// qualified name as written (prefix:local), namespace declarations, other attributes (both in order)
    Element {
        name: String,
        ns: Vec<(String, String)>,
        attrs: Vec<(String, String)>,
    },
    Comment(String),
    Pi(String, String),
    /// an unresolved entity reference (name without & and ;)
    Entity(String),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub kind: Kind,
    pub text: Option<String>,
    pub tail: Option<String>,
    pub children: Vec<usize>,
    pub parent: Option<usize>,
}

/// Which text slot of a node: lxml's `.text` or `.tail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Text,
    Tail,
}

#[derive(Debug, Clone)]
pub struct Doc {
    pub nodes: Vec<Node>,
    pub root: usize,
    /// the DOCTYPE names XHTML 1.0: libxml2 then serialises in its XHTML compatibility mode
    pub xhtml: bool,
}

const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
/// `xhtmlIsEmpty`: elements libxml2 writes as `<br />` in XHTML mode
const XHTML_VOID: &[&str] = &[
    "area", "base", "basefont", "br", "col", "frame", "hr", "img", "input", "isindex", "link",
    "meta", "param",
];
const XHTML_BOOL: &[&str] = &[
    "checked", "compact", "declare", "defer", "disabled", "ismap", "multiple", "nohref",
    "noresize", "noshade", "nowrap", "readonly", "selected",
];
const XHTML_NAME_ID: &[&str] = &[
    "a", "p", "div", "img", "map", "applet", "form", "frame", "iframe",
];

/// `xmlIsXHTML(systemID, publicID)`
fn is_xhtml_doctype(public: Option<&str>, system: Option<&str>) -> bool {
    matches!(
        system,
        Some(
            "http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd"
                | "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd"
                | "http://www.w3.org/TR/xhtml1/DTD/xhtml1-frameset.dtd"
        )
    ) || matches!(
        public,
        Some(
            "-//W3C//DTD XHTML 1.0 Strict//EN"
                | "-//W3C//DTD XHTML 1.0 Transitional//EN"
                | "-//W3C//DTD XHTML 1.0 Frameset//EN"
        )
    )
}

impl Doc {
    // ---- tree access (lxml equivalents) ----

    pub fn is_element(&self, id: usize) -> bool {
        matches!(self.nodes[id].kind, Kind::Element { .. })
    }

    /// `etree.QName(el).localname` (elements only; "" for other nodes)
    pub fn localname(&self, id: usize) -> &str {
        match &self.nodes[id].kind {
            Kind::Element { name, .. } => name.rsplit_once(':').map_or(name.as_str(), |(_, l)| l),
            _ => "",
        }
    }

    pub fn set_localname(&mut self, id: usize, local: &str) {
        if let Kind::Element { name, .. } = &mut self.nodes[id].kind {
            *name = match name.split_once(':') {
                Some((p, _)) => format!("{p}:{local}"),
                None => local.to_string(),
            };
        }
    }

    pub fn get(&self, id: usize, s: Slot) -> Option<&str> {
        match s {
            Slot::Text => self.nodes[id].text.as_deref(),
            Slot::Tail => self.nodes[id].tail.as_deref(),
        }
    }

    pub fn set(&mut self, id: usize, s: Slot, v: Option<String>) {
        match s {
            Slot::Text => self.nodes[id].text = v,
            Slot::Tail => self.nodes[id].tail = v,
        }
    }

    /// `el.iter()`: the node and its descendants in document order (comments etc. included).
    pub fn iter(&self, id: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.nodes[n].children.iter().rev());
        }
        out
    }

    /// `"".join(el.itertext())`: element texts (entity references as `&name;`) and all tails below el.
    pub fn itertext(&self, id: usize) -> String {
        let mut s = String::new();
        self.itertext_into(id, &mut s);
        s
    }

    fn itertext_into(&self, id: usize, s: &mut String) {
        match &self.nodes[id].kind {
            Kind::Element { .. } => {
                if let Some(t) = &self.nodes[id].text {
                    s.push_str(t);
                }
                for &c in &self.nodes[id].children {
                    self.itertext_into(c, s);
                    if let Some(t) = &self.nodes[c].tail {
                        s.push_str(t);
                    }
                }
            }
            Kind::Entity(n) => {
                s.push('&');
                s.push_str(n);
                s.push(';');
            }
            _ => {}
        }
    }

    pub fn parent(&self, id: usize) -> Option<usize> {
        self.nodes[id].parent
    }

    /// `el.getprevious()`
    pub fn previous(&self, id: usize) -> Option<usize> {
        let p = self.nodes[id].parent?;
        let sib = &self.nodes[p].children;
        let i = sib.iter().position(|&c| c == id)?;
        (i > 0).then(|| sib[i - 1])
    }

    /// `parent.remove(el)`: el leaves the tree together with its tail.
    pub fn remove(&mut self, id: usize) {
        if let Some(p) = self.nodes[id].parent.take() {
            self.nodes[p].children.retain(|&c| c != id);
        }
    }

    /// `parent.append(el)`: moves el (with its tail) to the end of parent.
    pub fn append(&mut self, parent: usize, id: usize) {
        self.remove(id);
        self.nodes[id].parent = Some(parent);
        self.nodes[parent].children.push(id);
    }

    /// Namespace URI of an element (None: no namespace), from the declarations in scope.
    pub fn namespace(&self, id: usize) -> Option<&str> {
        let Kind::Element { name, .. } = &self.nodes[id].kind else {
            return None;
        };
        let key = match name.split_once(':') {
            Some((p, _)) => format!("xmlns:{p}"),
            None => "xmlns".to_string(),
        };
        let mut cur = Some(id);
        while let Some(n) = cur {
            if let Kind::Element { ns, .. } = &self.nodes[n].kind
                && let Some((_, uri)) = ns.iter().find(|(k, _)| *k == key)
            {
                return (!uri.is_empty()).then_some(uri.as_str());
            }
            cur = self.nodes[n].parent;
        }
        None
    }

    // ---- editing (lxml equivalents) ----

    /// `etree.Element(name)`: a new detached element
    pub fn new_element(&mut self, name: &str) -> usize {
        self.nodes.push(Node {
            kind: Kind::Element {
                name: name.to_string(),
                ns: vec![],
                attrs: vec![],
            },
            text: None,
            tail: None,
            children: vec![],
            parent: None,
        });
        self.nodes.len() - 1
    }

    /// qualified element name
    pub fn name(&self, id: usize) -> &str {
        match &self.nodes[id].kind {
            Kind::Element { name, .. } => name,
            _ => "",
        }
    }

    /// `el.tag = name`
    pub fn set_name(&mut self, id: usize, new: &str) {
        if let Kind::Element { name, .. } = &mut self.nodes[id].kind {
            *name = new.to_string();
        }
    }

    pub fn attrs(&self, id: usize) -> &[(String, String)] {
        match &self.nodes[id].kind {
            Kind::Element { attrs, .. } => attrs,
            _ => &[],
        }
    }

    pub fn ns_decls(&self, id: usize) -> &[(String, String)] {
        match &self.nodes[id].kind {
            Kind::Element { ns, .. } => ns,
            _ => &[],
        }
    }

    pub fn ns_decls_mut(&mut self, id: usize) -> Option<&mut Vec<(String, String)>> {
        match &mut self.nodes[id].kind {
            Kind::Element { ns, .. } => Some(ns),
            _ => None,
        }
    }

    /// `el.get(k)`
    pub fn attr(&self, id: usize, k: &str) -> Option<&str> {
        self.attrs(id)
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }

    /// `el.set(k, v)`: in place if present, else appended
    pub fn set_attr(&mut self, id: usize, k: &str, v: &str) {
        if let Kind::Element { attrs, .. } = &mut self.nodes[id].kind {
            match attrs.iter_mut().find(|(n, _)| n == k) {
                Some(a) => a.1 = v.to_string(),
                None => attrs.push((k.to_string(), v.to_string())),
            }
        }
    }

    /// `del el.attrib[k]`
    pub fn del_attr(&mut self, id: usize, k: &str) {
        if let Kind::Element { attrs, .. } = &mut self.nodes[id].kind {
            attrs.retain(|(n, _)| n != k);
        }
    }

    /// `parent.index(child)`
    pub fn index(&self, parent: usize, child: usize) -> usize {
        self.nodes[parent]
            .children
            .iter()
            .position(|&c| c == child)
            .unwrap()
    }

    /// `parent.insert(i, el)`: moves el (with its tail) to position i of parent
    pub fn insert(&mut self, parent: usize, i: usize, id: usize) {
        self.remove(id);
        self.nodes[id].parent = Some(parent);
        let i = i.min(self.nodes[parent].children.len());
        self.nodes[parent].children.insert(i, id);
    }

    /// `parent.replace(old, new)`: new (with its tail) takes old's place; old leaves with its tail
    pub fn replace(&mut self, parent: usize, old: usize, new: usize) {
        self.remove(new);
        let i = self.index(parent, old);
        self.nodes[parent].children[i] = new;
        self.nodes[old].parent = None;
        self.nodes[new].parent = Some(parent);
    }

    /// `etree.tostring(el, method="xml", encoding="unicode")` of a sub-element: the namespace declarations
    /// of its ancestors are copied onto it (lxml's `_copyParentNamespaces`); its tail follows (`with_tail=True`)
    pub fn subtree_string(&self, id: usize) -> String {
        let mut d = self.clone();
        let mut extra: Vec<(String, String)> = vec![];
        let mut cur = d.nodes[id].parent;
        while let Some(p) = cur {
            for (k, v) in d.ns_decls(p) {
                let own = d
                    .ns_decls(id)
                    .iter()
                    .chain(extra.iter())
                    .any(|(x, _)| x == k);
                if !own {
                    extra.push((k.clone(), v.clone()));
                }
            }
            cur = d.nodes[p].parent;
        }
        if let Some(ns) = d.ns_decls_mut(id) {
            ns.extend(extra);
        }
        let mut s = String::new();
        d.write(id, &mut s);
        if let Some(t) = &d.nodes[id].tail {
            escape_text(t, &mut s);
        }
        s
    }

    /// `etree.tostring(root, xml_declaration=True, encoding="utf-8")`
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut s = String::from("<?xml version='1.0' encoding='utf-8'?>\n");
        self.write(self.root, &mut s);
        s.into_bytes()
    }

    fn write(&self, id: usize, s: &mut String) {
        let n = &self.nodes[id];
        match &n.kind {
            Kind::Element { name, ns, attrs } if self.xhtml => {
                self.write_xhtml(id, name, ns, attrs, s)
            }
            Kind::Element { name, ns, attrs } => {
                s.push('<');
                s.push_str(name);
                for (k, v) in ns.iter().chain(attrs) {
                    write_attr(k, v, s);
                }
                if n.text.is_none() && n.children.is_empty() {
                    s.push_str("/>");
                } else {
                    s.push('>');
                    if let Some(t) = &n.text {
                        escape_text(t, s);
                    }
                    for &c in &n.children {
                        self.write(c, s);
                        if let Some(t) = &self.nodes[c].tail {
                            escape_text(t, s);
                        }
                    }
                    s.push_str("</");
                    s.push_str(name);
                    s.push('>');
                }
            }
            Kind::Comment(c) => {
                s.push_str("<!--");
                s.push_str(c);
                s.push_str("-->");
            }
            Kind::Pi(t, d) => {
                s.push_str("<?");
                s.push_str(t);
                if !d.is_empty() {
                    s.push(' ');
                    s.push_str(d);
                }
                s.push_str("?>");
            }
            Kind::Entity(e) => {
                s.push('&');
                s.push_str(e);
                s.push(';');
            }
        }
    }
}

impl Doc {
    /// libxml2's `xhtmlNodeDumpOutput` for one element (XHTML 1.0 DOCTYPE).
    fn write_xhtml(
        &self,
        id: usize,
        name: &str,
        ns: &[(String, String)],
        attrs: &[(String, String)],
        s: &mut String,
    ) {
        let n = &self.nodes[id];
        let uri = self.namespace(id);
        let local = self.localname(id);
        let prefixed = name.contains(':');
        let html_ns = uri.is_none() || uri == Some(XHTML_NS);
        // a <head> directly under <html> gets a Content-Type <meta> unless it has one
        let parent_is_html = n
            .parent
            .is_some_and(|p| self.is_element(p) && self.localname(p) == "html");
        let addmeta = local == "head"
            && html_ns
            && parent_is_html
            && !n.children.iter().any(|&c| {
                self.is_element(c)
                    && self.localname(c) == "meta"
                    && matches!(&self.nodes[c].kind, Kind::Element { attrs, .. }
                        if attrs.iter().any(|(k, v)| k == "http-equiv" && v.eq_ignore_ascii_case("Content-Type")))
            });
        s.push('<');
        s.push_str(name);
        for (k, v) in ns {
            write_attr(k, v, s);
        }
        if local == "html" && uri.is_none() && ns.is_empty() {
            s.push_str(" xmlns=\"http://www.w3.org/1999/xhtml\"");
        }
        let (mut lang, mut xml_lang, mut nm, mut has_id) = (None, None, None, false);
        for (k, v) in attrs {
            match k.as_str() {
                "id" => has_id = true,
                "name" => nm = Some(v),
                "lang" => lang = Some(v),
                "xml:lang" => xml_lang = Some(v),
                _ => {}
            }
            if v.is_empty() && XHTML_BOOL.contains(&k.as_str()) {
                write_attr(k, k, s);
            } else {
                write_attr(k, v, s);
            }
        }
        if let (Some(v), false) = (nm, has_id)
            && XHTML_NAME_ID.contains(&local)
        {
            write_attr("id", v, s);
        }
        match (lang, xml_lang) {
            (Some(v), None) => write_attr("xml:lang", v, s),
            (None, Some(v)) => write_attr("lang", v, s),
            _ => {}
        }
        const META: &str =
            "<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" />";
        if n.text.is_none() && n.children.is_empty() {
            if !prefixed && html_ns && XHTML_VOID.contains(&local) && !addmeta {
                s.push_str(" />");
            } else {
                s.push('>');
                if addmeta {
                    s.push_str(META);
                }
                s.push_str("</");
                s.push_str(name);
                s.push('>');
            }
            return;
        }
        s.push('>');
        if addmeta {
            s.push_str(META);
        }
        if let Some(t) = &n.text {
            escape_text(t, s);
        }
        for &c in &n.children {
            self.write(c, s);
            if let Some(t) = &self.nodes[c].tail {
                escape_text(t, s);
            }
        }
        s.push_str("</");
        s.push_str(name);
        s.push('>');
    }
}

fn write_attr(k: &str, v: &str, s: &mut String) {
    s.push(' ');
    s.push_str(k);
    s.push_str("=\"");
    escape_attr(v, s);
    s.push('"');
}

pub(crate) fn escape_text(t: &str, s: &mut String) {
    for c in t.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '\r' => s.push_str("&#13;"),
            _ => s.push(c),
        }
    }
}

pub(crate) fn escape_attr(t: &str, s: &mut String) {
    for c in t.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            '\n' => s.push_str("&#10;"),
            '\r' => s.push_str("&#13;"),
            '\t' => s.push_str("&#9;"),
            _ => s.push(c),
        }
    }
}

// ---- parsing ----

/// Decode the raw bytes as libxml2 would: BOM, else the XML declaration's encoding, else UTF-8.
fn decode(raw: &[u8]) -> Result<String, XmlError> {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(raw) {
        let (s, bad) = enc.decode_without_bom_handling(&raw[bom..]);
        return if bad {
            err("bad encoding")
        } else {
            Ok(s.into_owned())
        };
    }
    let head = String::from_utf8_lossy(&raw[..raw.len().min(200)]).to_string();
    let enc = head
        .strip_prefix("<?xml")
        .and_then(|h| h.split("?>").next())
        .and_then(|d| d.split("encoding").nth(1))
        .and_then(|e| e.split(['"', '\'']).nth(1))
        .map(str::to_string);
    let enc = match enc {
        Some(e) => encoding_rs::Encoding::for_label(e.as_bytes())
            .ok_or_else(|| XmlError(format!("unknown encoding {e}")))?,
        None => encoding_rs::UTF_8,
    };
    let (s, bad) = enc.decode_without_bom_handling(raw);
    if bad {
        err("bad encoding")
    } else {
        Ok(s.into_owned())
    }
}

struct P<'a> {
    s: &'a str,
    i: usize,
    doctype: bool,
    /// lxml's default parser (resolve_entities=True): an undeclared entity is an error even with a DOCTYPE
    strict: bool,
    /// `XMLParser(recover=True)`: undeclared namespace prefixes are kept as plain names
    recover: bool,
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(c, '_' | ':' | '-' | '.' | '\u{b7}')
        || ('\u{300}'..='\u{36f}').contains(&c)
}

impl<'a> P<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }
    fn eat(&mut self, lit: &str) -> bool {
        if self.rest().starts_with(lit) {
            self.i += lit.len();
            true
        } else {
            false
        }
    }
    fn skip_ws(&mut self) {
        let r = self.rest();
        self.i += r.len() - r.trim_start_matches([' ', '\t', '\n', '\r']).len();
    }
    fn until(&mut self, end: &str) -> Result<&'a str, XmlError> {
        let r = self.rest();
        let k = r
            .find(end)
            .ok_or_else(|| XmlError(format!("unterminated, expected {end}")))?;
        self.i += k + end.len();
        Ok(&r[..k])
    }
    fn name(&mut self) -> Result<&'a str, XmlError> {
        let r = self.rest();
        let n = r.find(|c: char| !is_name_char(c)).unwrap_or(r.len());
        if n == 0 || r.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.') {
            return err("bad name");
        }
        self.i += n;
        Ok(&r[..n])
    }

    /// `&...;` after the `&`: resolved text, or Err(name) for an entity kept as a node
    fn reference(&mut self) -> Result<Result<char, String>, XmlError> {
        let r = self.rest();
        let k = r
            .find(';')
            .ok_or_else(|| XmlError("bad reference".into()))?;
        let body = &r[..k];
        self.i += k + 1;
        if let Some(num) = body.strip_prefix('#') {
            let v = match num.strip_prefix('x') {
                Some(h) => u32::from_str_radix(h, 16),
                None => num.parse::<u32>(),
            }
            .map_err(|_| XmlError("bad char ref".into()))?;
            let c = char::from_u32(v).ok_or_else(|| XmlError("bad char ref".into()))?;
            if v == 0 {
                return err("bad char ref");
            }
            return Ok(Ok(c));
        }
        Ok(match body {
            "amp" => Ok('&'),
            "lt" => Ok('<'),
            "gt" => Ok('>'),
            "quot" => Ok('"'),
            "apos" => Ok('\''),
            n if self.doctype && !self.strict && !n.is_empty() && n.chars().all(is_name_char) => {
                Err(n.to_string())
            }
            n => return err(format!("Entity '{n}' not defined")),
        })
    }

    fn attr_value(&mut self) -> Result<String, XmlError> {
        let q = self
            .rest()
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')
            .ok_or_else(|| XmlError("quote".into()))?;
        self.i += 1;
        let mut v = String::new();
        loop {
            let c = self
                .rest()
                .chars()
                .next()
                .ok_or_else(|| XmlError("unterminated attribute".into()))?;
            self.i += c.len_utf8();
            match c {
                c if c == q => break,
                '<' => return err("< in attribute"),
                '&' => {
                    // an entity libxml2 cannot resolve (resolve_entities=False) disappears from the value
                    if let Ok(c) = self.reference()? {
                        v.push(c)
                    }
                }
                '\t' | '\n' | '\r' => v.push(' '),
                c => v.push(c),
            }
        }
        Ok(v)
    }
}

/// Append text to the right slot: the element's text before its first child, else the last child's tail.
fn add_text(nodes: &mut [Node], el: usize, t: &str) {
    if t.is_empty() {
        return;
    }
    let slot = match nodes[el].children.last() {
        Some(&c) => &mut nodes[c].tail,
        None => &mut nodes[el].text,
    };
    slot.get_or_insert_with(String::new).push_str(t);
}

/// `etree.fromstring(raw, etree.XMLParser(huge_tree=True, resolve_entities=False))`
pub fn parse(raw: &[u8]) -> Result<Doc, XmlError> {
    parse_with(raw, false, false)
}

/// `etree.fromstring(raw, etree.XMLParser(recover=True))`, as far as the library needs: undeclared namespace
/// prefixes are tolerated (other malformations still fail)
pub fn parse_recover(raw: &[u8]) -> Result<Doc, XmlError> {
    parse_with(raw, false, true)
}

/// `etree.fromstring(raw)` with lxml's default parser: undeclared entities are errors. Entities declared in an
/// internal DTD subset (lxml would substitute them; none in the library) are errors too.
pub fn parse_default(raw: &[u8]) -> Result<Doc, XmlError> {
    parse_with(raw, true, false)
}

fn parse_with(raw: &[u8], strict: bool, recover: bool) -> Result<Doc, XmlError> {
    let text = decode(raw)?.replace("\r\n", "\n").replace('\r', "\n");
    let mut p = P {
        s: &text,
        i: 0,
        doctype: false,
        strict,
        recover,
    };
    let mut nodes: Vec<Node> = Vec::new();
    let mut xhtml = false;
    // prolog
    if p.rest().starts_with("<?xml") && p.rest()[5..].starts_with([' ', '\t', '\n', '?']) {
        p.until("?>")?;
    }
    loop {
        p.skip_ws();
        if p.eat("<!--") {
            p.until("-->")?;
        } else if p.rest().starts_with("<!DOCTYPE") {
            p.doctype = true;
            let head = &p.rest()[..p.rest().find(['[', '>']).unwrap_or(p.rest().len())];
            let quoted: Vec<&str> = head.split(['"', '\'']).skip(1).step_by(2).collect();
            let (public, system) = if head.contains("PUBLIC") {
                (quoted.first().copied(), quoted.get(1).copied())
            } else if head.contains("SYSTEM") {
                (None, quoted.first().copied())
            } else {
                (None, None)
            };
            xhtml = is_xhtml_doctype(public, system);
            // DOCTYPE with an optional internal subset
            let r = p.rest();
            let end = match (r.find('['), r.find('>')) {
                (Some(b), Some(g)) if b < g => r[b..]
                    .find("]")
                    .and_then(|e| r[b + e..].find('>').map(|g2| b + e + g2)),
                (_, g) => g,
            }
            .ok_or_else(|| XmlError("bad doctype".into()))?;
            p.i += end + 1;
        } else if p.eat("<?") {
            p.until("?>")?;
        } else {
            break;
        }
    }
    if !p.rest().starts_with('<') {
        return err("Start tag expected");
    }
    let mut stack: Vec<usize> = Vec::new();
    let mut root = None;
    while p.i < p.s.len() {
        if stack.is_empty() && root.is_some() {
            // after the root: comments, PIs and whitespace only
            p.skip_ws();
            if p.eat("<!--") {
                p.until("-->")?;
                continue;
            }
            if p.eat("<?") {
                p.until("?>")?;
                continue;
            }
            if p.i < p.s.len() {
                return err("Extra content at the end of the document");
            }
            break;
        }
        let r = p.rest();
        if let Some(rest) = r.strip_prefix('<') {
            if rest.starts_with('/') {
                p.i += 2;
                let name = p.name()?;
                p.skip_ws();
                if !p.eat(">") {
                    return err("bad end tag");
                }
                let open = stack
                    .pop()
                    .ok_or_else(|| XmlError("unexpected end tag".into()))?;
                match &nodes[open].kind {
                    Kind::Element { name: n, .. } if n == name => {}
                    _ => return err(format!("Opening and ending tag mismatch: {name}")),
                }
            } else if rest.starts_with("!--") {
                p.i += 4;
                let c = p.until("-->")?.to_string();
                let parent = *stack.last().unwrap();
                nodes.push(Node {
                    kind: Kind::Comment(c),
                    text: None,
                    tail: None,
                    children: vec![],
                    parent: Some(parent),
                });
                let id = nodes.len() - 1;
                nodes[parent].children.push(id);
            } else if rest.starts_with("![CDATA[") {
                p.i += 9;
                let c = p.until("]]>")?;
                add_text(&mut nodes, *stack.last().unwrap(), c);
            } else if rest.starts_with('?') {
                p.i += 2;
                let body = p.until("?>")?;
                let (t, d) = body.split_once([' ', '\t', '\n']).unwrap_or((body, ""));
                let parent = *stack.last().unwrap();
                let pi = Kind::Pi(
                    t.to_string(),
                    d.trim_start_matches([' ', '\t', '\n']).to_string(),
                );
                nodes.push(Node {
                    kind: pi,
                    text: None,
                    tail: None,
                    children: vec![],
                    parent: Some(parent),
                });
                let id = nodes.len() - 1;
                nodes[parent].children.push(id);
            } else {
                p.i += 1;
                let name = p.name()?.to_string();
                let (mut ns, mut attrs) = (Vec::new(), Vec::new());
                loop {
                    let before = p.i;
                    p.skip_ws();
                    if p.eat("/>") || p.rest().starts_with('>') {
                        break;
                    }
                    if p.i == before {
                        return err("attributes construct error");
                    }
                    let k = p.name()?.to_string();
                    p.skip_ws();
                    if !p.eat("=") {
                        return err("Specification mandates value for attribute");
                    }
                    p.skip_ws();
                    let v = p.attr_value()?;
                    if k == "xmlns:xml" {
                        continue; // the built-in xml namespace: libxml2 drops its declaration
                    }
                    let target: &mut Vec<(String, String)> =
                        if k == "xmlns" || k.starts_with("xmlns:") {
                            &mut ns
                        } else {
                            &mut attrs
                        };
                    if target.iter().any(|(a, _)| *a == k) {
                        return err(format!("Attribute {k} redefined"));
                    }
                    target.push((k, v));
                }
                let empty = p.s[..p.i].ends_with("/>");
                if !empty {
                    p.i += 1; // '>'
                }
                let parent = stack.last().copied();
                // every prefix used (element and attributes) must be declared here or on an ancestor
                for q in std::iter::once(&name).chain(attrs.iter().map(|(k, _)| k)) {
                    if let Some((pfx, _)) = q.split_once(':')
                        && pfx != "xml"
                    {
                        let key = format!("xmlns:{pfx}");
                        let mut cur = parent;
                        let mut found = ns.iter().any(|(k, _)| *k == key);
                        while let (false, Some(n)) = (found, cur) {
                            found = matches!(&nodes[n].kind, Kind::Element { ns, .. } if ns.iter().any(|(k, _)| *k == key));
                            cur = nodes[n].parent;
                        }
                        if !found && !p.recover {
                            return err(format!("Namespace prefix {pfx} is not defined"));
                        }
                    }
                }
                nodes.push(Node {
                    kind: Kind::Element { name, ns, attrs },
                    text: None,
                    tail: None,
                    children: vec![],
                    parent,
                });
                let id = nodes.len() - 1;
                match parent {
                    Some(par) => nodes[par].children.push(id),
                    None => root = Some(id),
                }
                if !empty {
                    stack.push(id);
                }
            }
        } else if r.starts_with('&') {
            p.i += 1;
            let el = *stack.last().unwrap();
            match p.reference()? {
                Ok(c) => add_text(&mut nodes, el, c.encode_utf8(&mut [0; 4])),
                Err(n) => {
                    nodes.push(Node {
                        kind: Kind::Entity(n),
                        text: None,
                        tail: None,
                        children: vec![],
                        parent: Some(el),
                    });
                    let id = nodes.len() - 1;
                    nodes[el].children.push(id);
                }
            }
        } else {
            let k = r.find(['<', '&']).unwrap_or(r.len());
            if stack.is_empty() {
                return err("text outside the root");
            }
            add_text(&mut nodes, *stack.last().unwrap(), &r[..k]);
            p.i += k;
        }
    }
    if !stack.is_empty() {
        return err("Premature end of data");
    }
    let root = root.ok_or_else(|| XmlError("no root".into()))?;
    Ok(Doc { nodes, root, xhtml })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(s: &str) -> String {
        String::from_utf8(parse(s.as_bytes()).unwrap().to_bytes()).unwrap()
    }

    // expected outputs produced by lxml (etree.fromstring / etree.tostring)
    #[test]
    fn serialises_like_lxml() {
        assert_eq!(
            rt(
                "<a lang=\"en\" xmlns=\"http://www.w3.org/1999/xhtml\" x=\"1&#10;2\tz\n w\"><p>x&amp;y&lt;&gt;&#13;\"'</p><br/><!-- c --><?pi d?><![CDATA[<z>]]></a>"
            ),
            "<?xml version='1.0' encoding='utf-8'?>\n<a xmlns=\"http://www.w3.org/1999/xhtml\" lang=\"en\" x=\"1&#10;2 z  w\"><p>x&amp;y&lt;&gt;&#13;\"'</p><br/><!-- c --><?pi d?>&lt;z&gt;</a>"
        );
        assert_eq!(
            rt("<a>\r\nx\ry</a>"),
            "<?xml version='1.0' encoding='utf-8'?>\n<a>\nx\ny</a>"
        );
        assert_eq!(
            rt("<a xmlns:e=\"urn:e\"><e:b e:x=\"1\">t</e:b></a>"),
            "<?xml version='1.0' encoding='utf-8'?>\n<a xmlns:e=\"urn:e\"><e:b e:x=\"1\">t</e:b></a>"
        );
    }

    #[test]
    fn doctype_entities_kept_and_counted_as_text() {
        let s = "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.1//EN\" \"x.dtd\"><!--pre--><a>x&nbsp;y<!--c-->z<?p q?>w<b>q</b>t</a>";
        let d = parse(s.as_bytes()).unwrap();
        assert_eq!(d.itertext(d.root), "x&nbsp;yzwqt");
        assert_eq!(
            String::from_utf8(d.to_bytes()).unwrap(),
            "<?xml version='1.0' encoding='utf-8'?>\n<a>x&nbsp;y<!--c-->z<?p q?>w<b>q</b>t</a>"
        );
        assert!(parse(b"<a>x&nbsp;y</a>").is_err());
    }

    #[test]
    fn empty_text_keeps_an_end_tag() {
        let mut d = parse(b"<a><p>x</p></a>").unwrap();
        let p = d.nodes[d.root].children[0];
        d.set(p, Slot::Text, Some(String::new()));
        assert_eq!(
            String::from_utf8(d.to_bytes()).unwrap(),
            "<?xml version='1.0' encoding='utf-8'?>\n<a><p></p></a>"
        );
    }

    #[test]
    fn xhtml_compatibility_mode() {
        let d = "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">";
        let x = "xmlns=\"http://www.w3.org/1999/xhtml\"";
        let rt2 = |b: &str| {
            rt(&format!("{d}{b}"))
                .split_once('\n')
                .unwrap()
                .1
                .to_string()
        };
        // expected outputs produced by lxml 6.2.1 / libxml2 2.14.6
        assert_eq!(
            rt2(&format!(
                "<html {x}><head><title>t</title></head><body><p/><br/><img src=\"x\"/><hr></hr><div></div></body></html>"
            )),
            format!(
                "<html {x}><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" /><title>t</title></head><body><p></p><br /><img src=\"x\" /><hr /><div></div></body></html>"
            )
        );
        assert_eq!(
            rt2(&format!(
                "<html {x}><head><meta http-equiv=\"content-type\" content=\"x\"/></head><body/></html>"
            )),
            format!(
                "<html {x}><head><meta http-equiv=\"content-type\" content=\"x\" /></head><body></body></html>"
            )
        );
        assert_eq!(
            rt2(&format!(
                "<html {x} xml:lang=\"fr\"><body lang=\"en\"><a name=\"n\">x</a><p name=\"q\" id=\"z\">y</p><span name=\"s\">z</span><input checked=\"\" disabled=\"disabled\"/></body></html>"
            )),
            format!(
                "<html {x} xml:lang=\"fr\" lang=\"fr\"><body lang=\"en\" xml:lang=\"en\"><a name=\"n\" id=\"n\">x</a><p name=\"q\" id=\"z\">y</p><span name=\"s\">z</span><input checked=\"checked\" disabled=\"disabled\" /></body></html>"
            )
        );
        assert_eq!(
            rt2(&format!(
                "<html {x}><body><svg xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg><e:br xmlns:e=\"http://www.w3.org/1999/xhtml\"/></body></html>"
            )),
            format!(
                "<html {x}><body><svg xmlns=\"http://www.w3.org/2000/svg\"><rect></rect></svg><e:br xmlns:e=\"http://www.w3.org/1999/xhtml\"></e:br></body></html>"
            )
        );
        assert_eq!(
            rt2("<html><head></head><body><br/><p/></body></html>"),
            format!(
                "<html {x}><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" /></head><body><br /><p></p></body></html>"
            )
        );
        assert_eq!(
            rt2(&format!("<div {x}><head/></div>")),
            format!("<div {x}><head></head></div>")
        );
    }

    #[test]
    fn latin1_declaration() {
        let raw = b"<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><a>\xe9</a>";
        assert_eq!(
            parse(raw).unwrap().to_bytes(),
            "<?xml version='1.0' encoding='utf-8'?>\n<a>\u{e9}</a>".as_bytes()
        );
    }
}
