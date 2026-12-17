//! Python `str` predicates with this repo's reference interpreter's Unicode tables (see `unidata.rs`).
use crate::unidata::*;

fn has(table: &[(u32, u32)], c: char) -> bool {
    let c = c as u32;
    table
        .binary_search_by(|&(a, b)| {
            if b < c {
                std::cmp::Ordering::Less
            } else if a > c {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// `unicodedata.category(c) == "Cn"`
pub fn unassigned(c: char) -> bool {
    has(&UNASSIGNED, c)
}
pub fn c_isdigit(c: char) -> bool {
    has(&DIGIT, c)
}
pub fn c_isspace(c: char) -> bool {
    has(&SPACE, c)
}
pub fn c_isalpha(c: char) -> bool {
    has(&ALPHA, c)
}
pub fn c_isupper(c: char) -> bool {
    has(&UPPER, c)
}
pub fn c_islower(c: char) -> bool {
    has(&LOWER, c)
}
fn c_istitle(c: char) -> bool {
    has(&TITLE, c)
}

/// `s.isdigit()`
pub fn isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(c_isdigit)
}
/// `s.isspace()`
pub fn isspace(s: &str) -> bool {
    !s.is_empty() && s.chars().all(c_isspace)
}
/// `s.isalpha()`
pub fn isalpha(s: &str) -> bool {
    !s.is_empty() && s.chars().all(c_isalpha)
}
/// `s.isupper()`
pub fn isupper(s: &str) -> bool {
    let mut cased = false;
    for c in s.chars() {
        if c_islower(c) || c_istitle(c) {
            return false;
        }
        cased |= c_isupper(c);
    }
    cased
}
/// `s.islower()`
pub fn islower(s: &str) -> bool {
    let mut cased = false;
    for c in s.chars() {
        if c_isupper(c) || c_istitle(c) {
            return false;
        }
        cased |= c_islower(c);
    }
    cased
}
/// `s.istitle()`
pub fn istitle(s: &str) -> bool {
    let (mut cased, mut prev) = (false, false);
    for c in s.chars() {
        if c_isupper(c) || c_istitle(c) {
            if prev {
                return false;
            }
            prev = true;
            cased = true;
        } else if c_islower(c) {
            if !prev {
                return false;
            }
            prev = true;
            cased = true;
        } else {
            prev = false;
        }
    }
    cased
}
/// `s[:1].isupper()` and friends
pub fn first(s: &str, p: fn(char) -> bool) -> bool {
    s.chars().next().is_some_and(p)
}
/// `s.strip()`
pub fn strip(s: &str) -> &str {
    s.trim_matches(c_isspace)
}
/// `s.split()`
pub fn split(s: &str) -> Vec<&str> {
    s.split(c_isspace).filter(|w| !w.is_empty()).collect()
}
/// `s.lower()` (Rust's full lowercase mapping matches Python's for the scripts in the library)
pub fn lower(s: &str) -> String {
    s.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn like_python() {
        assert!(isupper("ABC1") && !isupper("1") && !isupper("ABc"));
        assert!(islower("abc!") && !islower("aBc"));
        assert!(istitle("Hello World") && !istitle("HeLlo") && !istitle("hello"));
        assert!(isdigit("²3") && !isdigit("") && !isdigit("½"));
        assert!(isspace("\x1c \u{a0}") && !isspace("\u{200b}"));
        assert!(unassigned('\u{378}') && !unassigned('a'));
        assert_eq!(strip("\x1f x \u{85}"), "x");
    }
}
