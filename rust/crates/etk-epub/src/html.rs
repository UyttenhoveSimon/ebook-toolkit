//! HTML parsing into the lxml-like tree, standing in for `html5lib.parse(s, treebuilder="lxml",
//! namespaceHTMLElements=False)`: html5ever implements the same WHATWG algorithm. As html5lib's lxml tree
//! builder does, names that are not valid XML get their bad characters spelled `U%05X` (so `xml:lang` on an
//! HTML element becomes `xmlU0003Alang`); foreign attributes keep their prefix (`xlink:href`).
use crate::xml::{Doc, Kind, Node};
use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};

fn ncname_char(c: char, first: bool) -> bool {
    c.is_alphabetic()
        || c == '_'
        || (!first && (c.is_numeric() || c == '-' || c == '.' || c == '\u{b7}'))
}

/// html5lib's `InfosetFilter.toXmlName`
fn to_xml_name(n: &str) -> String {
    let mut out = String::new();
    for (i, c) in n.chars().enumerate() {
        if ncname_char(c, i == 0) {
            out.push(c);
        } else {
            out.push_str(&format!("U{:05X}", c as u32));
        }
    }
    out
}

fn push(doc: &mut Doc, kind: Kind, parent: Option<usize>) -> usize {
    doc.nodes.push(Node {
        kind,
        text: None,
        tail: None,
        children: vec![],
        parent,
    });
    let id = doc.nodes.len() - 1;
    if let Some(p) = parent {
        doc.nodes[p].children.push(id);
    }
    id
}

fn add_text(doc: &mut Doc, parent: usize, t: &str) {
    let target = doc.nodes[parent].children.last().copied();
    let slot = match target {
        Some(c) => &mut doc.nodes[c].tail,
        None => &mut doc.nodes[parent].text,
    };
    slot.get_or_insert_with(String::new).push_str(t);
}

fn build(doc: &mut Doc, h: &Handle, parent: usize) {
    match &h.data {
        NodeData::Element { name, attrs, .. } => {
            let html = name.ns == html5ever::ns!(html);
            let attrs = attrs
                .borrow()
                .iter()
                .map(|a| {
                    let k = match &a.name.prefix {
                        Some(p) if !html => format!("{p}:{}", a.name.local),
                        _ => to_xml_name(&a.name.local),
                    };
                    (k, a.value.to_string())
                })
                .collect();
            let id = push(
                doc,
                Kind::Element {
                    name: to_xml_name(&name.local),
                    ns: vec![],
                    attrs,
                },
                Some(parent),
            );
            for c in h.children.borrow().iter() {
                build(doc, c, id);
            }
        }
        NodeData::Text { contents } => add_text(doc, parent, &contents.borrow()),
        NodeData::Comment { contents } => {
            push(doc, Kind::Comment(contents.to_string()), Some(parent));
        }
        _ => {}
    }
}

/// Parse HTML; the root is the `html` element.
pub fn parse(s: &str) -> Doc {
    let dom = html5ever::parse_document(RcDom::default(), Default::default()).one(s);
    let mut doc = Doc {
        nodes: vec![],
        root: 0,
        xhtml: false,
    };
    let root = dom
        .document
        .children
        .borrow()
        .iter()
        .find(|c| matches!(c.data, NodeData::Element { .. }))
        .cloned();
    let r = push(
        &mut doc,
        Kind::Element {
            name: "html".into(),
            ns: vec![],
            attrs: vec![],
        },
        None,
    );
    if let Some(root) = root {
        if let NodeData::Element { attrs, .. } = &root.data
            && let Kind::Element { attrs: a, .. } = &mut doc.nodes[r].kind
        {
            *a = attrs
                .borrow()
                .iter()
                .map(|x| (to_xml_name(&x.name.local), x.value.to_string()))
                .collect();
        }
        for c in root.children.borrow().iter() {
            build(&mut doc, c, r);
        }
    }
    doc
}
