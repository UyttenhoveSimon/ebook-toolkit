//! Apply hand-made text corrections to an EPUB, verifiably. Every correction must apply exactly as expected,
//! otherwise nothing is written and the mismatches are reported; every change is logged.
//!
//! The corrections file is a JSON list. Each entry is one of:
//! - `["block text", "new text"]`: replace a whole block (p, li, h1…) whose whitespace-normalised text is
//!   exactly the first string (it must have no inline markup); `["block text", null]` deletes it;
//! - `{"find": "…", "replace": "…", "count": n}`: text replacement, also across inline markup for space
//!   insertions/deletions and line-break hyphens; `"word": true` matches whole words only;
//! - `{"regex": "…", "replace": "…", "count": n}`: Python-style regex replacement inside text nodes;
//! - `{"retag": "pre", "to": "p", "count": n}`: rename blocks (with `"text"`: only those starting with it);
//! - `{"insert": "text", "before": "start of block", "tag": "h2", "count": n}`: add a block before another;
//! - `{"drop": "sub", "text": "z", "count": n}`: remove inline elements with that tag and text;
//!   `{"drop": "div", "src": "i0026.png", "count": n}` removes the elements showing that image instead;
//! - `{"split": "text", "count": n}`: start a new block (same tag and class) at each occurrence of the text
//!   inside a plain block (no inline markup), e.g. numbered questions read as one paragraph;
//! - `{"join": "start of block", "sep": " ", "count": n}`: merge each block whose letters start with those
//!   of the key into the previous block (a paragraph cut by a page break);
//! - `{"trim": "start of block", "count": n}`: remove the stray dots and spaces before the text of each block
//!   whose letters start with those of the key, even when markup separates them (`. <b>Title</b>`).
//!
//! `count` defaults to 1 and is the exact number of changes expected.
use crate::xml::{self, Doc, Slot};
use crate::zipfile::{Zip, write_epub};
use etk_core::{pyre, pytext};
use fancy_regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

const BLOCKS: &[&str] = &[
    "p",
    "li",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "dd",
    "dt",
    "td",
    "th",
    "blockquote",
    "div",
];
const SKIP: &[&str] = &["pre", "code", "script", "style"];
const K: usize = 4;

static WS: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(&format!("{}+", pytext::S)).unwrap());

#[derive(Debug)]
pub struct CorrectionError(pub String);

impl std::fmt::Display for CorrectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CorrectionError {}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn bad(m: String) -> Box<dyn std::error::Error> {
    Box::new(CorrectionError(m))
}

/// `re.sub(r"\s+", " ", t or "").strip()`
pub fn norm(t: &str) -> String {
    pytext::strip(&WS.replace_all(t, " ")).to_string()
}

/// letters and digits only, lowercased: a join key still matches after spacing or punctuation fixes
fn letters(t: &str) -> String {
    static NON_WORD: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[^\p{L}\p{N}]+").unwrap());
    NON_WORD.replace_all(t, "").to_lowercase()
}

/// what a `trim` entry removes before a block's text: stray dots and spaces
const TRIMMABLE: &str = ". \t\n\r\u{a0}…·";

fn take(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn count_of(c: &Value) -> i64 {
    c.get("count").and_then(Value::as_i64).unwrap_or(1)
}

fn str_of<'a>(c: &'a Value, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or("")
}

struct Find {
    /// the find string (a regex entry without one reports its pattern)
    find: String,
    replace: String,
    count: i64,
    regex: Option<String>,
    word: bool,
    /// set by prepare(): compiled pattern (regex, spaced or word entries) and plain needle
    rx: Option<Regex>,
    needle: Option<String>,
}

impl Find {
    fn is_regex(&self) -> bool {
        self.regex.is_some()
    }
}

/// index where the replacement only inserts one space into the find string (char index)
fn space_insert(f: &str, r: &str) -> Option<usize> {
    let (f, r): (Vec<char>, Vec<char>) = (f.chars().collect(), r.chars().collect());
    if r.len() != f.len() + 1 {
        return None;
    }
    let k = (0..f.len()).find(|&i| f[i] != r[i]).unwrap_or(f.len());
    (r[k] == ' ' && r[..k].iter().chain(&r[k + 1..]).eq(f.iter())).then_some(k)
}

