//! Builder: analyse a PDF (fonts, furniture, scans) and assemble paragraphs, headings, notes and figures
//! (port of `pdf/builder.py`).
use crate::constants::{CAPTION, GLOSS, LISTSTART};
use crate::extract::{PLine, norm_key, page_lines};
use crate::layout::{Cache, Pg, RotMap, figure_regions, scan_images};
#[cfg(feature = "mupdf")]
use crate::mu;
use crate::ocrfix::{CONF, load_dict};
use crate::pdf::{Doc, Page};
use crate::py::*;
use crate::text::wordy;
use crate::types::{Rect, Res};
use std::collections::{HashMap, HashSet};

re!(
    SLUG,
    rx,
    r"\.indd\b|^\s*\d{1,2}/\d{1,2}/\d{2,4}\s+\d{1,2}:\d{2}(:\d{2})?\s*([AP]M)?\s*$"
);
const HEAD_END: [&str; 26] = [
    "the", "a", "an", "of", "to", "and", "or", "in", "on", "for", "with", "by", "at", "as", "that",
    "le", "la", "les", "de", "des", "du", "et", "un", "une", "der", "die",
];
const HEAD_END2: [&str; 2] = ["das", "und"];

re!(HL_STRIP, rx, r"^\[?\d{1,4}\]?\s+|\s+\[?\d{1,4}\]?$");
re!(ALPHAWORD, rx, r"[^\W\d_]+");
re!(HL_BAD, rx, r#"[“”"]|[.;!?]\s+\S"#);

/// Could this line (folio stripped) be a running head? Not if it reads like a piece of a sentence.
pub fn headlike(t: &str) -> bool {
    let core = sub(&HL_STRIP, "", strip(t));
    let low = core.to_lowercase();
    let words: Vec<&str> = ALPHAWORD
        .find_iter(&low)
        .flatten()
        .map(|m| m.as_str())
        .collect();
    let nc = core.matches(',').count();
    !core.is_empty()
        && !first(&core, pystr::c_islower)
        && !found(&HL_BAD, &core)
        && !words
            .last()
            .is_some_and(|w| HEAD_END.contains(w) || HEAD_END2.contains(w))
        && nc <= 1
        && !(nc > 0 && split(&core).len() > 5)
}

const ROMAN: &str =
    r"(?:(?=[ivx]{2})x{0,3}(?:ix|iv|v?i{0,3})|(?=[IVX]{2})X{0,3}(?:IX|IV|V?I{0,3})|i|v|x)";
re!(NOTE_MARK, rxs, r"\s*([|?*†‡°¹²³⁴⁵⁶⁷⁸⁹]|\(?\d{1,3}[).]?\s)");

re!(LIG_BROKEN, rx, r"(?:\w|\b)(?:ffi|ffl|fi|fl|ff) [a-z]");
re!(LIG_OK, rx, r"\w*(?:fi|fl|ff)\w+");
re!(APO_BROKEN, rx, r"\w ['’] (?:s|t|ll|re|ve|d|m)\b");
re!(PUNC_BROKEN, rx, r"\w [,.”)] |[“(] \w|\w - \w");
re!(P1, rx, r"(?<=\w) (?=[,.;:”)?!%])");
re!(P2, rx, r"(?<=[“($]) (?=\S)");
re!(P3, rx, r"(?<=[\w.,!?’]) (?=[”)])");
re!(P4, rx, r"(?<=\w) - (?=\w)");
re!(LIGFIX, rx, r"(\w|\b)(ffi|ffl|fi|fl|ff) (?=[a-z])");
re!(APOFIX, rx, r"(\w) (['’]) (?=(?:s|t|ll|re|ve|d|m)\b)");
re!(PAIR, rx, r"([^\W\d_]+) (?=([^\W\d_]+))");
re!(PAIR2, rx, r"([^\W\d_]+) ([^\W\d_]+)");
re!(ONLY_NUM, rxf, r"\d{1,4}");
re!(
    ROMAN_EDGE,
    rx,
    r"(?i)^\[[ivxlc]{1,7}\]\s+\S|\S\s+\[[ivxlc]{1,7}\]$"
);
re!(NUM_HEAD, rxs, r"^\[?(\d{1,4})\]?\s+\S");
re!(NUM_TAIL, rx, r"\S\s+\[?(\d{1,4})\]?$");
re!(K2A, rx, r"^([ivxlc]+|\d+)\b|\b([ivxlc]+|\d+)$");
re!(K2B, rx, r"[\d\[\]()\s.:·|–—\-_*/]+");
re!(
    HW,
    rxs,
    r"^(chapter|chapitre|kapitel|part|partie|section|livre|book|lesson|lektion|day|jour|figure|table|tableau|exhibit|notes?|index|contents|sommaire)$"
);
re!(WORD2, rx, r"[^\W\d_]{2,}");
re!(VOWEL_LOW, rx, r"[aeiouyàâéèêëîïôöûü]");
re!(SHORTTOKEN, rxf, r"\W*\w{1,4}\W*");
re!(MARGIN_NUM, rxf, r"\d{1,3}");
re!(FOLIO, rxf, r"[\divxlcIVXLC\-–—. ]{1,10}");
re!(ROMAN_HEAD, rxs, &format!(r"^{ROMAN}\s+\S"));
re!(ROMAN_TAIL, rx, &format!(r"\S\s+{ROMAN}$"));
re!(HK1, rx, r"(?i)^\[?(\d{1,4}|[ivxlc]{1,7})\]?\s+");
re!(HK2, rx, r"(?i)\s+\[?(\d{1,4}|[ivxlc]{1,7})\]?$");
re!(LEADNUM, rx, r"^[\d.,]+\s*");
re!(SENTENCE_IN, rx, r"\w{2,}\. [A-Z]");
re!(OCRWORD, rx, r"(?<![\w/@.])[^\W\d_]+(?![\w/@])");
re!(HYPH_END, rx, r"\w[-\u00ad]$");
re!(UNHYPH, rx, r"([^\W\d_]{2,})[-\u00ad] ([a-zà-ÿ]{2,})");
re!(TAGS, rx, r"<[^>]+>");
re!(LASTWORD_DOT, rx, r"([^\W\d_]+)[.·,]$");
re!(FIRSTWORD, rxs, r"[^\W\d_]+");
re!(ENDS_ALPHA, rx, r"[^\W\d_]$");
re!(LASTWORD, rx, r"([^\W\d_]+)$");
re!(ENDS_ALPHA_HYPH, rx, r"[^\W\d_]-$");

fn k2(t: &str) -> String {
    let t = sub(&K2A, "", &strip(t).to_lowercase());
    sub(&K2B, "", &t)
}

pub fn head_key(t: &str) -> String {
    let t = sub(&HK1, "", strip(t));
    let t = sub(&HK2, "", &t);
    t.to_lowercase()
}

const FUNC_TERMINAL3: [char; 3] = ['.', '!', '?'];

/// a monospace line: (page, x0, y0, width, size, text)
type CodeLine = (usize, f64, f64, f64, f64, String);
/// a rendered figure, None when blank
type Png = Option<Vec<u8>>;

/// Text in a paragraph being assembled (Python: the `para` dict).
struct Para {
    text: String,
    cls: &'static str,
    code: Option<Vec<CodeLine>>,
}

struct Note {
    text: String,
    page: usize,
    x0: f64,
    x1: f64,
    y1: f64,
    last: String,
}

/// the previous line (Python: `dict(l, page=pno[, lvl=lvl])`)
struct Prev {
    l: PLine,
    page: usize,
    lvl: u8,
}

pub struct Builder<'a> {
    doc: &'a Doc,
    lang: String,
    pub images: Vec<(String, Vec<u8>)>,
    pub pages: Vec<Vec<PLine>>,
    pub rects: Vec<Rect>,
    cache: Cache,
    pub body: f64,
    /// no text at all: Python's body is then the int 10
    pub body_default: bool,
    pub scanned_doc: bool,
    vocab: Counter<String>,
    pub running: HashSet<String>,
    heads: HashSet<String>,
    edge_ids: HashSet<usize>,
    continued: HashSet<usize>,
    good_offs: HashSet<i64>,
    pleft: Vec<f64>,
    pright: Vec<f64>,
    code_ok: bool,
    note_zone: HashMap<usize, f64>,
    figs: HashMap<usize, Vec<(Rect, Png)>>,
    ocr_cache: HashMap<String, String>,
}

