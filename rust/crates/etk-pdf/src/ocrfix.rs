//! Word-frequency dictionaries and OCR confusion table (port of `pdf/ocrfix.py`).
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use unicode_normalization::UnicodeNormalization;

type Dict = Arc<HashMap<String, i64>>;

static DICT: LazyLock<Mutex<HashMap<(std::path::PathBuf, String), Dict>>> =
    LazyLock::new(Default::default);

/// Word -> frequency for a language (lists from scripts/get_dicts.sh); empty when not installed.
pub fn load_dict(lang: &str) -> Arc<HashMap<String, i64>> {
    let dir = etk_core::dicts::dict_dir();
    let key = (dir.clone(), lang.to_string());
    let mut cache = DICT.lock().unwrap();
    if let Some(d) = cache.get(&key) {
        return d.clone();
    }
    let mut d = HashMap::new();
    if let Ok(raw) = std::fs::read(dir.join(format!("{lang}.txt"))) {
        let text = String::from_utf8_lossy(&raw)
            .replace('\u{fffd}', "")
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        for line in text.split_inclusive('\n') {
            // universal newlines, then line.rstrip().rpartition(" ")
            let line = line.trim_end_matches(etk_core::pystr::c_isspace);
            let (w, c) = match line.rfind(' ') {
                Some(i) => (&line[..i], &line[i + 1..]),
                None => ("", line),
            };
            if !c.is_empty() && c.chars().all(|ch| ch.is_ascii_digit()) {
                let n: i64 = c.parse().unwrap_or(0);
                if n >= 5 {
                    d.insert(w.to_lowercase().nfc().collect::<String>(), n);
                }
            }
        }
    }
    let d = Arc::new(d);
    cache.insert(key, d.clone());
    d
}

pub const CONF: [(&str, &str); 26] = [
    ("c", "e"),
    ("e", "c"),
    ("l", "t"),
    ("t", "l"),
    ("l", "i"),
    ("i", "l"),
    ("rn", "m"),
    ("m", "rn"),
    ("h", "b"),
    ("b", "h"),
    ("ii", "n"),
    ("li", "h"),
    ("cl", "d"),
    ("vv", "w"),
    ("u", "n"),
    ("n", "u"),
    ("0", "o"),
    ("1", "l"),
    ("ln", "in"),
    ("tl", "d"),
    ("l", "f"),
    ("f", "t"),
    ("t", "f"),
    ("a", "o"),
    ("o", "a"),
    ("j", "i"),
];