/// index of the space the replacement removes from the find string (char index)
fn space_delete(f: &str, r: &str) -> Option<usize> {
    let (fc, rc): (Vec<char>, Vec<char>) = (f.chars().collect(), r.chars().collect());
    if fc.len() != rc.len() + 1 {
        return None;
    }
    let k = (0..rc.len()).find(|&i| fc[i] != rc[i]).unwrap_or(rc.len());
    (fc[k] == ' ' && fc[..k].iter().chain(&fc[k + 1..]).eq(rc.iter())).then_some(k)
}

/// what the replacement removes when it straddles inline markup: one space, or a line-break hyphen with its
/// space ("tribu-</i> <i>nals"); (char index, separator pattern, length)
fn cut(f: &str, r: &str) -> Option<(usize, String, usize)> {
    if let Some(k) = space_delete(f, r) {
        return Some((k, format!("{}+", pytext::S), 1));
    }
    if f.matches("- ").count() == 1 && f.replace("- ", "") == r {
        return Some((
            f[..f.find("- ").unwrap()].chars().count(),
            format!("-{}+", pytext::S),
            2,
        ));
    }
    None
}

fn byte_at(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

fn is_block(d: &Doc, id: usize) -> bool {
    d.is_element(id) && BLOCKS.contains(&d.localname(id).to_lowercase().as_str())
}

/// a block element (p, li, ...) without block children
fn leaf_block(d: &Doc, id: usize) -> bool {
    is_block(d, id) && !d.nodes[id].children.iter().any(|&c| is_block(d, c))
}

/// whether an element is or holds an image whose file name (or path tail) is `src`
fn shows_image(d: &Doc, id: usize, src: &str) -> bool {
    d.iter(id).into_iter().any(|e| {
        d.is_element(e)
            && matches!(d.localname(e), "img" | "image")
            && d.attrs(e).iter().any(|(k, v)| {
                (k == "src" || k.ends_with("href")) && (v == src || v.ends_with(&format!("/{src}")))
            })
    })
}

/// a leaf block with no text and nothing visible in it (no image, svg or object)
fn blank_block(d: &Doc, id: usize) -> bool {
    leaf_block(d, id)
        && d.itertext(id).chars().all(pytext::is_space)
        && !d.iter(id).into_iter().any(|e| {
            d.is_element(e) && matches!(d.localname(e), "img" | "image" | "svg" | "object" | "video")
        })
}

/// (node, slot) text pieces of a block in reading order
fn segments(d: &Doc, id: usize, out: &mut Vec<(usize, Slot)>) {
    out.push((id, Slot::Text));
    for &c in &d.nodes[id].children {
        if d.is_element(c) {
            segments(d, c, out);
        }
        out.push((c, Slot::Tail));
    }
}

fn segs_full(d: &Doc, id: usize) -> (Vec<(usize, Slot)>, String) {
    let mut segs = Vec::new();
    segments(d, id, &mut segs);
    let full = segs
        .iter()
        .map(|&(o, a)| d.get(o, a).unwrap_or(""))
        .collect();
    (segs, full)
}

/// move EL's content to the end of PREV (separated by SEP) and remove EL, keeping the whitespace after it
fn join_into(d: &mut Doc, prev: usize, el: usize, sep: &str) {
    let lead = d.nodes[el].text.clone().unwrap_or_default();
    let lead = lead.trim_start_matches(pytext::is_space);
    let (tgt, slot) = match d.nodes[prev].children.last() {
        Some(&last) => (last, Slot::Tail),
        None => (prev, Slot::Text),
    };
    let cur = d
        .get(tgt, slot)
        .unwrap_or("")
        .trim_end_matches(pytext::is_space)
        .to_string();
    d.set(tgt, slot, Some(format!("{cur}{sep}{lead}")));
    for ch in d.nodes[el].children.clone() {
        d.append(prev, ch);
    }
    d.nodes[prev].tail = d.nodes[el].tail.clone();
    d.remove(el);
}

struct Prep {
    index: HashMap<String, Vec<usize>>,
    always: Vec<usize>,
}

fn prepare(finds: &mut [Find]) -> Res<Prep> {
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    let mut always = Vec::new();
    for (k, c) in finds.iter_mut().enumerate() {
        let key = if let Some(r) = &c.regex {
            c.rx = Some(pyre::compile(r)?);
            None
        } else {
            let word = c.word;
            let needle = if c.find.contains(' ') || word {
                let pieces: Vec<&str> = c.find.split(' ').collect();
                let mut pat = pieces
                    .iter()
                    .map(|x| pyre::escape(x))
                    .collect::<Vec<_>>()
                    .join(&format!("{}+", pytext::S));
                if word {
                    pat = format!(r"(?<![\p{{L}}\p{{N}}_’'-]){pat}(?![\p{{L}}\p{{N}}_’'-])");
                }
                c.rx = Some(Regex::new(&pat)?);
                // the first longest piece, as Python's max()
                let mut best = pieces[0];
                for p in &pieces[1..] {
                    if p.chars().count() > best.chars().count() {
                        best = p;
                    }
                }
                best.to_string()
            } else {
                c.find.clone()
            };
            let key = (needle.chars().count() >= K).then(|| take(&needle, K));
            c.needle = Some(needle);
            key
        };
        match key {
            Some(key) => index.entry(key).or_default().push(k),
            None => always.push(k),
        }
    }
    Ok(Prep { index, always })
}

fn node_texts(d: &Doc, id: usize, tag: &str) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(t) = &d.nodes[id].text
        && !t.is_empty()
        && !SKIP.contains(&tag)
    {
        v.push(t.clone());
    }
    if let Some(t) = &d.nodes[id].tail
        && !t.is_empty()
    {
        v.push(t.clone());
    }
    v
}

