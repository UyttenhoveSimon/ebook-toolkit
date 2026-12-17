//! Small text helpers shared by layout analysis and paragraph building (port of `pdf/text.py`).
use crate::py::*;

re!(WORD3, rx, r"[^\W\d_]{3,}");
re!(VOWEL, rx, r"[aeiouyàâéèêëîïôöûüAEIOUYÉ]");

/// True for real prose/heading text, False for chart labels / OCR noise.
pub fn wordy(t: &str) -> bool {
    let chars: Vec<char> = t.chars().filter(|&c| !pystr::c_isspace(c)).collect();
    if chars.is_empty() {
        return false;
    }
    let alpha = chars.iter().filter(|&&c| pystr::c_isalpha(c)).count() as f64 / chars.len() as f64;
    let n = WORD3
        .find_iter(t)
        .flatten()
        .map(|m| m.as_str())
        .filter(|w| {
            found(&VOWEL, w)
                && (islower(w)
                    || isupper(w)
                    || (first(w, pystr::c_isupper)
                        && islower(&w[w.chars().next().unwrap().len_utf8()..])))
        })
        .count();
    alpha >= 0.6 && (n >= 2 || (n == 1 && len(t) <= 30))
}
