//! Repair text damage left by PDF->EPUB conversions inside an existing EPUB (port of `epub/repair.py`).
//! - drops running-header paragraphs repeated through the book (page numbers, letter-spaced titles, *.indd slugs)
//! - merges a paragraph into the previous one when the sentence obviously continues
//! - rejoins hyphenated words split at old line ends ("rudimen-tary" -> "rudimentary") when the result is a word
//! - restores dropped "ll"/"ff"/"fi"/"fl" ligatures ("col ege" -> "college") when the result is a word
//!
//! Everything it changes is logged.
use crate::correct::norm as text_of;
use crate::reader::normpath;
use crate::xml::{self, Doc, Slot};
use crate::zipfile::{Zip, decode_ignore, write_epub};
use etk_core::{dicts, pyre, pytext};
use fancy_regex::Regex;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const XHTML: &str = "http://www.w3.org/1999/xhtml";

fn rx(p: &str) -> Regex {
    pyre::compile(p).unwrap()
}
fn full(p: &str) -> Regex {
    pyre::compile_full(p).unwrap()
}
fn start(p: &str) -> Regex {
    pyre::compile_start(p).unwrap()
}
fn found(r: &Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}

static TERM: LazyLock<Regex> = LazyLock::new(|| rx(r#"[.!?:;…»"”’)\]*]\s*$"#));
static WORD: LazyLock<Regex> = LazyLock::new(|| rx(r"[^\W\d_]+"));
static NONLETTERS: LazyLock<Regex> = LazyLock::new(|| rx(r"[\W\d_]+"));
static TITLE_SPLIT: LazyLock<Regex> = LazyLock::new(|| rx(r"[:(]"));
static WS: LazyLock<Regex> = LazyLock::new(|| rx(r"\s+"));
static SLUG: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"\.indd\s+[ivxlc\d]+(\s+\d{1,2}/\d{1,2}/\d{2,4}\s+\d{1,2}:\d{2}(:\d{2})?(\s*[AP]M)?)?\s*$|^\d{1,2}/\d{1,2}/\d{2,4}\s+\d{1,2}:\d{2}(:\d{2})?\s*([AP]M)?$",
    )
});
static SLUG_IN: LazyLock<Regex> = LazyLock::new(|| rx(r"\S+\.indd\s+[ivxlc\d]+"));
static SLUG_CUT: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"\s*\S+\.indd\s+[ivxlc\d]+(\s+\d{1,2}/\d{1,2}/\d{2,4}\s+\d{1,2}:\d{2}(:\d{2})?(\s*[AP]M)?)?",
    )
});
static LETTERSPACED: LazyLock<Regex> = LazyLock::new(|| {
    full(r"(\[\s*[\dxivlc ]+\]\s*)?([A-Z0-9&’'] ){6,}[A-Z0-9&’']?(\s*\[?\s*[\dxivlc ]+\]?)?")
});
static LS_KEY: LazyLock<Regex> = LazyLock::new(|| rx(r"[\d\s\[\]]+"));
static PAGENO: LazyLock<Regex> = LazyLock::new(|| full(r"\[ (\d ?){1,4}\]|\[ [xivlc ]{1,9}\]"));
static URLISH: LazyLock<Regex> = LazyLock::new(|| rx(r"www\.|@|http"));
static BARE_NUM: LazyLock<Regex> = LazyLock::new(|| full(r"\d{1,4}"));
static INDEXY: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)(\d+[–-]?\d*|[ivxlc]+|see also [^,]+)\s*$"));
static ENDS_REF: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(,\s*\d+([–-]\d+)?|\b[Ss]ee( also)?\b[^.]*)$"));
static HAS_REF: LazyLock<Regex> =
    LazyLock::new(|| rx(r",\s*\d+([–-]\d+)?[a-z]?\s*$|\b[Ss]ee( also)?\b"));
static LIST_B: LazyLock<Regex> =
    LazyLock::new(|| start(r"\s*([•▪◦■\-–—*]|\(?\d+[.)]|[a-z][.)]\s)"));
