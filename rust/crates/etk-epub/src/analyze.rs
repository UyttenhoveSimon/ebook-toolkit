//! Linguistic QA of EPUBs: find text that does not read as real sentences (port of `qa/analyze.py`).
use crate::reader::spine_text;
use etk_core::pyjson::dumps;
use etk_core::pyre::compile;
use etk_core::pystr::{self, first, split, strip};
use fancy_regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

macro_rules! rx {
    ($n:ident, $p:expr) => {
        static $n: LazyLock<Regex> = LazyLock::new(|| compile($p).unwrap());
    };
}
rx!(WORD, r"[^\W\d_]+(?:['’][^\W\d_]+)?");
rx!(TERM, r#"[.!?:;…»"”’)\]*]\s*$"#);
rx!(LANGTOK, r"[a-zàâäéèêëîïôöùûüç]+");
rx!(
    SYM,
    r"[~^|{}<>@#\\§¤°]|[a-z][A-Z][a-z]|\b[a-zA-Z]\d|\d[a-zA-Z]{2,}"
);
rx!(SPACED, r"(?:\b\w ){5,}\w\b");
rx!(DIGITS3, r"\d \d \d");
rx!(HYPH, r"([^\W\d_]{2,})- ([a-zà-ÿ]{2,})");
rx!(
    INDEXY,
    r"(\d+[–-]?\d*|[ivxlc]+|see also [^,]+|See [^,]+)\s*$|^\S+(\s\S+){0,6}$"
);
rx!(LOWER_START, r"^[a-zà-ÿ]");
rx!(PAGE_LIST, r",\s*\d+[–-]?\d*\s*$");
rx!(TOKS, r"[^\W\d_]+|\S");
rx!(CAPS3, r"[A-Z]{3,}");
rx!(NUM_CAP, r"^\d+ [A-Z]");

const LANGS: [(&str, &str); 4] = [
    (
        "en",
        "the and of to in that is was he for it with as his on be at by i this had not are but from or have",
    ),
    (
        "fr",
        "le la les de des et est un une que qui dans en du pour pas au sur il elle ne se plus par",
    ),
    (
        "de",
        "der die das und ist nicht ein eine ich sie er zu den mit von sich es auf dem des wir",
    ),
    (
        "it",
        "il di che la per non una sono del della con gli le nel questo anche",
    ),
];

pub type Dicts = HashMap<&'static str, HashSet<String>>;

/// Word lists (count >= 3) of en, fr, de, it in DIR, plus the system English word list.
pub fn load_dicts(dir: &std::path::Path) -> std::io::Result<Dicts> {
    let mut dic = HashMap::new();
    for (lang, _) in LANGS {
        let raw = std::fs::read(dir.join(format!("{lang}.txt")))?;
        let text = String::from_utf8_lossy(&raw)
            .replace('\u{fffd}', "")
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut s = HashSet::new();
        for line in text.split('\n') {
            let line = line.trim_end_matches(pystr::c_isspace);
            let (w, c) = match line.rfind(' ') {
                Some(i) => (&line[..i], &line[i + 1..]),
                None => ("", line),
            };
            if pystr::isdigit(c) && c.parse::<i64>().is_ok_and(|n| n >= 3) {
                s.insert(pystr::lower(w).nfc().collect::<String>());
            }
        }
        dic.insert(lang, s);
    }
    if let Some(p) = etk_core::dicts::system_words() {
        let raw = std::fs::read(p)?;
        let en = dic.get_mut("en").unwrap();
        for l in String::from_utf8_lossy(&raw).lines() {
            en.insert(pystr::lower(strip(l)));
        }
    }
    Ok(dic)
}

pub fn detect_lang(text: &str) -> &'static str {
    let low: String = pystr::lower(text).chars().take(400_000).collect();
    let mut c: HashMap<&str, i64> = HashMap::new();
    for m in LANGTOK.find_iter(&low).flatten() {
        *c.entry(m.as_str()).or_default() += 1;
    }
    let mut best = ("en", -1);
    for (l, words) in LANGS {
        let sc: i64 = words
            .split(' ')
            .map(|w| c.get(w).copied().unwrap_or(0))
            .sum();
        if sc > best.1 {
            best = (l, sc);
        }
    }
    best.0
}

