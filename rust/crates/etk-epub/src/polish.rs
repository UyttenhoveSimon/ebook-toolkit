//! Conservative in-text fixes for artifacts that survive in otherwise well-formed EPUBs (port of
//! `epub/polish.py`). Only text nodes change; markup, ids and files are kept. Every change is logged.
//! - page markers left by scanners: `[[74]]`
//! - spaced apostrophes: `won ’ t` -> `won’t`, `l ’ homme` -> `l’homme`
//! - line-break hyphens followed by a space: `cri- teria` -> `criteria`, `par- dessus` -> `par-dessus`
//! - minus signs used as hyphens: `celui−ci` -> `celui-ci`
//! - U+FFFD used throughout a book where an em-dash was lost: `Mike� when` -> `Mike—when`
use crate::xml::{self, Doc, Slot};
use crate::zipfile::{Zip, write_epub};
use etk_core::{pyre, pytext};
use fancy_regex::{Captures, Regex};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::sync::LazyLock;

const SKIP: &[&str] = &["pre", "code", "script", "style"];

fn rx(p: &str) -> Regex {
    pyre::compile(p).unwrap()
}

static WORD: LazyLock<Regex> = LazyLock::new(|| rx(r"[^\W\d_]+"));
static COMPOUND: LazyLock<Regex> = LazyLock::new(|| rx(r"[^\W\d_]+-[^\W\d_]+"));
static PAGE_MARK: LazyLock<Regex> = LazyLock::new(|| rx(r"\s*\[\[\d{1,4}\]\]\s*"));
static APOS_EN: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?<=[^\W\d_]) ([’']) (?=(?:s|t|ll|re|ve|d|m)\b)"));
static APOS_FR: LazyLock<Regex> =
    LazyLock::new(|| rx(r"\b(qu|Qu|[ldjnmcstLDJNMCST])(?: ([’'])\s?|([’']) )(?=[^\W\d_])"));
static HYPH: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"\b([^\W\d_]{2,})- (?!(?:and|or|to|nor|et|ou|und|oder|bis)\b)([a-zà-ÿ]{2,})\b")
});
static MINUS: LazyLock<Regex> = LazyLock::new(|| rx(r"(?<=[^\W\d_])\u2212(?=[^\W\d_])"));
static CONT: LazyLock<Regex> = LazyLock::new(|| rx(r"[^\W\d_](?:\x{FFFD} ?)"));
static DASH: LazyLock<Regex> = LazyLock::new(|| rx(r"(?<=\S)\x{FFFD} ?"));

/// `{word.lower(): count}` for the words seen at least 3 times in DICT_DIR/LANG.txt (`word count` lines)
pub fn load_words(dict_dir: &str, lang: &str) -> HashMap<String, i64> {
    let mut words = HashMap::new();
    let Ok(raw) = std::fs::read(format!("{dict_dir}/{lang}.txt")) else {
        return words;
    };
    // text mode with errors="ignore": universal newlines
    let text = crate::zipfile::decode_ignore(&raw)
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
            words.insert(w.to_lowercase(), c);
        }
    }
    words
}

fn count(rx: &Regex, s: &str) -> usize {
    rx.find_iter(s).flatten().count()
}

/// (element, slot) pairs whose text polish may change, as Python's `nodes()`: comments, PIs and entity
/// references are skipped (tails included), and nothing inside pre/code/script/style
fn nodes(d: &Doc) -> Vec<(usize, Slot)> {
    let mut v = Vec::new();
    for el in d.iter(d.root) {
        if !d.is_element(el) {
            continue;
        }
        if !SKIP.contains(&d.localname(el).to_lowercase().as_str()) {
            v.push((el, Slot::Text));
        }
        if let Some(p) = d.parent(el)
            && !SKIP.contains(&d.localname(p).to_lowercase().as_str())
        {
            v.push((el, Slot::Tail));
        }
    }
    v
}

pub struct Polisher<'a> {
    lang: &'a str,
    dic: HashMap<String, i64>,
    vocab: HashMap<String, i64>,
    hyphenated: HashSet<String>,
    dash_book: bool,
    pub fixes: BTreeMap<String, usize>,
    pub log: Vec<String>,
}