static LIST_A: LazyLock<Regex> = LazyLock::new(|| start(r"\s*([•▪◦■\-–—*]|\(?\d+[.)])"));
static HYPH_END: LazyLock<Regex> = LazyLock::new(|| rx(r"[-\xad]\s*$"));
static DEHY: LazyLock<Regex> = LazyLock::new(|| rx(r"([^\W\d_]{2,})[-\xad] ?([a-zà-ÿ]{2,})"));
static LIG: LazyLock<Regex> = LazyLock::new(|| rx(r"\b([^\W\d_]{1,12}) ([a-zà-ÿ]{1,12})\b"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| rx(r"  +"));
static ITEM: LazyLock<Regex> = LazyLock::new(|| rx(r"<(?:\w+:)?item\b[^>]*>"));
static ID: LazyLock<Regex> = LazyLock::new(|| rx(r#"\bid="([^"]+)""#));
static HREF: LazyLock<Regex> = LazyLock::new(|| rx(r#"href="([^"]+)""#));
static MEDIA: LazyLock<Regex> = LazyLock::new(|| rx(r#"media-type="([^"]+)""#));
static ITEMREF: LazyLock<Regex> = LazyLock::new(|| rx(r#"<(?:\w+:)?itemref[^>]*idref="([^"]+)""#));
static FULLPATH: LazyLock<Regex> = LazyLock::new(|| rx(r#"full-path="([^"]+)""#));
static DC_TITLE: LazyLock<Regex> = LazyLock::new(|| rx(r"<dc:title[^>]*>([^<]+)</dc:title>"));

fn sub(r: &Regex, s: &str, rep: &str) -> String {
    pyre::replace_with(r, s, |_| rep.to_string()).0
}

fn group1(r: &Regex, s: &str) -> Option<String> {
    r.captures(s).ok().flatten().map(|c| c[1].to_string())
}

fn clen(s: &str) -> usize {
    s.chars().count()
}

fn last_chars(s: &str, n: usize) -> String {
    let k = clen(s).saturating_sub(n);
    s.chars().skip(k).collect()
}

fn first_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn words(s: &str) -> Vec<String> {
    WORD.find_iter(s)
        .flatten()
        .map(|m| m.as_str().to_string())
        .collect()
}

/// lxml's `el.tag.replace("{xhtml}", "").lower()`
fn tag(d: &Doc, id: usize) -> String {
    match d.namespace(id) {
        None | Some(XHTML) => d.localname(id).to_lowercase(),
        Some(ns) => format!("{{{ns}}}{}", d.localname(id)).to_lowercase(),
    }
}

fn blocks(d: &Doc) -> Vec<usize> {
    const INNER: &[&str] = &[
        "p",
        "div",
        "table",
        "ul",
        "ol",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "blockquote",
        "pre",
    ];
    let mut out = Vec::new();
    for el in d.iter(d.root) {
        if !d.is_element(el) || !matches!(tag(d, el).as_str(), "p" | "div") {
            continue;
        }
        if d.nodes[el]
            .children
            .iter()
            .any(|&c| d.is_element(c) && INNER.contains(&tag(d, c).as_str()))
        {
            continue;
        }
        if let Some(p) = d.parent(el)
            && matches!(tag(d, p).as_str(), "li" | "td" | "th" | "pre")
        {
            continue;
        }
        out.push(el);
    }
    out
}

struct Ctx {
    dic: HashSet<String>,
    freq: HashMap<String, i64>,
    vocab: HashMap<String, i64>,
    log: String,
    hyph: usize,
    lig: usize,
    head: usize,
    headrx: Vec<(String, Regex)>,
}

impl Ctx {
    fn isword(&self, w: &str) -> bool {
        let w = w.to_lowercase();
        self.dic.contains(&w) || self.vocab.get(&w).copied().unwrap_or(0) >= 3
    }
    fn freq(&self, w: &str) -> i64 {
        self.freq.get(w).copied().unwrap_or(0)
    }

    fn fix_text(&mut self, t: &str) -> String {
        let caps: Vec<_> = DEHY.captures_iter(t).flatten().collect();
        let (mut out, mut last) = (String::new(), 0);
        for m in &caps {
            let (a, b, all) = (&m[1], &m[2], m.get(0).unwrap());
            out.push_str(&t[last..all.start()]);
            last = all.end();
            let spaced = all.as_str().contains(' ') || all.as_str().contains('\u{ad}');
            let ab = format!("{a}{b}");
            if self.isword(&ab)
                && ((spaced && !(self.isword(a) && self.isword(b)))
                    || (!self.isword(a) && !self.isword(b)))
            {
                self.hyph += 1;
                self.log.push_str(&format!("HYPH\t{a}-{b} -> {ab}\n"));
                out.push_str(&ab);
            } else {
                out.push_str(all.as_str());
            }
        }
        out.push_str(&t[last..]);
        let t = out;
        let caps: Vec<_> = LIG.captures_iter(t.as_str()).flatten().collect();
        let (mut out, mut last) = (String::new(), 0);
        for m in &caps {
            let (a, b, all) = (&m[1], &m[2], m.get(0).unwrap());
            out.push_str(&t[last..all.start()]);
            last = all.end();
            let mut rep = None;
            for ins in ["ll", "ff", "fi", "fl", "ffi", "ffl", "l", "f"] {
                let w = format!("{a}{ins}{b}");
                let j = w.to_lowercase();
                let fj = self.freq(&j) + 1000 * self.vocab.get(&j).copied().unwrap_or(0);
                let (fa, fb) = (self.freq(&a.to_lowercase()), self.freq(&b.to_lowercase()));
                let common = fa.max(if clen(b) > 2 { fb } else { 0 });
                if self.isword(&w)
                    && fj > 5 * common
                    && (!self.isword(a) || fa < 1000)
                    && (!self.isword(b) || clen(b) <= 2 || fb < 1000)
                {
                    self.lig += 1;
                    self.log.push_str(&format!("LIG\t{a} {b} -> {w}\n"));
                    rep = Some(w);
                    break;
                }
            }
            out.push_str(rep.as_deref().unwrap_or(all.as_str()));
        }
        out.push_str(&t[last..]);
        out
    }

    fn strip_heads(&mut self, t: &str) -> String {
        let mut t = t.to_string();
        for (pat, r) in &self.headrx {
            let t2 = sub(r, &t, " ");
            if t2 != t {
                self.head += 1;
                self.log
                    .push_str(&format!("HEAD\t{}\n", first_chars(pat, 40)));
                t = sub(&SPACES, &t2, " ");
            }
        }
        t
    }
}

/// Repair text damage from old PDF conversions in SRC, write DST; every change is logged to LOGF.
/// Returns (dropped, merged, hyph, lig, head).
pub fn reflow(
    src: &str,
    dst: &str,
    dict_dir: &str,
    lang: &str,
    logf: &str,
) -> Res<Vec<(&'static str, usize)>> {
    let (mut dic, mut freq) = (HashSet::new(), HashMap::new());
    let raw = std::fs::read(format!("{dict_dir}/{lang}.txt"))
        .map_err(|e| format!("{dict_dir}/{lang}.txt: {e}"))?;
    let text = decode_ignore(&raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    for line in text.split('\n') {
        let line = line.trim_end_matches(pytext::is_space);
        let (w, c) = line.rsplit_once(' ').unwrap_or(("", line));
        if !c.is_empty()
            && c.chars().all(|x| x.is_ascii_digit())
            && let Ok(c) = c.parse::<i64>()
            && c >= 3
        {
            dic.insert(w.to_lowercase());
            freq.insert(w.to_lowercase(), c);
        }
    }
    if lang == "en"
        && let Some(sw) = dicts::system_words()
    {
        for w in std::fs::read_to_string(sw)?.split_inclusive('\n') {
            dic.insert(pytext::strip(w).to_lowercase());
        }
    }

    let mut z = Zip::open(src)?;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for n in z.namelist() {
        if !n.ends_with('/') && !files.iter().any(|(x, _)| *x == n) {
            let b = z.read(&n)?;
            files.push((n, b));
        }
    }
    let get = |files: &[(String, Vec<u8>)], k: &str| files.iter().position(|(n, _)| n == k);
    let container =
        get(&files, "META-INF/container.xml").map_or(String::new(), |i| decode_ignore(&files[i].1));
    let opf_path = match group1(&FULLPATH, &container) {
        Some(p) => p,
        None => files
            .iter()
            .map(|(n, _)| n.clone())
            .find(|n| n.ends_with(".opf"))
            .ok_or("no OPF")?,
    };
    let base = opf_path
        .rfind('/')
        .map_or("", |i| &opf_path[..i])
        .to_string();
    let opf = decode_ignore(
        &files[get(&files, &opf_path).ok_or_else(|| format!("KeyError: {opf_path}"))?].1,
    );
    let mut items: HashMap<String, (String, String)> = HashMap::new();
    for it in ITEM.find_iter(&opf).flatten() {
        let it = it.as_str();
        if let (Some(i), Some(h)) = (group1(&ID, it), group1(&HREF, it)) {
            let h = pyre::unquote(&h);
            let j = if h.starts_with('/') || base.is_empty() {
                h
            } else {
                format!("{base}/{h}")
            };
            items.insert(i, (normpath(&j), group1(&MEDIA, it).unwrap_or_default()));
        }
    }
    let spine: Vec<String> = ITEMREF
        .captures_iter(opf.as_str())
        .flatten()
        .filter_map(|c| {
            items
                .get(&c[1])
                .filter(|(_, mt)| mt.contains("html"))
                .map(|(p, _)| p.clone())
        })
        .collect();

    let mut trees: Vec<(String, Doc)> = Vec::new();
    for n in &spine {
        if trees.iter().any(|(x, _)| x == n) {
            continue;
        }
        if let Some(i) = get(&files, n)
            && let Ok(d) = xml::parse_default(&files[i].1)
        {
            trees.push((n.clone(), d));
        }
    }
    let names: Vec<String> = trees.iter().map(|(n, _)| n.clone()).collect();
    let tree_of = |n: &str| names.iter().position(|x| x == n);

    // (tree, element) for every block, spine order (a file listed twice in the spine counts twice)
    let allblocks: Vec<(usize, usize)> = spine
        .iter()
        .filter_map(|n| tree_of(n))
        .flat_map(|t| blocks(&trees[t].1).into_iter().map(move |e| (t, e)))
        .collect();
    let txt = |trees: &[(String, Doc)], (t, e): (usize, usize)| text_of(&trees[t].1.itertext(e));
    let mut vocab: HashMap<String, i64> = HashMap::new();
    for &b in &allblocks {
        for w in words(&txt(&trees, b)) {
            *vocab.entry(w.to_lowercase()).or_default() += 1;
        }
    }
    let mut cx = Ctx {
        dic,
        freq,
        vocab,
        log: String::new(),
        hyph: 0,
        lig: 0,
        head: 0,
        headrx: vec![],
    };

    // 1. running heads
    let mut titlek: HashSet<String> = HashSet::new();
    for c in DC_TITLE.captures_iter(opf.as_str()).flatten() {
        let v = &c[1];
        titlek.insert(sub(&NONLETTERS, &v.to_lowercase(), ""));
        let head = TITLE_SPLIT
            .split(v)
            .next()
            .and_then(Result::ok)
            .unwrap_or(v);
        titlek.insert(sub(&NONLETTERS, &head.to_lowercase(), ""));
    }
    let mut exact: HashMap<String, usize> = HashMap::new();
    let mut lscount: HashMap<String, usize> = HashMap::new();
    for &b in &allblocks {
        let t = txt(&trees, b);
        if (1..=120).contains(&clen(&t)) {
            *exact.entry(sub(&WS, &t.to_lowercase(), " ")).or_default() += 1;
        }
        if found(&LETTERSPACED, &t) {
            *lscount
                .entry(sub(&LS_KEY, &t.to_lowercase(), ""))
                .or_default() += 1;
        }
    }
    let mut kill: BTreeSet<usize> = BTreeSet::new();
    for (idx, &(tr, el)) in allblocks.iter().enumerate() {
        let t = txt(&trees, (tr, el));
        let letterspaced = found(&LETTERSPACED, &t);
        let pageno = found(&PAGENO, &t);
        let tk = sub(&NONLETTERS, &t.to_lowercase(), "");
        let titled = clen(&tk) >= 6
            && !found(&URLISH, &t)
            && titlek.iter().filter(|x| !x.is_empty()).any(|x| {
                tk == *x
                    || (x.contains(&tk) && clen(&tk) as f64 >= 0.6 * clen(x) as f64)
                    || (tk.contains(x.as_str())
                        && clen(x) >= 8
                        && clen(x) as f64 >= 0.6 * clen(&tk) as f64)
            });
        let ex = exact
            .get(&sub(&WS, &t.to_lowercase(), " "))
            .copied()
            .unwrap_or(0);
        let slug = SLUG.find(&t).ok().flatten();
        if let Some(s) = slug
            && pytext::split(&t[..s.start()]).len() > 3
        {
            // slug glued to real text: cut only the slug
            let d = &mut trees[tr].1;
            for node in d.iter(el) {
                for a in [Slot::Text, Slot::Tail] {
                    if let Some(v) = d.get(node, a)
                        && found(&SLUG_IN, v)
                    {
                        let nv = sub(&SLUG_CUT, v, " ");
                        d.set(node, a, Some(nv));
                    }
                }
            }
            cx.log
                .push_str(&format!("SLUGCUT\t{}\n", last_chars(&t, 80)));
            continue;
        }
        let lsk = sub(&LS_KEY, &t.to_lowercase(), "");
        if (ex >= 15 && titled && pytext::split(&t).len() <= 12)
            || (letterspaced && (ex >= 3 || lscount.get(&lsk).copied().unwrap_or(0) >= 3))
            || slug.is_some()
            || pageno
        {
            kill.insert(idx);
            // bare page number sitting right next to a print slug
            for j in [idx.wrapping_sub(1), idx + 1] {
                if j < allblocks.len()
                    && allblocks[j].0 == tr
                    && found(&BARE_NUM, &txt(&trees, allblocks[j]))
                    && slug.is_some()
                {
                    kill.insert(j);
                }
            }
        }
    }
    let mut dropped = 0;
    for idx in kill {
        let (tr, el) = allblocks[idx];
        if trees[tr].1.parent(el).is_some() {
            cx.log.push_str(&format!(
                "DROP\t{}\n",
                first_chars(&txt(&trees, (tr, el)), 120)
            ));
            trees[tr].1.remove(el);
            dropped += 1;
        }
    }

    // 2. merge continued sentences across paragraphs (within the same file)
    let mut merged = 0;
    for n in &spine {
        let Some(tr) = tree_of(n) else { continue };
        let d = &mut trees[tr].1;
        let mut bl = blocks(d);
        let mut i = 0;
        while i + 1 < bl.len() {
            let (a, b) = (bl[i], bl[i + 1]);
            let (ta, tb) = (text_of(&d.itertext(a)), text_of(&d.itertext(b)));
            if d.parent(a).is_none()
                || d.parent(b).is_none()
                || ta.is_empty()
                || tb.is_empty()
                || d.previous(b) != Some(a)
            {
                i += 1;
                continue;
            }
            let (fa, fb) = (words(&ta), words(&tb));
            let lasta = fa.last().cloned().unwrap_or_default();
            let firstb = fb.first().cloned().unwrap_or_default();
            let mut glue = "";
            if (ta.ends_with('-') || ta.ends_with('\u{ad}'))
                && pyre::first_islower(&firstb)
                && cx.isword(&format!("{lasta}{firstb}"))
            {
                glue = "dehyph";
            } else if !found(&TERM, &ta)
                && !found(&INDEXY, &ta)
                && clen(&ta) > 25
                && pytext::split(&tb).len() > 3
                && !(clen(&ta) < 70 && clen(&tb) < 70 && !in_run(d, &bl, i))
                && !found(&ENDS_REF, &ta)
                && !found(&HAS_REF, &tb)
                && !found(&LIST_B, &tb)
                && !found(&LIST_A, &ta)
                && pyre::first_islower(&firstb)
                && pyre::first_isalpha(&tb)
            {
                // fragment continuation: "maj" + "ority"
                let joined = format!("{lasta}{firstb}");
                glue = if !firstb.is_empty()
                    && !lasta.is_empty()
                    && cx.isword(&joined)
                    && ((!cx.isword(&firstb) && !cx.isword(&lasta))
                        || (clen(&lasta) == 1
                            && !"aày".contains(lasta.to_lowercase().as_str())
                            && ta.ends_with(&format!(" {lasta}"))))
                {
                    "nospace"
                } else {
                    "space"
                };
            }
            if glue.is_empty() {
                i += 1;
                continue;
            }
            cx.log.push_str(&format!(
                "MERGE[{glue}]\t…{} ¶ {}…\n",
                last_chars(&ta, 70),
                first_chars(&tb, 70)
            ));
            let last = d.nodes[a].children.last().copied();
            let btext = d.nodes[b].text.clone().unwrap_or_default();
            if glue == "dehyph" {
                match last {
                    Some(l) => {
                        let tail = d.nodes[l].tail.clone();
                        if !pytext::strip(tail.as_deref().unwrap_or("")).is_empty() {
                            d.nodes[l].tail =
                                Some(sub(&HYPH_END, tail.as_deref().unwrap_or(""), ""));
                        }
                        let tail = d.nodes[l].tail.clone();
                        if tail.as_deref().is_none_or(|t| pytext::strip(t).is_empty())
                            && let Some(lt) = d.get(l, Slot::Text).filter(|t| !t.is_empty())
                            && let r = lt.trim_end_matches(pytext::is_space)
                            && (r.ends_with('-') || r.ends_with('\u{ad}'))
                            && d.nodes[l].children.is_empty()
                        {
                            let mut r = r.to_string();
                            r.pop();
                            d.set(l, Slot::Text, Some(r));
                        }
                    }
                    None => {
                        d.nodes[a].text =
                            Some(sub(&HYPH_END, d.nodes[a].text.as_deref().unwrap_or(""), ""))
                    }
                }
            } else {
                let sep = if glue == "nospace" { "" } else { " " };
                let (tgt, slot) = match last {
                    Some(l) => (l, Slot::Tail),
                    None => (a, Slot::Text),
                };
                let v = d
                    .get(tgt, slot)
                    .unwrap_or("")
                    .trim_end_matches(pytext::is_space)
                    .to_string()
                    + sep;
                d.set(tgt, slot, Some(v));
            }
            let lead = btext.trim_start_matches(pytext::is_space);
            let (tgt, slot) = match d.nodes[a].children.last() {
                Some(&l) => (l, Slot::Tail),
                None => (a, Slot::Text),
            };
            let v = d.get(tgt, slot).unwrap_or("").to_string() + lead;
            d.set(tgt, slot, Some(v));
            for c in d.nodes[b].children.clone() {
                d.append(a, c);
            }
            d.remove(b);
            bl.remove(i + 1);
            merged += 1;
        }
    }

    // 3. in-paragraph hyphen and ligature repairs on text nodes
    for c in DC_TITLE.captures_iter(opf.as_str()).flatten() {
        let v = &c[1];
        let t = pytext::strip(
            TITLE_SPLIT
                .split(v)
                .next()
                .and_then(Result::ok)
                .unwrap_or(v),
        )
        .to_string();
        if clen(&t) >= 6 {
            let pat = format!(
                r"(?<![\w])\d{{1,4}}\s+{}(?=\s)",
                pyre::py_escape(&t.to_uppercase())
            );
            let r = pyre::compile(&pat)?;
            cx.headrx.push((pat, r));
        }
    }
    let pat = r"(?<![\w])\d{1,4}\s+NOTES(?=\s+[A-Z])".to_string();
    let r = pyre::compile(&pat)?;
    cx.headrx.push((pat, r));
    for (n, d) in trees.iter_mut() {
        for el in d.iter(d.root) {
            if !d.is_element(el)
                || matches!(tag(d, el).as_str(), "pre" | "code" | "script" | "style")
            {
                continue;
            }
            if let Some(v) = d.get(el, Slot::Text).map(str::to_string)
                && !v.is_empty()
            {
                let f = cx.fix_text(&v);
                let nv = cx.strip_heads(&f);
                if nv != v {
                    d.set(el, Slot::Text, Some(nv));
                }
            }
            if let Some(p) = d.parent(el)
                && !matches!(tag(d, p).as_str(), "pre" | "code")
                && let Some(v) = d.get(el, Slot::Tail).map(str::to_string)
                && !v.is_empty()
            {
                let f = cx.fix_text(&v);
                let nv = cx.strip_heads(&f);
                if nv != v {
                    d.set(el, Slot::Tail, Some(nv));
                }
            }
        }
        let i = get(&files, n).unwrap();
        files[i].1 = d.to_bytes();
    }
    std::fs::write(logf, &cx.log)?;
    write_epub(dst, &files)?;
    Ok(vec![
        ("dropped", dropped),
        ("merged", merged),
        ("hyph", cx.hyph),
        ("lig", cx.lig),
        ("head", cx.head),
    ])
}

/// a run of >=3 short consecutive blocks that keep continuing in lowercase = one broken paragraph
fn in_run(d: &Doc, bl: &[usize], i: usize) -> bool {
    let cont = |k: usize| {
        if k + 1 >= bl.len() {
            return false;
        }
        let (ta, tb) = (text_of(&d.itertext(bl[k])), text_of(&d.itertext(bl[k + 1])));
        (1..70).contains(&clen(&ta))
            && !tb.is_empty()
            && !found(&TERM, &ta)
            && pyre::first_islower(&tb)
            && d.previous(bl[k + 1]) == Some(bl[k])
    };
    let mut j = i;
    while j > 0 && cont(j - 1) {
        j -= 1;
    }
    let mut k = i;
    while cont(k) {
        k += 1;
    }
    k - j >= 2
}
