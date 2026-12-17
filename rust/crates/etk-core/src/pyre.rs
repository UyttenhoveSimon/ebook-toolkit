//! Python `re` patterns and replacement templates on top of `fancy-regex` (look-arounds, back-references),
//! with Python's `\w`/`\s` classes, plus Python's `repr()` for messages that scripts parse.
use crate::pytext;
use fancy_regex::{Captures, Regex};

const W_IN_CLASS: &str = r"\p{L}\p{N}_";
const S_IN_CLASS: &str = r"\s\x1c-\x1f";

/// Translate a Python pattern: `\w \W \s \S` get Python's classes, `\Z` becomes `\z`, `(?P=name)` `\k<name>`.
pub fn translate(p: &str) -> String {
    let cs: Vec<char> = p.chars().collect();
    let (mut out, mut i, mut in_class) = (String::new(), 0, false);
    while i < cs.len() {
        let c = cs[i];
        if c == '\\' && i + 1 < cs.len() {
            let e = cs[i + 1];
            match (e, in_class) {
                ('w', false) => out.push_str(pytext::W),
                ('W', false) => out.push_str(pytext::NOT_W),
                ('s', false) => out.push_str(pytext::S),
                ('S', false) => out.push_str(r"[^\s\x1c-\x1f]"),
                ('w', true) => out.push_str(W_IN_CLASS),
                ('s', true) => out.push_str(S_IN_CLASS),
                ('W', true) => out.push_str(&format!("[^{W_IN_CLASS}]")),
                ('S', true) => out.push_str(&format!("[^{S_IN_CLASS}]")),
                ('b', false) => out.push_str(&format!(
                    "(?:(?<={w})(?!{w})|(?<!{w})(?={w}))",
                    w = pytext::W
                )),
                ('B', false) => out.push_str(&format!(
                    "(?:(?<={w})(?={w})|(?<!{w})(?!{w}))",
                    w = pytext::W
                )),
                ('Z', false) => out.push_str(r"\z"),
                _ => {
                    out.push(c);
                    out.push(e);
                }
            }
            i += 2;
            continue;
        }
        if !in_class && p[p.char_indices().nth(i).unwrap().0..].starts_with("(?P=") {
            let rest: String = cs[i + 4..].iter().collect();
            if let Some(end) = rest.find(')') {
                out.push_str(&format!(r"\k<{}>", &rest[..end]));
                i += 4 + rest[..end].chars().count() + 1;
                continue;
            }
        }
        match c {
            '[' if !in_class => {
                in_class = true;
                out.push(c);
                // a ']' right after '[' or '[^' is a literal
                if cs.get(i + 1) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
                if cs.get(i + 1) == Some(&']') {
                    out.push_str(r"\]");
                    i += 1;
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(c);
            }
            '[' if in_class => out.push_str(r"\["), // literal in Python, a nested class in Rust
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

pub fn compile(p: &str) -> Result<Regex, fancy_regex::Error> {
    Regex::new(&translate(p))
}

/// `re.escape`-equivalent: the text as a literal pattern.
pub fn escape(s: &str) -> String {
    fancy_regex::escape(s).into_owned()
}

/// Expand a Python replacement template (`\1`, `\g<1>`, `\g<name>`, `\n`, `\\`) for one match.
pub fn expand(template: &str, caps: &Captures<'_, str>) -> String {
    let cs: Vec<char> = template.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    let group = |out: &mut String, g: &str| {
        let m = match g.parse::<usize>() {
            Ok(n) => caps.get(n),
            Err(_) => caps.name(g),
        };
        if let Some(m) = m {
            out.push_str(m.as_str());
        }
    };
    while i < cs.len() {
        if cs[i] != '\\' || i + 1 == cs.len() {
            out.push(cs[i]);
            i += 1;
            continue;
        }
        let e = cs[i + 1];
        i += 2;
        match e {
            'g' if cs.get(i) == Some(&'<') => {
                let end = cs[i..]
                    .iter()
                    .position(|&c| c == '>')
                    .map_or(cs.len(), |k| i + k);
                let name: String = cs[i + 1..end].iter().collect();
                group(&mut out, &name);
                i = end + 1;
            }
            d if d.is_ascii_digit() => {
                let mut num = d.to_string();
                if cs.get(i).is_some_and(|c| c.is_ascii_digit()) {
                    num.push(cs[i]);
                    i += 1;
                }
                group(&mut out, &num);
            }
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'f' => out.push('\x0c'),
            'v' => out.push('\x0b'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            '\\' => out.push('\\'),
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

/// `re.subn(template, s)`: the new string and the number of replacements.
pub fn subn(rx: &Regex, template: &str, s: &str) -> (String, usize) {
    replace_with(rx, s, |c| expand(template, c))
}

/// Replace every match with `f(captures)`; returns the new string and the number of matches.
pub fn replace_with(
    rx: &Regex,
    s: &str,
    mut f: impl FnMut(&Captures<'_, str>) -> String,
) -> (String, usize) {
    let (mut out, mut last, mut n) = (String::new(), 0, 0);
    for c in rx.captures_iter(s).flatten() {
        let m = c.get(0).unwrap();
        out.push_str(&s[last..m.start()]);
        out.push_str(&f(&c));
        last = m.end();
        n += 1;
    }
    out.push_str(&s[last..]);
    (out, n)
}

fn printable(c: char) -> bool {
    !(c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(c, '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{180e}'
            | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}'
            | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e000}'..='\u{f8ff}'))
}

/// Python's `repr()` of a str.
pub fn repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if !printable(c) => {
                let v = c as u32;
                out.push_str(&if v < 0x100 {
                    format!("\\x{v:02x}")
                } else if v < 0x10000 {
                    format!("\\u{v:04x}")
                } else {
                    format!("\\U{v:08x}")
                });
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn python_patterns_and_templates() {
        let rx = compile(r"(?<!\d)1 (\d{3})(?!\d)").unwrap();
        assert_eq!(
            subn(&rx, r"1\1", "x 1 234 and 21 234"),
            ("x 1234 and 21 234".to_string(), 1)
        );
        let rx = compile(r"(?<![\w’'-])caf(?P<e>é)(?![\w’'-])").unwrap();
        assert_eq!(
            subn(&rx, r"\g<e>\g<0>!", "le café, cafés"),
            ("le écafé!, cafés".to_string(), 1)
        );
        assert_eq!(translate(r"[]a]\s"), r"[\]a][\s\x1c-\x1f]");
        // Python: \b ignores combining marks, [^\W\d_] is letters plus non-decimal numbers
        let rx = compile(r"\b\w+\b").unwrap();
        let v: Vec<_> = rx
            .find_iter("cafe\u{301} x\u{203f}y")
            .map(|m| m.unwrap().as_str())
            .collect();
        assert_eq!(v, ["cafe", "x", "y"]);
        let rx = compile(r"[^\W\d_]+").unwrap();
        let v: Vec<_> = rx
            .find_iter("ab12_²c")
            .map(|m| m.unwrap().as_str())
            .collect();
        assert_eq!(v, ["ab", "²c"]);
    }
    #[test]
    fn repr_like_python() {
        // repr() values from CPython 3.15
        assert_eq!(repr("it's"), "\"it's\"");
        assert_eq!(repr("a'\"b"), "'a\\'\"b'");
        assert_eq!(repr("x\u{a0}y\u{ad}\n"), "'x\\xa0y\\xad\\n'");
        assert_eq!(repr("é—’"), "'é—’'");
    }
}
