//! Shared regular expressions and constants for PDF conversion (port of `pdf/constants.py`).
use crate::py::re;

/// `str.maketrans(LIGS)`
pub fn ligs(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ﬁ' => o.push_str("fi"),
            'ﬂ' => o.push_str("fl"),
            'ﬀ' => o.push_str("ff"),
            'ﬃ' => o.push_str("ffi"),
            'ﬄ' => o.push_str("ffl"),
            'ﬅ' | 'ﬆ' => o.push_str("st"),
            _ => o.push(c),
        }
    }
    o
}
// surrogates (\ud800-\udfff) cannot occur in a Rust string
re!(
    CTRL,
    rx,
    "[\\x00-\\x08\\x0b\\x0c\\x0e-\\x1f\\x7f\\ufffd\\ufeff\\ufffe\\uffff]"
);
re!(SYMFONT, rx, r"(?i)Dingbat|Symbol|Wingding|Webding|ZapfD");
re!(
    CAPTION,
    rxs,
    r"^(FIGURE|Figure|Fig\.|TABLE|Table|EXHIBIT|Exhibit|CHART|Chart|Abbildung|Abb\.|Tableau)\s+[\w.\-–]+"
);
re!(GLOSS, rxs, r"^[^,.;:!?]{1,40}, \S");
re!(
    LISTSTART,
    rxs,
    r"^(•|\d{1,2}[.)]\s|[a-z][.)]\s|[A-Z]\)\s|[-–—]\s)"
);