/// entries that may apply to these texts, in list order
fn candidates(p: &Prep, texts: &[String]) -> Vec<usize> {
    let mut ks: BTreeSet<usize> = p.always.iter().copied().collect();
    for v in texts {
        let idx: Vec<usize> = v.char_indices().map(|(i, _)| i).chain([v.len()]).collect();
        for w in idx.windows(K + 1) {
            if let Some(hit) = p.index.get(&v[w[0]..w[K]]) {
                ks.extend(hit);
            }
        }
    }
    ks.into_iter().collect()
}

/// Apply CORRECTIONS (the parsed JSON list) to SRC and write DST; returns (number of changes, log lines).
pub fn correct(src: &str, dst: &str, corrections: &Value) -> Res<(usize, Vec<String>)> {
    let list = corrections
        .as_array()
        .ok_or_else(|| bad("corrections must be a list".into()))?;
    // block pairs: a dict keyed by the normalised old text (last value wins, first position kept)
    let mut pair_keys: Vec<String> = Vec::new();
    let mut pairs: HashMap<String, Option<String>> = HashMap::new();
    let mut finds: Vec<Find> = Vec::new();
    let (mut retags, mut drops, mut joins, mut trims) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut splits, mut inserts) = (Vec::new(), Vec::new());
    for c in list {
        if let Some(pr) = c.as_array() {
            let k = norm(pr.first().and_then(Value::as_str).unwrap_or(""));
            if !pairs.contains_key(&k) {
                pair_keys.push(k.clone());
            }
            pairs.insert(k, pr.get(1).and_then(Value::as_str).map(str::to_string));
        } else if c.is_object() {
            if c.get("find").is_some() || c.get("regex").is_some() {
                let regex = c.get("regex").and_then(Value::as_str).map(str::to_string);
                finds.push(Find {
                    find: c
                        .get("find")
                        .and_then(Value::as_str)
                        .map_or_else(|| regex.clone().unwrap_or_default(), str::to_string),
                    replace: str_of(c, "replace").to_string(),
                    count: count_of(c),
                    regex,
                    word: c
                        .get("word")
                        .is_some_and(|w| w.as_bool().unwrap_or(!w.is_null())),
                    rx: None,
                    needle: None,
                });
            }
            if c.get("retag").is_some() {
                retags.push(c);
            }
            if c.get("drop").is_some() {
                drops.push(c);
            }
            if c.get("join").is_some() {
                joins.push(c);
            }
            if c.get("trim").is_some() {
                trims.push(c);
            }
            if c.get("split").is_some() {
                splits.push(c);
            }
            if c.get("insert").is_some() {
                inserts.push(c);
            }
        }
    }
    let mut used: HashMap<String, usize> = pair_keys.iter().map(|k| (k.clone(), 0)).collect();
    let (mut rhits, mut dhits, mut jhits) = (
        vec![0i64; retags.len()],
        vec![0i64; drops.len()],
        vec![0i64; joins.len()],
    );
    let mut thits = vec![0i64; trims.len()];
    let mut shits = vec![0i64; splits.len()];
    let mut ihits = vec![0i64; inserts.len()];
    let mut hits = vec![0i64; finds.len()];
    let prep = prepare(&mut finds)?;
    let mut log: Vec<String> = Vec::new();

    let mut z = Zip::open(src)?;
    let mut names: Vec<String> = Vec::new();
    for n in z.namelist() {
        if !n.ends_with('/') && !names.contains(&n) {
            names.push(n);
        }
    }
    let mut files: Vec<(String, Vec<u8>)> = Vec::with_capacity(names.len());
    for n in names {
        let b = z.read(&n)?;
        files.push((n, b));
    }
    for (n, raw) in files.iter_mut() {
        let low = n.to_lowercase();
        if !(low.ends_with(".xhtml") || low.ends_with(".html") || low.ends_with(".htm")) {
            continue;
        }
        let Ok(mut d) = xml::parse(raw) else { continue };
        let root = d.root;
        let mut changed = false;
        let mut drop_list: Vec<usize> = Vec::new();
        for (k, c) in drops.iter().enumerate() {
            let (tag, text) = (str_of(c, "drop"), str_of(c, "text"));
            let src = c.get("src").and_then(Value::as_str);
            for el in d.iter(root) {
                if d.is_element(el)
                    && d.nodes[el].parent.is_some()
                    && d.localname(el) == tag
                    && match src {
                        Some(s) => shows_image(&d, el, s),
                        None => norm(&d.itertext(el)) == norm(text),
                    }
                {
                    let parent = d
                        .parent(el)
                        .ok_or_else(|| bad("drop: element without parent".into()))?;
                    let mut tail = d.nodes[el].tail.clone().unwrap_or_default();
                    let inner = d.itertext(el);
                    if inner.chars().last().is_some_and(pytext::is_space)
                        && !tail.chars().next().is_some_and(pytext::is_space)
                    {
                        tail = format!(" {tail}"); // the dropped letters carried the word space
                    }
                    match d.previous(el) {
                        Some(prev) => {
                            d.nodes[prev].tail =
                                Some(d.nodes[prev].tail.clone().unwrap_or_default() + &tail)
                        }
                        None => {
                            d.nodes[parent].text =
                                Some(d.nodes[parent].text.clone().unwrap_or_default() + &tail)
                        }
                    }
                    d.remove(el);
                    dhits[k] += 1;
                    changed = true;
                    log.push(format!("DROP\t{tag}:{}\t", src.unwrap_or(text)));
                }
            }
        }
        for (k, c) in retags.iter().enumerate() {
            let (from, to) = (str_of(c, "retag"), str_of(c, "to"));
            let only = c.get("text").and_then(Value::as_str).map(letters);
            for el in d.iter(root) {
                if d.is_element(el)
                    && d.localname(el) == from
                    && only.as_ref().is_none_or(|k| letters(&d.itertext(el)).starts_with(k.as_str()))
                {
                    d.set_localname(el, to);
                    rhits[k] += 1;
                    changed = true;
                    log.push(format!("RETAG\t{from}\t{to}"));
                }
            }
        }
        for el in d.iter(root) {
            if !d.is_element(el) {
                continue;
            }
            let tag = d.localname(el).to_lowercase();
            if !pairs.is_empty()
                && BLOCKS.contains(&tag.as_str())
                && !d.nodes[el].children.iter().any(|&c| is_block(&d, c))
            {
                let t = norm(&d.itertext(el));
                if let Some(new) = pairs.get(&t) {
                    match new {
                        None => {
                            drop_list.push(el);
                            *used.get_mut(&t).unwrap() += 1;
                            changed = true;
                            log.push(format!("BLOCK\t{t}\t"));
                            continue;
                        }
                        Some(new) => {
                            if !d.nodes[el].children.is_empty() {
                                return Err(bad(format!(
                                    "block with inline markup, use find/replace: {}",
                                    take(&t, 80)
                                )));
                            }
                            d.nodes[el].text = Some(new.clone());
                            *used.get_mut(&t).unwrap() += 1;
                            changed = true;
                            log.push(format!("BLOCK\t{t}\t{new}"));
                            continue;
                        }
                    }
                }
            }
            let mut todo = candidates(&prep, &node_texts(&d, el, &tag));
            while !todo.is_empty() {
                let k = todo.remove(0);
                let c = &finds[k];
                for slot in [Slot::Text, Slot::Tail] {
                    if slot == Slot::Text && SKIP.contains(&tag.as_str()) {
                        continue;
                    }
                    let Some(v) = d.get(el, slot).filter(|v| !v.is_empty()) else {
                        continue;
                    };
                    let needle = c.needle.as_deref().unwrap_or("");
                    let (nv, n_) = if c.is_regex() {
                        pyre::subn(c.rx.as_ref().unwrap(), &c.replace, v)
                    } else if let Some(rx) = &c.rx {
                        // a space in the find string matches any run of whitespace (source line breaks)
                        if !v.contains(needle) {
                            continue;
                        }
                        pyre::replace_with(rx, v, |_| c.replace.clone())
                    } else if v.contains(needle) {
                        (v.replace(needle, &c.replace), v.matches(needle).count())
                    } else {
                        continue;
                    };
                    if n_ > 0 {
                        hits[k] += n_ as i64;
                        d.set(el, slot, Some(nv));
                        changed = true;
                        // the new text may now hold what a later entry looks for: refresh the candidates
                        todo = candidates(&prep, &node_texts(&d, el, &tag))
                            .into_iter()
                            .filter(|&j| j > k)
                            .collect();
                        log.push(format!("FIND\t{}\t{}", c.find, c.replace));
                    }
                }
            }
        }
        for el in drop_list {
            let parent = d.parent(el).unwrap();
            if let Some(tail) = d.nodes[el].tail.clone()
                && !pytext::strip(&tail).is_empty()
            {
                match d.previous(el) {
                    Some(prev) => {
                        d.nodes[prev].tail =
                            Some(d.nodes[prev].tail.clone().unwrap_or_default() + &tail)
                    }
                    None => {
                        d.nodes[parent].text =
                            Some(d.nodes[parent].text.clone().unwrap_or_default() + &tail)
                    }
                }
            }
            d.remove(el);
        }
        // space insertions/deletions and line-break hyphens whose occurrence straddles inline markup
        // ("of<i>Relaxation</i>", "dama<span>g</span> e", "tribu-</i> <i>nals")
        for (k, c) in finds.iter().enumerate() {
            if c.is_regex() {
                continue;
            }
            let pos = space_insert(&c.find, &c.replace);
            if pos.is_none()
                && let Some((dpos, sep, n_sep)) = cut(&c.find, &c.replace)
            {
                let (pre, post) = (
                    &c.find[..byte_at(&c.find, dpos)],
                    &c.find[byte_at(&c.find, dpos + n_sep)..],
                );
                let rx = Regex::new(&format!("{}{sep}{}", pyre::escape(pre), pyre::escape(post)))?;
                let seprx = Regex::new(&format!("^{sep}"))?;
                for el in d.iter(root) {
                    if !leaf_block(&d, el) {
                        continue;
                    }
                    loop {
                        let (segs, full) = segs_full(&d, el);
                        let Some(m) = rx.find(&full)? else { break };
                        let a0 = m.start() + pre.len();
                        let a1 = a0 + seprx.find(&full[a0..])?.map_or(0, |s| s.end());
                        let mut off = 0;
                        for (o, a) in segs {
                            let t = d.get(o, a).unwrap_or("").to_string();
                            let (lo, hi) = (a0.max(off), a1.min(off + t.len()));
                            if lo < hi {
                                d.set(o, a, Some(format!("{}{}", &t[..lo - off], &t[hi - off..])));
                            }
                            off += t.len();
                        }
                        hits[k] += 1;
                        changed = true;
                        log.push(format!("FIND*\t{}\t{}", c.find, c.replace));
                    }
                }
                continue;
            }
            let Some(pos) = pos else { continue };
            let pos_b = byte_at(&c.find, pos);
            for el in d.iter(root) {
                if !leaf_block(&d, el) {
                    continue;
                }
                let (mut segs, mut full) = segs_full(&d, el);
                let mut start = 0;
                while let Some(j) = full[start..].find(&c.find).map(|j| j + start) {
                    let at = j + pos_b;
                    let mut off = 0;
                    for &(o, a) in &segs {
                        let t = d.get(o, a).unwrap_or("").to_string();
                        if off < at && at <= off + t.len() && at - off > 0 {
                            d.set(o, a, Some(format!("{} {}", &t[..at - off], &t[at - off..])));
                            break;
                        }
                        off += t.len();
                    }
                    hits[k] += 1;
                    changed = true;
                    log.push(format!("FIND*\t{}\t{}", c.find, c.replace));
                    (segs, full) = segs_full(&d, el);
                    start = j + c.find.len() + 1;
                    if start > full.len() {
                        break;
                    }
                }
            }
        }
        for (k, c) in joins.iter().enumerate() {
            let key = letters(str_of(c, "join"));
            let sep = c.get("sep").and_then(Value::as_str).unwrap_or(" ");
            for el in d.iter(root) {
                if !leaf_block(&d, el) || !letters(&d.itertext(el)).starts_with(&key) {
                    continue;
                }
                // skip comments and blank spacer blocks (`<p><b> </b></p>`) between the two halves
                let mut prev = d.previous(el);
                while let Some(p) = prev.filter(|&p| !d.is_element(p) || blank_block(&d, p)) {
                    prev = d.previous(p);
                }
                let Some(prev) = prev.filter(|&p| leaf_block(&d, p)) else {
                    continue;
                };
                join_into(&mut d, prev, el, sep);
                jhits[k] += 1;
                changed = true;
                log.push(format!("JOIN\t{}\t", str_of(c, "join")));
            }
        }
        // stray dots before a block's text, even when markup separates them from it (". <b>Title</b>")
        for (k, c) in trims.iter().enumerate() {
            let key = letters(str_of(c, "trim"));
            for el in d.iter(root) {
                if !leaf_block(&d, el) || !letters(&d.itertext(el)).starts_with(&key) {
                    continue;
                }
                let (segs, full) = segs_full(&d, el);
                let n = full.find(|ch: char| ch.is_alphanumeric() || !TRIMMABLE.contains(ch)).unwrap_or(0);
                if full[..n].trim().is_empty() {
                    continue;
                }
                let mut off = 0;
                for (o, a) in segs {
                    let t = d.get(o, a).unwrap_or("").to_string();
                    if off < n {
                        let cut = (n - off).min(t.len());
                        d.set(o, a, Some(t[cut..].to_string()));
                    }
                    off += t.len();
                }
                thits[k] += 1;
                changed = true;
                log.push(format!("TRIM\t{}\t", full[..n].trim()));
            }
        }
        // one block holding several (list items read as one paragraph): a new block starts at each key
        for (k, c) in splits.iter().enumerate() {
            let key = str_of(c, "split");
            if key.trim().is_empty() {
                return Err(bad("split: empty key".into()));
            }
            for el in d.iter(root) {
                if !leaf_block(&d, el) || !d.nodes[el].children.is_empty() {
                    continue; // plain blocks only: markup could straddle the cut
                }
                let Some(parent) = d.parent(el) else { continue };
                let text = d.nodes[el].text.clone().unwrap_or_default();
                let cuts: Vec<usize> = text
                    .match_indices(key)
                    .map(|(j, _)| j)
                    .filter(|&j| !text[..j].trim().is_empty())
                    .collect();
                if cuts.is_empty() {
                    continue;
                }
                let mut parts: Vec<&str> = Vec::new();
                let mut start = 0;
                for &j in &cuts {
                    parts.push(&text[start..j]);
                    start = j;
                }
                parts.push(&text[start..]);
                let parts: Vec<String> = parts.iter().map(|p| p.trim().to_string()).collect();
                let tail = d.nodes[el].tail.clone();
                d.nodes[el].text = Some(parts[0].clone());
                let sep = Some("\n".to_string());
                let mut at = d.index(parent, el);
                let mut prev = el;
                for part in &parts[1..] {
                    let tag = d.name(el).to_owned();
                    let n = d.new_element(&tag);
                    for (a, v) in d.attrs(el).to_vec() {
                        if a != "id" {
                            d.set_attr(n, &a, &v);
                        }
                    }
                    d.nodes[n].text = Some(part.clone());
                    d.nodes[prev].tail = sep.clone();
                    at += 1;
                    d.insert(parent, at, n);
                    prev = n;
                    shits[k] += 1;
                    log.push(format!("SPLIT\t{}\t", take(part, 60)));
                }
                d.nodes[prev].tail = tail;
                changed = true;
            }
        }
        // a block the conversion lost (a heading read as an image): inserted before the block starting with the key
        for (k, c) in inserts.iter().enumerate() {
            let key = letters(str_of(c, "before"));
            let tag = c.get("tag").and_then(Value::as_str).unwrap_or("p");
            if key.is_empty() {
                return Err(bad("insert: empty 'before' key".into()));
            }
            for el in d.iter(root) {
                if !leaf_block(&d, el) || !letters(&d.itertext(el)).starts_with(&key) {
                    continue;
                }
                let Some(parent) = d.parent(el) else { continue };
                let name = match d.name(el).split_once(':') {
                    Some((pfx, _)) => format!("{pfx}:{tag}"),
                    None => tag.to_string(),
                };
                let n = d.new_element(&name);
                d.nodes[n].text = Some(str_of(c, "insert").to_string());
                d.nodes[n].tail = Some("\n".into());
                let at = d.index(parent, el);
                d.insert(parent, at, n);
                ihits[k] += 1;
                changed = true;
                log.push(format!("INSERT\t\t{}", take(str_of(c, "insert"), 60)));
            }
        }
        if changed {
            *raw = d.to_bytes();
        }
    }
    let mut problems: Vec<String> = pair_keys
        .iter()
        .filter(|k| used[*k] == 0)
        .map(|k| format!("block not found: {}", take(k, 80)))
        .collect();
    for (c, h) in finds.iter().zip(&hits) {
        if *h != c.count {
            problems.push(format!(
                "find {}: {h} hits, expected {}",
                pyre::repr(&take(&c.find, 60)),
                c.count
            ));
        }
    }
    for (c, h) in drops.iter().zip(&dhits) {
        if *h != count_of(c) {
            problems.push(format!(
                "drop {}:{}: {h} hits, expected {}",
                str_of(c, "drop"),
                pyre::repr(c.get("src").and_then(Value::as_str).unwrap_or(str_of(c, "text"))),
                count_of(c)
            ));
        }
    }
    for (c, h) in retags.iter().zip(&rhits) {
        if *h != count_of(c) {
            problems.push(format!(
                "retag {}: {h} hits, expected {}",
                pyre::repr(str_of(c, "retag")),
                count_of(c)
            ));
        }
    }
    for (c, h) in joins.iter().zip(&jhits) {
        if *h != count_of(c) {
            problems.push(format!(
                "join {}: {h} hits, expected {}",
                pyre::repr(&take(str_of(c, "join"), 60)),
                count_of(c)
            ));
        }
    }
    for (c, h) in trims.iter().zip(&thits) {
        if *h != count_of(c) {
            problems.push(format!(
                "trim {}: {h} hits, expected {}",
                pyre::repr(&take(str_of(c, "trim"), 60)),
                count_of(c)
            ));
        }
    }
    for (c, h) in inserts.iter().zip(&ihits) {
        if *h != count_of(c) {
            problems.push(format!(
                "insert before {}: {h} hits, expected {}",
                pyre::repr(&take(str_of(c, "before"), 60)),
                count_of(c)
            ));
        }
    }
    for (c, h) in splits.iter().zip(&shits) {
        if *h != count_of(c) {
            problems.push(format!(
                "split {}: {h} hits, expected {}",
                pyre::repr(&take(str_of(c, "split"), 60)),
                count_of(c)
            ));
        }
    }
    if !problems.is_empty() {
        return Err(bad(problems.join("; ")));
    }
    write_epub(dst, &files)?;
    Ok((log.len(), log))
}