struct Ctx<'a> {
    dic: &'a HashSet<String>,
    voc: HashMap<String, i64>,
}

impl Ctx<'_> {
    fn known(&self, w: &str) -> bool {
        let lw = pystr::lower(w).replace('’', "'");
        if self.dic.contains(&lw) || self.voc.get(&lw).copied().unwrap_or(0) >= 3 {
            return true;
        }
        if lw.contains('\'') {
            return lw
                .split('\'')
                .filter(|p| !p.is_empty())
                .all(|p| self.dic.contains(p) || p.chars().count() <= 2);
        }
        false
    }
}

fn all<'t>(r: &Regex, s: &'t str) -> Vec<&'t str> {
    r.find_iter(s).flatten().map(|m| m.as_str()).collect()
}

fn found(r: &Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn tail(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    c[c.len().saturating_sub(n)..].iter().collect()
}

/// Insertion-ordered counter (Python's Counter / dict order).
#[derive(Default)]
struct Counter {
    order: Vec<String>,
    n: HashMap<String, i64>,
}

impl Counter {
    fn add(&mut self, k: &str) {
        match self.n.get_mut(k) {
            Some(v) => *v += 1,
            None => {
                self.order.push(k.to_string());
                self.n.insert(k.to_string(), 1);
            }
        }
    }
    fn most_common(&self, k: usize) -> Vec<(String, i64)> {
        let mut v: Vec<(String, i64)> = self.order.iter().map(|w| (w.clone(), self.n[w])).collect();
        v.sort_by_key(|x| -x.1);
        v.truncate(k);
        v
    }
}

/// (metrics, report text) of one EPUB; the report is empty for errors and tiny books
pub fn analyse(path: &str, dicts: &Dicts) -> (Map<String, Value>, String) {
    let mut m = Map::new();
    let blocks = match spine_text(path) {
        Ok(b) => b,
        Err(e) => {
            m.insert("error".into(), json!(head(&e.to_string(), 200)));
            return (m, String::new());
        }
    };
    let paras: Vec<String> = blocks
        .into_iter()
        .filter(|b| b.0 != "h" && b.0 != "pre")
        .map(|b| b.1)
        .collect();
    let alltext = paras.join(" ");
    let nchars = alltext.chars().count();
    if nchars < 2000 {
        m.insert("tiny".into(), json!(true));
        m.insert("chars".into(), json!(nchars));
        return (m, String::new());
    }
    let lang = detect_lang(&alltext);
    let mut voc = HashMap::new();
    for w in all(&WORD, &alltext) {
        *voc.entry(pystr::lower(w)).or_insert(0) += 1;
    }
    let cx = Ctx {
        dic: &dicts[lang],
        voc,
    };
    let dic = cx.dic;
    let mut flags = Counter::default();
    let mut samples: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let (mut n_tok, mut n_unk) = (0usize, 0usize);
    let mut unk_words = Counter::default();
    let mut add = |kind: &str, txt: &str, ctx: String| {
        flags.add(kind);
        samples
            .entry(kind.into())
            .or_default()
            .push((head(txt, 400), ctx));
    };
    for (i, p) in paras.iter().enumerate() {
        let words = all(&WORD, p);
        let lower: Vec<&str> = words
            .iter()
            .copied()
            .filter(|w| w.chars().count() >= 3 && first(w, pystr::c_islower))
            .collect();
        let unk: Vec<&str> = lower.iter().copied().filter(|w| !cx.known(w)).collect();
        n_tok += lower.len();
        n_unk += unk.len();
        for w in &unk {
            unk_words.add(&pystr::lower(w));
        }
        for w in &unk {
            let lw = pystr::lower(w);
            if w.chars().count() >= 3
                && "abcdefghijklmnopqrstuvwxyzéèàçô"
                    .chars()
                    .any(|c| dic.contains(&format!("{c}{lw}")) && w.chars().count() + 1 >= 5)
                && words.first() == Some(w)
            {
                add("missing_initial", w, head(p, 150));
            }
        }
        // garbage paragraph: many unknown words or symbol soup
        let sym = SYM.find_iter(p).flatten().count();
        let np = p.chars().count();
        if (lower.len() >= 6 && unk.len() as f64 / lower.len() as f64 > 0.2)
            || (np > 30 && sym as f64 / split(p).len().max(1) as f64 > 0.25)
        {
            add("garbled", p, String::new());
        }
        // letter-spaced text "T H E  L I T T L E"
        if found(&SPACED, p) && !found(&DIGITS3, p) {
            add("spaced", p, String::new());
        }
        // broken hyphenation "exam- ple" where join is a word
        for c in HYPH.captures_iter(p.as_str()).flatten() {
            let (a, b) = (&c[1], &c[2]);
            if cx.known(&format!("{a}{b}")) && !cx.known(b) {
                add("hyphen_split", &format!("{a}- {b}"), head(p, 200));
            }
        }
        // glued words (unknown token that splits into two known words)
        for w in &unk {
            let ch: Vec<char> = w.chars().collect();
            if ch.len() >= 8 {
                for k in 3..ch.len() - 2 {
                    let (x, y): (String, String) =
                        (ch[..k].iter().collect(), ch[k..].iter().collect());
                    if dic.contains(&pystr::lower(&x))
                        && dic.contains(&pystr::lower(&y))
                        && ch.len() - k >= 3
                    {
                        add("glued", w, head(p, 200));
                        break;
                    }
                }
            }
        }
        // sentence broken across paragraphs (ignore indexes, glossaries, lists)
        if i + 1 < paras.len()
            && np > 20
            && !found(&TERM, p)
            && found(&LOWER_START, &paras[i + 1])
            && !p.ends_with([',', '-', '—', '–'])
        {
            let nx = &paras[i + 1];
            if found(&INDEXY, p) || found(&PAGE_LIST, nx) || split(nx).len() <= 3 {
                add(
                    "para_break_list",
                    &format!("{} ¶ {}", tail(p, 80), head(nx, 80)),
                    String::new(),
                );
            } else {
                add(
                    "para_break",
                    &format!("{} ¶ {}", tail(p, 120), head(nx, 120)),
                    String::new(),
                );
            }
        }
        // lost ligatures / letters inside words: "bil s" -> "bills", "dif erent" -> "different"
        let toks = all(&TOKS, p);
        for (j, a_) in toks.iter().enumerate() {
            let b_ = toks.get(j + 1).copied().unwrap_or("");
            if !first(a_, pystr::c_isalpha) || cx.known(a_) || a_.chars().count() < 2 {
                continue;
            }
            let bb = if first(b_, pystr::c_isalpha) { b_ } else { "" };
            for ins in ["l", "ll", "f", "ff", "fi", "fl", "ffi", "t", "tt"] {
                let cand = pystr::lower(&format!("{a_}{ins}{bb}"));
                if cand.chars().count() >= 4
                    && dic.contains(&cand)
                    && (bb.is_empty() || !cx.known(bb) || bb.chars().count() <= 2)
                {
                    add("lig_loss", &format!("{a_} {bb} -> {cand}"), head(p, 160));
                    break;
                }
            }
        }
        // very long paragraph (merged paragraphs)
        if np > 6000 {
            add("huge_para", &head(p, 300), String::new());
        }
    }
    // repeated phrases inside body text (running heads glued into prose)
    let mut grams = Counter::default();
    for p in &paras {
        let ws = split(p);
        for k in 0..ws.len().saturating_sub(3) {
            let g = ws[k..k + 4].join(" ");
            if found(&CAPS3, &g) || found(&NUM_CAP, &g) {
                grams.add(&g);
            }
        }
    }
    for (g, c) in grams.most_common(5) {
        if c >= 12 && (paras.iter().filter(|p| strip(p) == g).count() as f64) < c as f64 * 0.5 {
            add("repeated_head", &format!("{c}x {g}"), String::new());
        }
    }
    let rate: f64 = format!("{:.4}", n_unk as f64 / n_tok.max(1) as f64)
        .parse()
        .unwrap();
    m.insert("lang".into(), json!(lang));
    m.insert("paras".into(), json!(paras.len()));
    m.insert("words".into(), json!(split(&alltext).len()));
    m.insert("unk_rate".into(), json!(rate));
    for k in &flags.order {
        m.insert(k.clone(), json!(flags.n[k]));
    }
    m.insert(
        "top_unknown".into(),
        json!(
            unk_words
                .most_common(25)
                .into_iter()
                .map(|x| x.0)
                .collect::<Vec<_>>()
        ),
    );
    let mut rep = vec![
        format!("== {path}"),
        dumps(&Value::Object(m.clone()), false, None),
    ];
    for k in &flags.order {
        let mut v = samples[k].clone();
        rep.push(format!("--- {k} ({})", flags.n[k]));
        if v.len() > 30 {
            let step = v.len() as f64 / 30.0;
            v = (0..30)
                .map(|i| v[(i as f64 * step) as usize].clone())
                .collect();
        }
        for (t, ctx) in v {
            rep.push(
                format!("  • {t}")
                    + &if ctx.is_empty() {
                        String::new()
                    } else {
                        format!("   [ctx: {ctx}]")
                    },
            );
        }
    }
    // a few paragraphs for human reading (Python seeds this with hash(path), which changes every run;
    // here the seed is fixed so reports are reproducible)
    let longp: Vec<&String> = paras.iter().filter(|p| p.chars().count() > 200).collect();
    rep.push("--- random_sample".into());
    let mut seed = path.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    });
    let mut pool: Vec<usize> = (0..longp.len()).collect();
    for _ in 0..3.min(longp.len()) {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let i = pool.remove((seed % pool.len() as u64) as usize);
        rep.push(format!("  • {}", head(longp[i], 700)));
    }
    (m, rep.join("\n"))
}

