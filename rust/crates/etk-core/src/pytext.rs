//! Python `re`/`str` semantics where they differ from Rust's defaults, so ported code splits and matches
//! words exactly as the Python version did.
//!
//! * Python `\s` (str patterns, `str.isspace`) also matches U+001C..U+001F; Rust's `\s` does not.
//! * Python `\w` is `str.isalnum()` or `_`: letters and numbers, not combining marks or other connectors.

/// Regex class equivalent to Python's `\s`.
pub const S: &str = r"[\s\x1c-\x1f]";
/// Regex class equivalent to Python's `\w`.
pub const W: &str = r"[\p{L}\p{N}_]";
/// Regex class equivalent to Python's `\W`.
pub const NOT_W: &str = r"[^\p{L}\p{N}_]";

/// `str.isspace()` for one char.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `str.split()` without arguments.
pub fn split(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|w| !w.is_empty()).collect()
}

/// `str.strip()` without arguments.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn python_whitespace_includes_separators() {
        assert_eq!(split("a\x1cb  c\u{a0}d"), vec!["a", "b", "c", "d"]);
        assert_eq!(strip("\x1f x \n"), "x");
    }
    #[test]
    fn python_word_class_excludes_combining_marks() {
        let w = regex::Regex::new(&format!("{W}+")).unwrap();
        let found: Vec<_> = w
            .find_iter("cafe\u{301} x²_y")
            .map(|m| m.as_str())
            .collect();
        assert_eq!(found, vec!["cafe", "x²_y"]);
    }
}
