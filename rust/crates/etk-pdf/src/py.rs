//! Python helpers shared by the PDF modules: compiled `re` patterns and float formatting.
pub use etk_core::pyre;
pub use etk_core::pystr::{self, first, isalpha, isdigit, islower, istitle, isupper, split, strip};
pub use fancy_regex::Regex;

pub fn rx(p: &str) -> Regex {
    pyre::compile(p).unwrap()
}
pub fn rxf(p: &str) -> Regex {
    pyre::compile_full(p).unwrap()
}
pub fn rxs(p: &str) -> Regex {
    pyre::compile_start(p).unwrap()
}
pub fn found(r: &Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}
/// `re.sub(r, rep, s)` with a Python replacement template
pub fn sub(r: &Regex, rep: &str, s: &str) -> String {
    pyre::subn(r, rep, s).0
}
pub fn group(r: &Regex, s: &str, i: usize) -> Option<String> {
    r.captures(s)
        .ok()
        .flatten()
        .and_then(|c| c.get(i).map(|m| m.as_str().to_string()))
}
/// `round(x, 1)`
pub fn round1(x: f64) -> f64 {
    format!("{x:.1}").parse().unwrap()
}
/// `len(s)`
pub fn len(s: &str) -> usize {
    s.chars().count()
}
/// `s.endswith(TERMINAL)`
pub fn ends_terminal(s: &str) -> bool {
    s.chars().last().is_some_and(|c| ".!?:;»\"”’)…".contains(c))
}
/// `statistics.median`
pub fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

macro_rules! re {
    ($name:ident, $f:ident, $p:expr) => {
        pub static $name: std::sync::LazyLock<$crate::py::Regex> =
            std::sync::LazyLock::new(|| $crate::py::$f($p));
    };
}
pub(crate) use re;

/// `collections.Counter` with Python's insertion order (`most_common(1)` keeps the first of equal counts).
#[derive(Clone, Debug)]
pub struct Counter<K: Eq + std::hash::Hash + Clone> {
    order: Vec<K>,
    map: std::collections::HashMap<K, i64>,
}

impl<K: Eq + std::hash::Hash + Clone> Default for Counter<K> {
    fn default() -> Self {
        Counter {
            order: vec![],
            map: Default::default(),
        }
    }
}

impl<K: Eq + std::hash::Hash + Clone> Counter<K> {
    pub fn add(&mut self, k: K, n: i64) {
        match self.map.get_mut(&k) {
            Some(v) => *v += n,
            None => {
                self.order.push(k.clone());
                self.map.insert(k, n);
            }
        }
    }
    pub fn get(&self, k: &K) -> i64 {
        self.map.get(k).copied().unwrap_or(0)
    }
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
    pub fn total(&self) -> i64 {
        self.map.values().sum()
    }
    pub fn most_common(&self) -> Option<K> {
        let mut best: Option<&K> = None;
        for k in &self.order {
            if best.is_none_or(|b| self.map[k] > self.map[b]) {
                best = Some(k);
            }
        }
        best.cloned()
    }
    pub fn items(&self) -> impl Iterator<Item = (&K, i64)> {
        self.order.iter().map(|k| (k, self.map[k]))
    }
}

/// a float usable as a dict key (Python: `-0.0 == 0.0`)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FKey(pub f64);
impl Eq for FKey {}
impl std::hash::Hash for FKey {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        (if self.0 == 0.0 { 0.0f64 } else { self.0 })
            .to_bits()
            .hash(h)
    }
}

/// `round(x)` to an int (banker's rounding)
pub fn pyround(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// `html.escape(s)`
pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#x27;"),
            _ => o.push(c),
        }
    }
    o
}

/// `int(s)` for a string of decimal digits
pub fn pyint(s: &str) -> i64 {
    s.chars().fold(0, |n, c| {
        n * 10 + c.to_digit(10).map(|d| d as i64).unwrap_or(0)
    })
}