impl Polisher<'_> {
    fn note(&mut self, kind: &str, before: &str, after: &str) {
        *self.fixes.entry(kind.to_string()).or_default() += 1;
        self.log.push(format!("{kind}\t{before}\t{after}\n"));
    }

    fn score(&self, w: &str) -> i64 {
        let w = w.to_lowercase();
        let seen = if w.contains('-') {
            i64::from(self.hyphenated.contains(&w))
        } else {
            self.vocab.get(&w).copied().unwrap_or(0)
        };
        self.dic.get(&w).copied().unwrap_or(0) + 1000 * seen
    }

    /// re.sub with a callback that may note fixes
    fn sub(
        &mut self,
        rx: &Regex,
        t: &str,
        mut f: impl FnMut(&mut Self, &Captures<'_, str>) -> String,
    ) -> String {
        let (mut out, mut last) = (String::new(), 0);
        let caps: Vec<_> = rx.captures_iter(t).flatten().collect();
        for c in &caps {
            let m = c.get(0).unwrap();
            out.push_str(&t[last..m.start()]);
            out.push_str(&f(self, c));
            last = m.end();
        }
        out.push_str(&t[last..]);
        out
    }

    pub fn fix(&mut self, t: &str) -> String {
        let mut t = t.to_string();
        if PAGE_MARK.is_match(&t).unwrap() {
            let ms: Vec<String> = PAGE_MARK
                .find_iter(&t)
                .flatten()
                .map(|m| pytext::strip(m.as_str()).to_string())
                .collect();
            for m in ms {
                self.note("page_marker", &m, "");
            }
            let n = t.len();
            t = pyre::replace_with(&PAGE_MARK, &t, |c| {
                let m = c.get(0).unwrap();
                if m.start() > 0 && m.end() < n {
                    " ".into()
                } else {
                    String::new()
                }
            })
            .0;
        }
        if self.lang == "fr" {
            t = self.sub(&APOS_FR, &t, |s, m| {
                let q = m.get(2).or(m.get(3)).map_or("", |x| x.as_str());
                let out = format!("{}{q}", &m[1]);
                s.note("apostrophe", &m[0], &out);
                out
            });
        } else {
            t = self.sub(&APOS_EN, &t, |s, m| {
                s.note("apostrophe", &m[0], &m[1]);
                m[1].to_string()
            });
        }
        let n = count(&MINUS, &t);
        if n > 0 {
            *self.fixes.entry("minus".into()).or_default() += n;
            t = pyre::replace_with(&MINUS, &t, |_| "-".into()).0;
        }
        t = self.sub(&HYPH, &t, |s, m| {
            // keep the hyphen of an attested compound, else join an attested word, else leave the text alone
            let (a, b) = (&m[1], &m[2]);
            let (comp, joined) = (s.score(&format!("{a}-{b}")), s.score(&format!("{a}{b}")));
            let out = if comp >= 200 && comp >= joined {
                format!("{a}-{b}")
            } else if joined >= 20 {
                format!("{a}{b}")
            } else {
                return m[0].to_string();
            };
            s.note("hyphen", &m[0], &out);
            out
        });
        if self.dash_book && t.contains('\u{FFFD}') {
            t = self.sub(&DASH, &t, |s, m| {
                s.note("dash", &m[0], "—");
                "—".into()
            });
        }
        t
    }
}

/// Apply the fixes to SRC and write DST; returns the fixes by kind (and writes the log to LOGF).
pub fn polish(
    src: &str,
    dst: &str,
    dict_dir: &str,
    lang: &str,
    logf: Option<&str>,
) -> Result<BTreeMap<String, usize>, Box<dyn std::error::Error>> {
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
    let mut docs: Vec<(usize, Doc)> = Vec::new();
    for (k, (n, raw)) in files.iter().enumerate() {
        let low = n.to_lowercase();
        if (low.ends_with(".xhtml") || low.ends_with(".html") || low.ends_with(".htm"))
            && let Ok(d) = xml::parse(raw)
        {
            docs.push((k, d));
        }
    }
    let mut alltext = String::new();
    for (_, d) in &docs {
        for (el, a) in nodes(d) {
            alltext.push_str(d.get(el, a).unwrap_or(""));
        }
    }
    let mut vocab: HashMap<String, i64> = HashMap::new();
    for m in WORD.find_iter(&alltext).flatten() {
        *vocab.entry(m.as_str().to_lowercase()).or_default() += 1;
    }
    let hyphenated = COMPOUND
        .find_iter(&alltext)
        .flatten()
        .map(|m| m.as_str().to_lowercase())
        .collect();
    let n_fffd = alltext.matches('\u{FFFD}').count();
    let dash_book = n_fffd >= 10 && count(&CONT, &alltext) as f64 >= 0.9 * n_fffd as f64;
    let mut p = Polisher {
        lang,
        dic: load_words(dict_dir, lang),
        vocab,
        hyphenated,
        dash_book,
        fixes: BTreeMap::new(),
        log: vec![],
    };
    let mut logw = logf.map(std::fs::File::create).transpose()?;
    for (k, d) in docs.iter_mut() {
        for (el, a) in nodes(d) {
            let Some(v) = d.get(el, a).filter(|v| !v.is_empty()) else {
                continue;
            };
            let nv = p.fix(v);
            if nv != v {
                d.set(el, a, Some(nv));
            }
        }
        files[*k].1 = d.to_bytes();
    }
    if let Some(w) = logw.as_mut() {
        w.write_all(p.log.concat().as_bytes())?;
    }
    write_epub(dst, &files)?;
    Ok(p.fixes)
}