fn count(r: &Regex, s: &str) -> usize {
    r.find_iter(s).flatten().count()
}

impl<'a> Builder<'a> {
    pub fn new(doc: &'a Doc, lang: &str) -> Builder<'a> {
        Builder {
            doc,
            lang: lang.to_string(),
            images: vec![],
            pages: vec![],
            rects: vec![],
            cache: Cache::default(),
            body: 10.0,
            body_default: true,
            scanned_doc: false,
            vocab: Counter::default(),
            running: HashSet::new(),
            heads: HashSet::new(),
            edge_ids: HashSet::new(),
            continued: HashSet::new(),
            good_offs: HashSet::new(),
            pleft: vec![],
            pright: vec![],
            code_ok: true,
            note_zone: HashMap::new(),
            figs: HashMap::new(),
            ocr_cache: HashMap::new(),
        }
    }

    fn pg<'b>(&'b self, page: &'b Page<'b>, pno: usize) -> Pg<'b> {
        Pg {
            page,
            pno,
            rect: self.rects[pno],
            cache: &self.cache,
        }
    }

    fn mergeable(&self, a: &str, b: &str) -> bool {
        let v = &self.vocab;
        v.get(&a.to_lowercase()) <= 2
            && v.get(&b.to_lowercase()) <= 2
            && v.get(&format!("{a}{b}").to_lowercase()) >= 2
            && first(b, pystr::c_islower)
    }

    pub fn analyse(&mut self) -> Res<()> {
        let n = self.doc.page_count()?;
        let (mut sizes, mut prose, mut tops) = (
            Counter::<FKey>::default(),
            Counter::<FKey>::default(),
            Counter::<String>::default(),
        );
        for pno in 0..n {
            let page = self.doc.page(pno)?;
            let lines = page_lines(&page)?;
            let rect = page.bound();
            let h = rect.height();
            for l in &lines {
                sizes.add(FKey(l.size), len(&l.text) as i64);
                if !l.mono {
                    prose.add(FKey(l.size), len(&l.text) as i64);
                }
                if l.bbox.y1 < h * 0.09 || l.bbox.y0 > h * 0.91 {
                    tops.add(norm_key(&l.text), 1);
                }
            }
            self.pages.push(lines);
            self.rects.push(rect);
        }
        if !prose.is_empty() && prose.total() as f64 >= 0.2 * sizes.total() as f64 {
            sizes = prose;
        }
        self.body = sizes.most_common().map_or(10.0, |k| k.0);
        self.body_default = sizes.is_empty();
        let mut nsc = 0;
        for pno in 0..n {
            let page = self.doc.page(pno)?;
            nsc += !scan_images(&self.pg(&page, pno), &self.pages[pno])?.is_empty() as usize;
        }
        self.scanned_doc = nsc as f64 > 0.5 * n as f64;
        let alltxt: Vec<&str> = self
            .pages
            .iter()
            .flatten()
            .map(|l| l.text.as_str())
            .collect();
        let alltxt = alltxt.join(" ");
        let lig_broken = count(&LIG_BROKEN, &alltxt);
        let lig_ok = count(&LIG_OK, &alltxt);
        let apo_broken = count(&APO_BROKEN, &alltxt);
        let (fix_lig, fix_apo) = (
            lig_broken > 20 && lig_broken as f64 > 0.3 * lig_ok as f64,
            apo_broken > 20,
        );
        let punc_broken = count(&PUNC_BROKEN, &alltxt);
        let fix_punc =
            self.lang != "fr" && punc_broken as f64 > 30f64.max(len(&alltxt) as f64 / 2000.0);
        if fix_punc {
            for l in self.pages.iter_mut().flatten() {
                let t = sub(&P1, "", &l.text);
                let t = sub(&P2, "", &t);
                let t = sub(&P3, "", &t);
                l.text = sub(&P4, "-", &t);
            }
        }
        if fix_lig || fix_apo {
            for l in self.pages.iter_mut().flatten() {
                let mut t = l.text.clone();
                if fix_lig {
                    t = sub(&LIGFIX, r"\1\2", &t);
                }
                if fix_apo {
                    t = sub(&APOFIX, r"\1\2", &t);
                }
                l.text = t;
            }
        }
        let mut vocab = Counter::default();
        for l in self.pages.iter().flatten() {
            for m in ALPHAWORD.find_iter(&l.text).flatten() {
                vocab.add(m.as_str().to_lowercase(), 1);
            }
        }
        self.vocab = vocab;
        let mut pairs = 0;
        for l in self.pages.iter().flatten() {
            for c in PAIR.captures_iter(l.text.as_str()).flatten() {
                if self.mergeable(&c[1], &c[2]) {
                    pairs += 1;
                }
            }
        }
        if pairs > 30 {
            let mut pages = std::mem::take(&mut self.pages);
            for l in pages.iter_mut().flatten() {
                l.text = pyre::replace_with(&PAIR2, &l.text, |m| {
                    if self.mergeable(&m[1], &m[2]) {
                        format!("{}{}", &m[1], &m[2])
                    } else {
                        m[0].to_string()
                    }
                })
                .0;
            }
            self.pages = pages;
        }
        self.running = tops
            .items()
            .filter(|(_, c)| *c as f64 >= 3f64.max(n as f64 * 0.08))
            .map(|(k, _)| k.clone())
            .collect();
        let mut hk = Counter::default();
        for (pno, lines) in self.pages.iter().enumerate() {
            let h = self.rects[pno].height();
            for l in lines {
                if l.bbox.y1 < h * 0.09 || l.bbox.y0 > h * 0.91 {
                    hk.add(head_key(&l.text), 1);
                }
            }
        }
        self.heads = hk
            .items()
            .filter(|(k, c)| *c >= 3 && len(k) > 3)
            .map(|(k, _)| k.clone())
            .collect();
        // running heads sitting below the 9% band: first/last line carrying the page number
        let mut offs = Counter::<i64>::default();
        let mut cand: Vec<(usize, usize, i64)> = vec![];
        for (pno, lines) in self.pages.iter().enumerate() {
            for l in lines.iter().filter(|l| found(&SLUG, &l.text)) {
                self.edge_ids.insert(l.id);
            }
            let mut ys: Vec<&PLine> = lines
                .iter()
                .filter(|l| !self.edge_ids.contains(&l.id))
                .collect();
            ys.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
            if ys.is_empty() {
                continue;
            }
            for l in [ys[0], ys[ys.len() - 1]] {
                let t = strip(&l.text);
                if found(&ONLY_NUM, t) || (len(&l.text) < 100 && found(&ROMAN_EDGE, t)) {
                    self.edge_ids.insert(l.id);
                    continue;
                }
                let m = group(&NUM_HEAD, t, 1).or_else(|| group(&NUM_TAIL, t, 1));
                if let Some(m) = m {
                    let o = pno as i64 - pyint(&m);
                    offs.add(o, 1);
                    cand.push((pno, l.id, o));
                }
            }
        }
        // repeated short lines among the first/last 3 lines of pages
        let mut c2 = Counter::<String>::default();
        let mut cands2: Vec<(usize, String)> = vec![];
        for lines in &self.pages {
            let mut ys: Vec<&PLine> = lines.iter().collect();
            ys.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
            let ends: Vec<&PLine> = ys
                .iter()
                .take(3)
                .chain(ys.iter().skip(ys.len().saturating_sub(3)))
                .copied()
                .collect();
            for l in &ends {
                if len(&l.text) < 90 && l.size < self.body * 1.25 {
                    let k = k2(&l.text);
                    if len(&k) >= 8 && !found(&HW, &k) {
                        cands2.push((l.id, k));
                    }
                }
            }
            let ks: HashSet<String> = ends.iter().map(|l| k2(&l.text)).collect();
            for k in ks {
                c2.add(k, 1);
            }
        }
        let rk: HashSet<String> = c2
            .items()
            .filter(|(_, c)| *c as f64 >= 4f64.max(n as f64 * 0.04))
            .map(|(k, _)| k.clone())
            .collect();
        for (id, k) in &cands2 {
            if rk.contains(k) {
                self.edge_ids.insert(*id);
            }
        }
        // top-of-page short line followed by a lowercase continuation = running head
        for (pno, lines) in self.pages.iter().enumerate() {
            let mut ys: Vec<&PLine> = lines.iter().filter(|l| l.hz()).collect();
            ys.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
            if ys.len() < 3 {
                continue;
            }
            let (l0, l1) = (ys[0], ys[1]);
            if l0.bbox.y1 < self.rects[pno].height() * 0.13
                && split(&l0.text).len() <= 8
                && !ends_terminal(&l0.text)
                && l0.size <= self.body * 1.15
                && first(&l1.text, pystr::c_islower)
                && headlike(&l0.text)
                && l0.bbox.width() < 0.8 * l1.bbox.width()
                && l1.bbox.y0 - l0.bbox.y1 > -1.0
            {
                self.edge_ids.insert(l0.id);
            }
        }
        // lines whose sentence continues on the next line of the page are body text
        for lines in &self.pages {
            let mut ys: Vec<&PLine> = lines.iter().filter(|l| l.hz()).collect();
            ys.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
            for w in ys.windows(2) {
                let (a, b) = (w[0], w[1]);
                let gap = b.bbox.y0 - a.bbox.y1;
                if first(&b.text, pystr::c_islower)
                    && !ends_terminal(a.text.trim_end_matches(pystr::c_isspace))
                    && 0.0 < gap
                    && gap < 2.0 * self.body
                    && (b.bbox.x0 - a.bbox.x0).abs() < 4.0 * self.body
                {
                    self.continued.insert(a.id);
                }
            }
        }
        if self.scanned_doc {
            let longk: Vec<&String> = rk.iter().filter(|k| len(k) >= 10).collect();
            for (pno, lines) in self.pages.iter().enumerate() {
                let mut ys: Vec<&PLine> = lines.iter().collect();
                ys.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
                let hh = self.rects[pno].height();
                let mut seen = HashSet::new();
                let pick: Vec<&PLine> = ys
                    .iter()
                    .take(5)
                    .chain(ys.iter().skip(ys.len().saturating_sub(5)))
                    .chain(
                        ys.iter()
                            .filter(|l| l.bbox.y1 < hh * 0.13 || l.bbox.y0 > hh * 0.9),
                    )
                    .copied()
                    .filter(|l| seen.insert(l.id))
                    .collect();
                for l in pick {
                    if self.continued.contains(&l.id) {
                        continue;
                    }
                    let kk = k2(&l.text);
                    let real: usize = WORD2
                        .find_iter(&l.text)
                        .flatten()
                        .map(|m| m.as_str())
                        .filter(|w| {
                            found(&VOWEL_LOW, &w.to_lowercase())
                                && (islower(w) || isupper(w) || istitle(w))
                        })
                        .map(len)
                        .sum();
                    let nospace = len(&l.text.replace(' ', ""));
                    let noise = ((!wordy(&l.text) && (real as f64) < 0.5 * nospace as f64)
                        || found(&SHORTTOKEN, &l.text))
                        && len(&l.text) < 40;
                    let repeated = longk
                        .iter()
                        .any(|k| kk.contains(k.as_str()) && len(&kk) <= len(k) + 12)
                        && len(&l.text) < 120;
                    if noise || repeated {
                        self.edge_ids.insert(l.id);
                    }
                }
            }
        }
        let mut good: HashSet<i64> = offs
            .items()
            .filter(|(_, c)| *c as f64 >= 3f64.max(n as f64 * 0.05))
            .map(|(o, _)| *o)
            .collect();
        let extra: Vec<i64> = good.iter().flat_map(|o| [o - 1, o + 1]).collect();
        good.extend(extra);
        self.good_offs = good;
        let byid: HashMap<usize, &PLine> = self.pages.iter().flatten().map(|l| (l.id, l)).collect();
        for (_, id, o) in &cand {
            let l = byid[id];
            let note = l.size < self.body * 0.85
                && split(&l.text).len() > 6
                && ends_terminal(l.text.trim_end_matches(pystr::c_isspace));
            if self.good_offs.contains(o) && len(&l.text) < 100 && !note {
                self.edge_ids.insert(*id);
            }
        }
        // left margin of body text, to detect paragraph indents
        let mut xs = Counter::<i64>::default();
        let mut xr = Counter::<i64>::default();
        for l in self.pages.iter().flatten() {
            if (l.size - self.body).abs() < 0.6 {
                xs.add(pyround(l.bbox.x0), 1);
                xr.add(pyround(l.bbox.x1), 1);
            }
        }
        let left = xs.most_common().map_or(0.0, |x| x as f64);
        let right = xr.most_common().map_or(1e9, |x| x as f64);
        for lines in &self.pages {
            let bl: Vec<&PLine> = lines
                .iter()
                .filter(|l| (l.size - self.body).abs() < 0.6f64.max(self.body * 0.1))
                .collect();
            if bl.len() >= 5 {
                let mut a = Counter::<i64>::default();
                let mut b = Counter::<i64>::default();
                for l in &bl {
                    a.add(pyround(l.bbox.x0), 1);
                    b.add(pyround(l.bbox.x1), 1);
                }
                self.pleft.push(a.most_common().unwrap() as f64);
                self.pright.push(b.most_common().unwrap() as f64);
            } else {
                self.pleft.push(left);
                self.pright.push(right);
            }
        }
        let nlines: usize = self.pages.iter().map(|p| p.len()).sum();
        let nmono = self.pages.iter().flatten().filter(|l| l.mono).count();
        self.code_ok = !self.scanned_doc && (nmono as f64) < 0.8 * nlines.max(1) as f64;
        if self.scanned_doc {
            for (pno, lines) in self.pages.iter().enumerate() {
                let mut ys: Vec<&PLine> = lines.iter().filter(|l| l.hz()).collect();
                ys.sort_by(|a, b| a.bbox.y0.partial_cmp(&b.bbox.y0).unwrap());
                let mut steps: Vec<f64> = ys
                    .windows(2)
                    .map(|w| w[1].bbox.y0 - w[0].bbox.y0)
                    .filter(|&d| 0.0 < d && d < 3.0 * self.body)
                    .collect();
                if steps.len() < 5 {
                    continue;
                }
                steps.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let pitch = steps[steps.len() / 2];
                let hh = self.rects[pno].height();
                for w in ys.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    if b.bbox.y0 > hh * 0.55
                        && b.bbox.y0 - a.bbox.y0 > 2.2 * pitch
                        && b.size < self.body * 0.97
                        && found(&NOTE_MARK, &b.text)
                        && split(&b.text).len() >= 2
                    {
                        self.note_zone.insert(pno, b.bbox.y0 - 0.5);
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn in_note_zone(&self, l: &PLine, pno: usize) -> bool {
        self.note_zone
            .get(&pno)
            .is_some_and(|&z| l.bbox.y0 >= z && split(&l.text).len() >= 2)
    }

    pub fn is_furniture(&self, l: &PLine, h: f64, pno: usize) -> bool {
        let t = strip(&l.text);
        if self.in_note_zone(l, pno) {
            return false;
        }
        if self.edge_ids.contains(&l.id) {
            return true;
        }
        if found(&MARGIN_NUM, t)
            && (l.bbox.x1 < self.pleft[pno] - 1.0
                || l.bbox.x0 > self.pright[pno] + 1.0
                || l.size < self.body * 0.8)
        {
            return true;
        }
        if !(l.bbox.y1 < h * 0.09 || l.bbox.y0 > h * 0.91) {
            return false;
        }
        if self.running.contains(&norm_key(t)) || self.heads.contains(&head_key(t)) {
            return true;
        }
        if l.bbox.y0 > h * 0.5
            && l.size < self.body * 0.85
            && split(t).len() > 6
            && ends_terminal(t)
        {
            return false;
        }
        if found(&FOLIO, t) {
            return true;
        }
        if self.continued.contains(&l.id) {
            return false;
        }
        let m = group(&NUM_HEAD, t, 1).or_else(|| group(&NUM_TAIL, t, 1));
        if let Some(m) = m {
            if !headlike(t) {
                return false;
            }
            if !self.good_offs.is_empty() {
                let n = pno as i64 - pyint(&m);
                return (self.good_offs.iter().any(|o| (n - o).abs() <= 2) && len(t) < 120)
                    || len(t) < 30;
            }
            return split(t).len() <= 8 && !t.ends_with('.');
        }
        if found(&ROMAN_HEAD, t) || found(&ROMAN_TAIL, t) {
            return len(t) < 120 && !t.ends_with('.');
        }
        false
    }

    pub fn heading_level(&self, l: &PLine) -> u8 {
        let lv = self.heading_level0(l);
        let t = strip(&l.text);
        let body = sub(&LEADNUM, "", t);
        let b0 = body.chars().next();
        if lv > 0
            && (!wordy(t)
                || first(t, pystr::c_islower)
                || first(&body, pystr::c_islower)
                || b0.is_none_or(|c| ",.;:|".contains(c))
                || t.ends_with(['\'', '’', ',', '-'])
                || found(&SENTENCE_IN, t))
        {
            return 0;
        }
        lv
    }

    fn heading_level0(&self, l: &PLine) -> u8 {
        let s = l.size;
        let short = len(&l.text) < 120;
        if s >= self.body * 1.6 && short {
            return 1;
        }
        if s >= self.body * 1.25 && short {
            return 2;
        }
        if l.bold && short && len(&l.text) < 80 && !l.text.ends_with(FUNC_TERMINAL3) {
            return 3;
        }
        0
    }

    /// Fix classic OCR confusions (c/e, l/t, rn/m, ...) and lost spaces in an assembled paragraph.
    pub fn ocr_text(&mut self, text: &str) -> String {
        let dic = load_dict(&self.lang);
        if dic.is_empty() {
            return text.to_string();
        }
        let mut cache = std::mem::take(&mut self.ocr_cache);
        let voc = &self.vocab;
        let lang = self.lang.clone();
        let known =
            |lw: &str| dic.get(lw).copied().unwrap_or(0) >= 3 || voc.get(&lw.to_string()) >= 3;
        let fix_word = |w: &str, cache: &mut HashMap<String, String>| -> String {
            if let Some(r) = cache.get(w) {
                return r.clone();
            }
            let mut r = w.to_string();
            let lw = pystr::lower(w);
            let cap = first(w, pystr::c_isupper);
            if len(w) >= 5 && !known(&lw) && !(isupper(w) && len(w) <= 6) {
                let mut cands: Vec<(String, i64)> = vec![];
                for (a, b) in CONF {
                    let mut i = lw.find(a);
                    while let Some(ii) = i {
                        let c = format!("{}{}{}", &lw[..ii], b, &lw[ii + a.len()..]);
                        let f = dic.get(&c).copied().unwrap_or(0);
                        let vc = voc.get(&c);
                        let mut ok = (vc >= 1 && f >= 30) || f >= 1000;
                        if cap {
                            ok = f >= 1000 || vc >= 3;
                        }
                        if ok {
                            let v = f + 1000 * vc;
                            match cands.iter_mut().find(|(k, _)| *k == c) {
                                Some(e) => e.1 = e.1.max(v),
                                None => cands.push((c, v)),
                            }
                        }
                        i = lw[ii + 1..].find(a).map(|j| j + ii + 1);
                    }
                }
                if !cands.is_empty() {
                    cands.sort_by_key(|kv| -kv.1);
                    if cands.len() == 1 || cands[0].1 >= 5 * cands[1].1 {
                        let c = &cands[0].0;
                        r = if isupper(w) {
                            c.to_uppercase()
                        } else if cap {
                            let mut it = c.chars();
                            let h = it
                                .next()
                                .map(|ch| ch.to_uppercase().collect::<String>())
                                .unwrap_or_default();
                            h + it.as_str()
                        } else {
                            c.clone()
                        };
                    }
                }
                if r == w
                    && lang == "en"
                    && !cap
                    && len(&lw) >= 7
                    && voc.get(&lw) <= 1
                    && dic.get(&lw).copied().unwrap_or(0) == 0
                {
                    for k in 2..4 {
                        let x: String = lw.chars().take(k).collect();
                        let y: String = lw.chars().skip(k).collect();
                        if ["of", "to", "in", "the", "and"].contains(&x.as_str())
                            && dic.get(&y).copied().unwrap_or(0) >= 5000
                            && len(&y) >= 4
                        {
                            let wa: String = w.chars().take(k).collect();
                            let wb: String = w.chars().skip(k).collect();
                            r = format!("{wa} {wb}");
                            break;
                        }
                    }
                }
            }
            cache.insert(w.to_string(), r.clone());
            r
        };
        let out = pyre::replace_with(&OCRWORD, text, |m| fix_word(&m[0], &mut cache)).0;
        self.ocr_cache = cache;
        out
    }

    /// Sidebar lines -> paragraphs: a new one after a vertical gap, a bullet or a heading-sized line.
    fn aside_paras(&self, lines: &[&PLine]) -> Vec<String> {
        let mut steps: Vec<f64> = lines
            .windows(2)
            .map(|w| w[1].bbox.y0 - w[0].bbox.y0)
            .filter(|&d| 0.0 < d)
            .collect();
        steps.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let pitch = if steps.is_empty() {
            0.0
        } else {
            steps[steps.len() / 4]
        };
        let mut paras: Vec<String> = vec![];
        let mut prev: Option<&PLine> = None;
        for &l in lines {
            let t = escape(&l.text);
            let new = match prev {
                None => true,
                Some(p) => {
                    l.bbox.y0 - p.bbox.y0 > 1.5 * pitch
                        || t.starts_with('•')
                        || l.size > self.body * 1.15
                        || p.size > self.body * 1.15
                        || l.bbox.y0 < p.bbox.y0
                }
            };
            if new || paras.is_empty() {
                paras.push(t);
            } else if found(&HYPH_END, paras.last().unwrap()) && first(&t, pystr::c_islower) {
                let p = paras.last_mut().unwrap();
                p.pop();
                p.push_str(&t);
            } else {
                let p = paras.last_mut().unwrap();
                p.push(' ');
                p.push_str(&t);
            }
            prev = Some(l);
        }
        paras
    }

    /// `<pre>` from monospace lines: indentation from x, blank lines from vertical gaps.
    fn code_block(lines: &[CodeLine]) -> String {
        let mut cw: Vec<f64> = lines
            .iter()
            .filter(|l| len(&l.5) >= 6)
            .map(|l| l.3 / len(&l.5) as f64)
            .collect();
        if cw.is_empty() {
            cw.push(lines[0].4 * 0.6);
        }
        cw.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let cw = cw[cw.len() / 2];
        let left = lines.iter().map(|l| l.1).fold(f64::INFINITY, f64::min);
        let mut steps: Vec<f64> = lines
            .windows(2)
            .filter(|w| w[0].0 == w[1].0 && w[1].2 > w[0].2)
            .map(|w| w[1].2 - w[0].2)
            .collect();
        steps.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let pitch = if steps.is_empty() {
            0.0
        } else {
            steps[steps.len() / 4]
        };
        let mut out: Vec<String> = vec![];
        let mut last: Option<(usize, f64)> = None;
        for (pno, x, y, _, _, t) in lines {
            if let Some((lp, ly)) = last
                && pitch != 0.0
                && lp == *pno
                && y - ly > 1.6 * pitch
            {
                let n = 2.min(pyround((y - ly) / pitch) - 1);
                for _ in 0..n.max(0) {
                    out.push(String::new());
                }
            }
            out.push(" ".repeat(0.max(pyround((x - left) / cw)) as usize) + t);
            last = Some((*pno, *y));
        }
        format!("<pre class=\"code\">{}</pre>", escape(&out.join("\n")))
    }

    fn is_note(&self, l: &PLine, h: f64, pno: usize) -> bool {
        if self.scanned_doc {
            return self.in_note_zone(l, pno) || (l.size < self.body * 0.83 && l.bbox.y0 > h * 0.7);
        }
        l.size < self.body * 0.85
    }

    /// Right edge of the small-print column starting near x0 on this page.
    fn note_right(&self, pno: usize, x0: f64) -> f64 {
        let xs: Vec<f64> = self.pages[pno]
            .iter()
            .filter(|l| l.size < self.body * 0.85 && (l.bbox.x0 - x0).abs() < 25.0)
            .map(|l| l.bbox.x1)
            .collect();
        if xs.is_empty() {
            self.pright[pno]
        } else {
            xs.into_iter().fold(f64::MIN, f64::max)
        }
    }

    fn fig_matrix(rot: &RotMap, rect: &Rect) -> [f32; 6] {
        let m = [2.2f64, 0.0, 0.0, 2.2, 0.0, 0.0];
        for (k, a) in rot {
            let kr = Rect::new(k[0] as f64, k[1] as f64, k[2] as f64, k[3] as f64);
            if kr.contains(rect) || rect.contains(&kr) {
                return prerotate(m, *a as f64).map(|x| x as f32);
            }
        }
        m.map(|x| x as f32)
    }

    pub fn page_figs(&self, page: &Page<'_>, pno: usize) -> Res<(Vec<Rect>, RotMap)> {
        let h = self.rects[pno].height();
        let lines: Vec<PLine> = self.pages[pno]
            .iter()
            .filter(|l| !self.is_furniture(l, h, pno))
            .cloned()
            .collect();
        figure_regions(&self.pg(page, pno), &lines)
    }

    /// Find every figure first and render them all (on several threads for big books), so build() can look them up.
    pub fn prerender(&mut self, path: Option<&str>) -> Res<()> {
        let mut jobs: Vec<(usize, Rect, [f32; 6])> = vec![];
        for pno in 0..self.pages.len() {
            let page = self.doc.page(pno)?;
            let (figs, rot) = self.page_figs(&page, pno)?;
            for r in figs {
                jobs.push((pno, r, Self::fig_matrix(&rot, &r)));
            }
        }
        let n = std::env::var("EBOOK_TOOLKIT_JOBS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| 8.min(std::thread::available_parallelism().map_or(2, |n| n.get())));
        let mut pngs: Vec<Option<Vec<u8>>> = vec![None; jobs.len()];
        match path {
            Some(path) if jobs.len() >= 16 && n > 1 && std::path::Path::new(path).exists() => {
                let opener = self.doc.opener();
                let res: Vec<Res<Vec<(usize, Png)>>> = std::thread::scope(|s| {
                    let hs: Vec<_> = (0..n)
                        .map(|t| {
                            let (jobs, opener) = (&jobs, &opener);
                            // MuPDF decoders and the draw device want more than the default 2 MiB of stack
                            std::thread::Builder::new()
                                .stack_size(64 << 20)
                                .spawn_scoped(s, move || -> Res<Vec<(usize, Png)>> {
                                    let mut out = vec![];
                                    let mine = jobs.iter().enumerate().skip(t).step_by(n);
                                    #[cfg(feature = "mupdf")]
                                    if !opener.hayro {
                                        let d = mu::Isolated::open(path)?;
                                        for (i, (pno, r, m)) in mine {
                                            out.push((i, d.render_png(*pno, r, *m)?));
                                        }
                                        return Ok(out);
                                    }
                                    let d = opener.open()?;
                                    for (i, (pno, r, m)) in mine {
                                        out.push((i, d.render_png(*pno, r, *m)?));
                                    }
                                    Ok(out)
                                })
                                .expect("spawn render thread")
                        })
                        .collect();
                    hs.into_iter().map(|h| h.join().unwrap()).collect()
                });
                for part in res {
                    for (i, png) in part? {
                        pngs[i] = png;
                    }
                }
            }
            _ => {
                for (i, (pno, r, m)) in jobs.iter().enumerate() {
                    pngs[i] = self.doc.render_png(*pno, r, *m)?;
                }
            }
        }
        self.figs.clear();
        for ((pno, r, _), png) in jobs.into_iter().zip(pngs) {
            self.figs.entry(pno).or_default().push((r, png));
        }
        Ok(())
    }

    fn render_fig(&mut self, png: &Option<Vec<u8>>) -> Option<String> {
        let png = png.as_ref()?;
        let name = format!("img{:04}.png", self.images.len());
        self.images.push((name.clone(), png.clone()));
        Some(name)
    }

    fn unhyph(&self, para: &str) -> String {
        pyre::replace_with(&UNHYPH, para, |m| {
            let (a, b) = (&m[1], &m[2]);
            if self.vocab.get(&pystr::lower(&format!("{a}{b}"))) >= 1
                && self.vocab.get(&pystr::lower(b)) < 3
            {
                format!("{a}{b}")
            } else {
                m[0].to_string()
            }
        })
        .0
    }

    /// Return [(chapter_title, [html blocks])].
    pub fn build(
        &mut self,
        toc_pages: &HashMap<usize, Option<String>>,
        path: Option<&str>,
    ) -> Res<Vec<(Option<String>, Vec<String>)>> {
        if self.figs.is_empty() {
            self.prerender(path)?;
        }
        let mut st = State::default();
        let mut chapters: Vec<(Option<String>, Vec<String>)> = vec![];
        let mut cur_title: Option<String> = None;
        let mut pending_bullet = false;
        for pno in 0..self.pages.len() {
            if let Some(t) = toc_pages.get(&pno) {
                if !st.cur.is_empty() || st.para.is_some() {
                    self.flush(&mut st);
                    chapters.push((cur_title.take(), std::mem::take(&mut st.cur)));
                }
                cur_title = t.clone();
            }
            let h = self.rects[pno].height();
            let lines: Vec<PLine> = self.pages[pno]
                .iter()
                .filter(|l| !self.is_furniture(l, h, pno))
                .cloned()
                .collect();
            let figs = self.figs.get(&pno).cloned().unwrap_or_default();
            let mut text_items: Vec<(f64, &PLine)> = vec![];
            for l in &lines {
                if figs.iter().any(|(r, _)| {
                    r.contains(&l.bbox) || r.intersect(&l.bbox).area() > 0.6 * l.bbox.area()
                }) {
                    continue;
                }
                text_items.push((l.bbox.y0, l));
            }
            let mut fig_items: Vec<(f64, usize)> = figs
                .iter()
                .enumerate()
                .map(|(i, (r, _))| (r.y0, i))
                .collect();
            fig_items.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            let mut fig_items = std::collections::VecDeque::from(fig_items);
            enum It<'x> {
                Fig(usize),
                Line(&'x PLine),
            }
            let mut merged: Vec<It> = vec![];
            for (y, l) in text_items {
                while fig_items.front().is_some_and(|f| f.0 <= y) {
                    merged.push(It::Fig(fig_items.pop_front().unwrap().1));
                }
                merged.push(It::Line(l));
            }
            merged.extend(fig_items.into_iter().map(|f| It::Fig(f.1)));
            for it in merged {
                let l = match it {
                    It::Fig(i) => {
                        let Some(name) = self.render_fig(&figs[i].1) else {
                            continue;
                        };
                        let figtag = format!(
                            "<div class=\"fig\"><img src=\"images/{name}\" alt=\"\"/></div>"
                        );
                        if let Some(p) = &st.para
                            && p.code.is_none()
                            && p.cls.is_empty()
                            && !ends_terminal(
                                sub(&TAGS, "", &p.text).trim_end_matches(pystr::c_isspace),
                            )
                        {
                            st.pending_figs.push(figtag);
                            continue;
                        }
                        self.flush(&mut st);
                        st.cur.push(figtag);
                        st.prev = None;
                        continue;
                    }
                    It::Line(l) => l,
                };
                if matches!(strip(&l.text), "•") {
                    pending_bullet = true;
                    continue;
                }
                let mut raw = l.text.clone();
                if pending_bullet {
                    raw = format!("• {raw}");
                    pending_bullet = false;
                }
                let is_list = found(&LISTSTART, &raw);
                let is_cap = found(&CAPTION, &raw);
                if l.toc {
                    self.flush(&mut st);
                    st.cur
                        .push(format!("<p class=\"toc\">{}</p>", escape(&raw)));
                    st.prev = None;
                    continue;
                }
                if l.aside {
                    st.asides.push((pno, l.clone()));
                    continue;
                }
                if l.mono && self.code_ok && !is_cap {
                    if !st.para.as_ref().is_some_and(|p| p.code.is_some()) {
                        self.flush(&mut st);
                        st.para = Some(Para {
                            text: String::new(),
                            cls: "",
                            code: Some(vec![]),
                        });
                    }
                    st.para.as_mut().unwrap().code.as_mut().unwrap().push((
                        pno,
                        l.bbox.x0,
                        l.bbox.y0,
                        l.bbox.width(),
                        l.size,
                        raw,
                    ));
                    st.prev = None;
                    continue;
                }
                if st.para.as_ref().is_some_and(|p| p.code.is_some()) {
                    self.flush(&mut st);
                }
                let mut t = escape(&raw);
                if l.ital && !l.bold {
                    t = format!("<i>{t}</i>");
                }
                let mut lvl = if is_list { 0 } else { self.heading_level(l) };
                if lvl == 0 && !is_cap && self.is_note(l, h, pno) {
                    let join = st.notes.last().is_some_and(|lp| {
                        lp.page == pno
                            && !(self.in_note_zone(l, pno) && found(&NOTE_MARK, &raw))
                            && !(ends_terminal(&lp.last)
                                && !first(&raw, pystr::c_islower)
                                && lp.x1 < self.note_right(pno, lp.x0) - 15.0)
                            && -2.0 <= l.bbox.y0 - lp.y1
                            && l.bbox.y0 - lp.y1 < l.size * 0.9
                            && l.bbox.x0 < lp.x1
                            && !(found(&GLOSS, &lp.last)
                                && found(&GLOSS, &raw)
                                && !lp.last.ends_with(['-', ',']))
                    });
                    if join {
                        let lp = st.notes.last_mut().unwrap();
                        if found(&HYPH_END, &lp.text) && first(&raw, pystr::c_islower) {
                            lp.text.pop();
                            lp.text.push_str(&t);
                        } else {
                            lp.text.push(' ');
                            lp.text.push_str(&t);
                        }
                    } else {
                        st.notes.push(Note {
                            text: t,
                            page: pno,
                            x0: l.bbox.x0,
                            x1: 0.0,
                            y1: 0.0,
                            last: String::new(),
                        });
                    }
                    let lp = st.notes.last_mut().unwrap();
                    (lp.x1, lp.y1, lp.last) = (l.bbox.x1, l.bbox.y1, raw);
                    continue;
                }
                if lvl > 0 && self.scanned_doc && lvl < 3 {
                    // OCR size jitter: a real heading on a scan has white space above and below it
                    for o in &self.pages[pno] {
                        if o.id == l.id || o.size >= self.body * 1.25 {
                            continue;
                        }
                        let overlap_x = o.bbox.x1.min(l.bbox.x1) - o.bbox.x0.max(l.bbox.x0) > 0.0;
                        let gap = (o.bbox.y0 - l.bbox.y1).max(l.bbox.y0 - o.bbox.y1);
                        if overlap_x && gap < l.size * 0.8 {
                            lvl = 0;
                            break;
                        }
                    }
                }
                if lvl == 3 {
                    // bold run-in text inside a paragraph is not a heading
                    if let Some(p) = st.prev.as_ref().filter(|p| p.lvl == 0) {
                        let gap = if p.page == pno {
                            l.bbox.y0 - p.l.bbox.y1
                        } else {
                            99.0
                        };
                        if !ends_terminal(&p.l.text) || gap < l.size * 0.4 {
                            lvl = 0;
                        }
                    }
                }
                if lvl > 0 {
                    self.flush(&mut st);
                    let open = format!("<h{lvl}>");
                    let close = format!("</h{lvl}>");
                    let merge = st.cur.last().is_some_and(|c| c.starts_with(&open))
                        && st
                            .prev
                            .as_ref()
                            .is_some_and(|p| p.lvl == lvl && p.page == pno);
                    if merge {
                        let c = st.cur.last_mut().unwrap();
                        *c = c.replace(&close, &format!(" {t}{close}"));
                    } else {
                        st.cur.push(format!("{open}{t}{close}"));
                    }
                    st.prev = Some(Prev {
                        l: l.clone(),
                        page: pno,
                        lvl,
                    });
                    continue;
                }
                let mut new_par = true;
                let prev_body = st.prev.as_ref().filter(|p| p.lvl == 0);
                if is_list || is_cap || st.para.as_ref().is_some_and(|p| p.cls == " class=\"cap\"")
                {
                    new_par = true;
                } else if let (Some(para), Some(prev)) = (&st.para, prev_body) {
                    let indent = l.bbox.x0 - self.pleft[pno] > 8.0;
                    if prev.page == pno {
                        let gap = l.bbox.y0 - prev.l.bbox.y1;
                        let same_block = l.block == prev.l.block;
                        if !para.cls.is_empty() {
                            new_par = gap > l.size * 0.9;
                        } else {
                            let pt = ends_terminal(&prev.l.text);
                            new_par =
                                gap > l.size * 0.9 || (indent && !same_block) || (indent && pt);
                            if same_block && gap < l.size * 0.6 && !(indent && pt) {
                                new_par = false;
                            }
                        }
                    } else {
                        let pt = ends_terminal(&prev.l.text);
                        new_par = pt && (indent || !first(&l.text, pystr::c_islower));
                        if !pt {
                            new_par = false;
                        }
                    }
                }
                if let (false, Some(para), Some(prev)) = (new_par, &st.para, prev_body)
                    && para.cls.is_empty()
                    && ends_terminal(&prev.l.text)
                    && !first(&raw, pystr::c_islower)
                {
                    let pp = prev.page;
                    let colw = self.pright[pp] - self.pleft[pp];
                    if colw > 100.0 && prev.l.bbox.x1 < self.pright[pp] - 0.2 * colw {
                        new_par = true;
                    }
                }
                if new_par
                    && !(is_list || is_cap)
                    && let (Some(para), Some(prev)) = (&st.para, prev_body)
                    && para.cls.is_empty()
                    && first(&raw, pystr::c_islower)
                    && !ends_terminal(&prev.l.text)
                {
                    new_par = false;
                }
                if !new_par {
                    let pt = st.para.as_ref().unwrap().text.clone();
                    let m = group(&LASTWORD_DOT, &pt, 1);
                    let w2 = FIRSTWORD
                        .find(&raw)
                        .ok()
                        .flatten()
                        .map(|m| m.as_str().to_string());
                    let low = first(&raw, pystr::c_islower);
                    let v = |s: &str| self.vocab.get(&pystr::lower(s));
                    let new_text = if found(&HYPH_END, &pt) && low {
                        let mut s = pt.clone();
                        s.pop();
                        s + &t
                    } else if (found(&ENDS_ALPHA, &pt) && w2.is_some() && low && {
                        // word broken across lines without hyphen
                        let lw = group(&LASTWORD, &pt, 1).unwrap();
                        let w2 = w2.as_deref().unwrap();
                        v(&lw) <= 2 && v(w2) <= 2 && v(&format!("{lw}{w2}")) >= 2
                    }) || (found(&ENDS_ALPHA_HYPH, &pt) && first(&raw, pystr::c_isupper))
                    {
                        // (or a compound split at line end: Stop-Loss, Francs-Maçons)
                        pt + &t
                    } else if self.scanned_doc
                        && m.is_some()
                        && w2.is_some()
                        && low
                        && v(&format!(
                            "{}{}",
                            m.as_deref().unwrap(),
                            w2.as_deref().unwrap()
                        )) >= 2
                        && v(m.as_deref().unwrap()) < 2
                    {
                        let mut s = pt.clone();
                        s.pop();
                        s + &t
                    } else {
                        pt + " " + &t
                    };
                    st.para.as_mut().unwrap().text = new_text;
                } else {
                    self.flush(&mut st);
                    let cls = if is_cap {
                        " class=\"cap\""
                    } else if is_list {
                        " class=\"li\""
                    } else {
                        ""
                    };
                    st.para = Some(Para {
                        text: t,
                        cls,
                        code: None,
                    });
                }
                st.prev = Some(Prev {
                    l: l.clone(),
                    page: pno,
                    lvl: 0,
                });
            }
        }
        self.flush(&mut st);
        chapters.push((cur_title, st.cur));
        Ok(chapters.into_iter().filter(|c| !c.1.is_empty()).collect())
    }

    fn flush(&mut self, st: &mut State) {
        match st.para.take() {
            Some(Para {
                code: Some(lines), ..
            }) => st.cur.push(Self::code_block(&lines)),
            Some(mut p) => {
                p.text = self.unhyph(&p.text);
                if self.scanned_doc {
                    p.text = self.ocr_text(&p.text);
                }
                st.cur.push(format!("<p{}>{}</p>", p.cls, p.text));
            }
            None => {}
        }
        if self.scanned_doc {
            for i in 0..st.notes.len() {
                let t = std::mem::take(&mut st.notes[i].text);
                st.notes[i].text = self.ocr_text(&t);
            }
        }
        st.cur.append(&mut st.pending_figs);
        for n in st.notes.drain(..) {
            st.cur.push(format!("<p class=\"note\">{}</p>", n.text));
        }
        let mut pgs: Vec<usize> = st.asides.iter().map(|a| a.0).collect();
        pgs.sort();
        pgs.dedup();
        for pg in pgs {
            let group: Vec<&PLine> = st
                .asides
                .iter()
                .filter(|a| a.0 == pg)
                .map(|a| &a.1)
                .collect();
            let ps: String = self
                .aside_paras(&group)
                .iter()
                .map(|a| format!("<p>{a}</p>"))
                .collect();
            st.cur.push(format!("<div class=\"aside\">{ps}</div>"));
        }
        st.asides.clear();
    }
}

#[derive(Default)]
struct State {
    cur: Vec<String>,
    para: Option<Para>,
    prev: Option<Prev>,
    notes: Vec<Note>,
    asides: Vec<(usize, PLine)>,
    pending_figs: Vec<String>,
}

/// `pymupdf.Matrix.prerotate(theta)` (exact for multiples of 90)
pub fn prerotate(m: [f64; 6], theta: f64) -> [f64; 6] {
    let mut t = theta;
    while t < 0.0 {
        t += 360.0;
    }
    while t >= 360.0 {
        t -= 360.0;
    }
    let [a, b, c, d, e, f] = m;
    let eps = 1e-5;
    if t.abs() < eps {
        m
    } else if (90.0 - t).abs() < eps {
        [c, d, -a, -b, e, f]
    } else if (180.0 - t).abs() < eps {
        [-a, -b, -c, -d, e, f]
    } else if (270.0 - t).abs() < eps {
        [-c, -d, a, b, e, f]
    } else {
        let (s, co) = t.to_radians().sin_cos();
        [
            co * a + s * c,
            co * b + s * d,
            -s * a + co * c,
            -s * b + co * d,
            e,
            f,
        ]
    }
}