static BID: LazyLock<Regex> = LazyLock::new(|| compile(r"\((\d+)\)/[^/]+$").unwrap());
static NONWORD: LazyLock<Regex> = LazyLock::new(|| compile(r"\W").unwrap());

/// `glob(f"{lib}/*/*/*.epub")`, sorted
fn library_epubs(lib: &str) -> Vec<String> {
    let list = |d: &std::path::Path, dirs: bool| -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .filter(|p| p.is_dir() == dirs)
            .collect();
        v.sort();
        v
    };
    let mut out = vec![];
    for a in list(std::path::Path::new(lib), true) {
        for b in list(&a, true) {
            for f in list(&b, false) {
                if f.extension().is_some_and(|e| e == "epub") {
                    out.push(f.to_string_lossy().into_owned());
                }
            }
        }
    }
    out.sort();
    out
}

/// Analyse every EPUB of a Calibre library: OUT/<bookid>.txt and OUT/summary.json; returns the book count.
pub fn analyze_library(
    lib: &str,
    out: &str,
    dict: &std::path::Path,
    jobs: usize,
) -> Result<usize, Box<dyn std::error::Error>> {
    let dicts = load_dicts(dict)?;
    std::fs::create_dir_all(out)?;
    let files = library_epubs(lib.trim_end_matches('/'));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut results: Vec<(usize, Map<String, Value>, String)> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..jobs.max(1))
            .map(|_| {
                s.spawn(|| {
                    let mut r = vec![];
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let Some(f) = files.get(i) else { break };
                        let (m, rep) = analyse(f, &dicts);
                        r.push((i, m, rep));
                    }
                    r
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    results.sort_by_key(|r| r.0);
    let mut summary = Map::new();
    for (i, m, rep) in results {
        let path = &files[i];
        let bid = match BID.captures(path.as_str()).ok().flatten() {
            Some(c) => c[1].to_string(),
            None => {
                let t: String = {
                    let c: Vec<char> = path.chars().collect();
                    c[c.len().saturating_sub(40)..].iter().collect()
                };
                NONWORD.replace_all(&t, "_").into_owned()
            }
        };
        let mut e = Map::new();
        e.insert("path".into(), json!(path));
        e.extend(m);
        summary.insert(bid.clone(), Value::Object(e));
        if !rep.is_empty() {
            std::fs::write(format!("{out}/{bid}.txt"), rep)?;
        }
    }
    let n = summary.len();
    std::fs::write(
        format!("{out}/summary.json"),
        dumps(&Value::Object(summary), false, Some(0)),
    )?;
    Ok(n)
}
