//! The parts of tinycss2 1.5 that `rebuild` uses, ported exactly so that cleaned stylesheets are
//! byte-identical: the CSS Syntax 3 tokenizer, `parse_stylesheet`, `parse_declaration_list` and `serialize`.

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Whitespace(String),
    Literal(String),
    Ident(String),
    AtKeyword(String),
    Hash { value: String, is_identifier: bool },
    Str { repr: String },
    Url { repr: String },
    UnicodeRange(u32, u32),
    Number(String),
    Percentage(String),
    Dimension { repr: String, unit: String },
    Paren(Vec<Tok>),
    Square(Vec<Tok>),
    Curly(Vec<Tok>),
    Function { name: String, args: Vec<Tok> },
    Error(String),
    Comment(String),
}

impl Tok {
    /// tinycss2 `node.type`
    pub fn kind(&self) -> &str {
        match self {
            Tok::Whitespace(_) => "whitespace",
            Tok::Literal(_) => "literal",
            Tok::Ident(_) => "ident",
            Tok::AtKeyword(_) => "at-keyword",
            Tok::Hash { .. } => "hash",
            Tok::Str { .. } => "string",
            Tok::Url { .. } => "url",
            Tok::UnicodeRange(..) => "unicode-range",
            Tok::Number(_) => "number",
            Tok::Percentage(_) => "percentage",
            Tok::Dimension { .. } => "dimension",
            Tok::Paren(_) => "() block",
            Tok::Square(_) => "[] block",
            Tok::Curly(_) => "{} block",
            Tok::Function { .. } => "function",
            Tok::Error(_) => "error",
            Tok::Comment(_) => "comment",
        }
    }
    fn is_lit(&self, v: &str) -> bool {
        matches!(self, Tok::Literal(x) if x == v)
    }
}

pub enum Rule {
    Qualified {
        prelude: Vec<Tok>,
        content: Vec<Tok>,
    },
    At {
        lower_keyword: String,
        prelude: Vec<Tok>,
        content: Option<Vec<Tok>>,
    },
    Error,
}

pub enum Decl {
    Declaration {
        name: String,
        lower_name: String,
        value: Vec<Tok>,
        important: bool,
    },
    Other,
}

fn ascii_lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c as u32 > 0x7f
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || c as u32 > 0x7f
}

struct Lexer {
    s: Vec<char>,
}

impl Lexer {
    fn at(&self, pos: usize, p: &str) -> bool {
        p.chars()
            .enumerate()
            .all(|(k, c)| self.s.get(pos + k) == Some(&c))
    }
    fn ws_at(&self, pos: usize) -> bool {
        matches!(self.s.get(pos), Some(' ' | '\n' | '\t'))
    }
    fn is_ident_start(&self, pos: usize) -> bool {
        let c = self.s[pos];
        if is_name_start(c) {
            true
        } else if c == '-' {
            let p = pos + 1;
            (p < self.s.len() && (is_name_start(self.s[p]) || self.s[p] == '-'))
                || (self.at(p, "\\") && !self.at(p, "\\\n"))
        } else if c == '\\' {
            !self.at(pos, "\\\n")
        } else {
            false
        }
    }
    fn consume_escape(&self, pos: usize) -> (char, usize) {
        let mut p = pos;
        while p < self.s.len() && p - pos < 6 && self.s[p].is_ascii_hexdigit() {
            p += 1;
        }
        if p > pos {
            let hex: String = self.s[pos..p].iter().collect();
            let cp = u32::from_str_radix(&hex, 16).unwrap();
            if self.ws_at(p) {
                p += 1;
            }
            let c = if cp > 0 {
                char::from_u32(cp).unwrap_or('\u{fffd}')
            } else {
                '\u{fffd}'
            };
            (c, p)
        } else if pos < self.s.len() {
            (self.s[pos], pos + 1)
        } else {
            ('\u{fffd}', pos)
        }
    }
    fn consume_ident(&self, mut pos: usize) -> (String, usize) {
        let mut out = String::new();
        while pos < self.s.len() {
            let c = self.s[pos];
            if is_name_char(c) {
                out.push(c);
                pos += 1;
            } else if c == '\\' && !self.at(pos, "\\\n") {
                let (e, p) = self.consume_escape(pos + 1);
                out.push(e);
                pos = p;
            } else {
                break;
            }
        }
        (out, pos)
    }
    /// (value, new pos, error kind)
    fn consume_quoted(&self, mut pos: usize) -> (Option<String>, usize, Option<&'static str>) {
        let q = self.s[pos];
        pos += 1;
        let mut out = String::new();
        while pos < self.s.len() {
            let c = self.s[pos];
            if c == q {
                return (Some(out), pos + 1, None);
            } else if c == '\\' {
                pos += 1;
                if pos < self.s.len() {
                    if self.s[pos] == '\n' {
                        pos += 1;
                    } else {
                        let (e, p) = self.consume_escape(pos);
                        out.push(e);
                        pos = p;
                    }
                }
            } else if c == '\n' {
                return (None, pos, Some("bad-string"));
            } else {
                out.push(c);
                pos += 1;
            }
        }
        (Some(out), pos, Some("eof-in-string"))
    }
    fn consume_url(&self, mut pos: usize) -> (Option<String>, usize, Option<&'static str>) {
        let n = self.s.len();
        while self.ws_at(pos) {
            pos += 1;
        }
        if pos >= n {
            return (Some(String::new()), pos, Some("eof-in-url"));
        }
        let c = self.s[pos];
        let mut error = None;
        let value: Option<String>;
        if c == '"' || c == '\'' {
            let (v, p, e) = self.consume_quoted(pos);
            value = v;
            pos = p;
            error = e;
        } else if c == ')' {
            return (Some(String::new()), pos + 1, None);
        } else {
            let mut out = String::new();
            loop {
                if pos >= n {
                    return (Some(out), pos, Some("eof-in-url"));
                }
                let c = self.s[pos];
                if c == ')' {
                    return (Some(out), pos + 1, None);
                } else if matches!(c, ' ' | '\n' | '\t') {
                    value = Some(out);
                    pos += 1;
                    break;
                } else if c == '\\' && !self.at(pos, "\\\n") {
                    let (e, p) = self.consume_escape(pos + 1);
                    out.push(e);
                    pos = p;
                } else if matches!(c, '"' | '\'' | '(' | '\x00'..='\x08' | '\x0b' | '\x0e'..='\x1f' | '\x7f')
                {
                    value = None;
                    pos += 1;
                    break;
                } else {
                    out.push(c);
                    pos += 1;
                }
            }
        }
        if let Some(v) = value {
            while self.ws_at(pos) {
                pos += 1;
            }
            if pos < n {
                if self.s[pos] == ')' {
                    return (Some(v), pos + 1, error);
                }
            } else {
                return (Some(v), pos, error.or(Some("eof-in-url")));
            }
        }
        while pos < n {
            if self.at(pos, "\\)") {
                pos += 2;
            } else if self.s[pos] == ')' {
                pos += 1;
                break;
            } else {
                pos += 1;
            }
        }
        (None, pos, Some("bad-url"))
    }
    fn consume_unicode_range(&self, mut pos: usize) -> (u32, u32, usize) {
        let n = self.s.len();
        let hex = |c: char| c.is_ascii_hexdigit();
        let start_pos = pos;
        let max = (pos + 6).min(n);
        while pos < max && hex(self.s[pos]) {
            pos += 1;
        }
        let mut start: String = self.s[start_pos..pos].iter().collect();
        let qs = pos;
        while pos < max && self.s[pos] == '?' {
            pos += 1;
        }
        let q = pos - qs;
        let end: String;
        if q > 0 {
            end = start.clone() + &"F".repeat(q);
            start += &"0".repeat(q);
        } else if pos + 1 < n && self.s[pos] == '-' && hex(self.s[pos + 1]) {
            pos += 1;
            let sp = pos;
            let max = (pos + 6).min(n);
            while pos < max && hex(self.s[pos]) {
                pos += 1;
            }
            end = self.s[sp..pos].iter().collect();
        } else {
            end = start.clone();
        }
        let p = |x: &str| u32::from_str_radix(x, 16).unwrap_or(0);
        (p(&start), p(&end), pos)
    }
    /// `[-+]?([0-9]*\.)?[0-9]+([eE][+-]?[0-9]+)?` at pos: (end, is integer)
    fn number(&self, pos: usize) -> Option<(usize, bool)> {
        let s = &self.s;
        let n = s.len();
        let mut p = pos;
        if p < n && (s[p] == '+' || s[p] == '-') {
            p += 1;
        }
        let digits = |mut q: usize| {
            while q < n && s[q].is_ascii_digit() {
                q += 1;
            }
            q
        };
        let a = digits(p);
        let (mut end, mut int) = (0, true);
        // ([0-9]*\.)?[0-9]+ : try with the fraction first (as the regex does)
        if a < n && s[a] == '.' && a + 1 < n && s[a + 1].is_ascii_digit() {
            end = digits(a + 1);
            int = false;
        } else if a > p {
            end = a;
        }
        if end == 0 {
            return None;
        }
        if end < n && (s[end] == 'e' || s[end] == 'E') {
            let mut q = end + 1;
            if q < n && (s[q] == '+' || s[q] == '-') {
                q += 1;
            }
            let d = digits(q);
            if d > q {
                end = d;
                int = false;
            }
        }
        Some((end, int))
    }
}

/// `parse_component_value_list(css, skip_comments)`
pub fn tokenize(css: &str, skip_comments: bool) -> Vec<Tok> {
    let css = css
        .replace('\0', "\u{fffd}")
        .replace("\r\n", "\n")
        .replace(['\r', '\x0c'], "\n");
    let lx = Lexer {
        s: css.chars().collect(),
    };
    let s = &lx.s;
    let n = s.len();
    let mut pos = 0;
    // stack of (tokens so far, end char, kind of the open block, function name)
    let mut stack: Stack = vec![];
    let mut tokens: Vec<Tok> = vec![];
    let mut end_char: Option<char> = None;
    while pos < n {
        let start = pos;
        let c = s[pos];
        if matches!(c, ' ' | '\n' | '\t') {
            pos += 1;
            while lx.ws_at(pos) {
                pos += 1;
            }
            tokens.push(Tok::Whitespace(s[start..pos].iter().collect()));
            continue;
        } else if (c == 'U' || c == 'u')
            && pos + 2 < n
            && s[pos + 1] == '+'
            && (s[pos + 2].is_ascii_hexdigit() || s[pos + 2] == '?')
        {
            let (a, b, p) = lx.consume_unicode_range(pos + 2);
            pos = p;
            tokens.push(Tok::UnicodeRange(a, b));
            continue;
        } else if lx.at(pos, "-->") {
            tokens.push(Tok::Literal("-->".into()));
            pos += 3;
            continue;
        } else if lx.is_ident_start(pos) {
            let (value, p) = lx.consume_ident(pos);
            pos = p;
            if !lx.at(pos, "(") {
                tokens.push(Tok::Ident(value));
                continue;
            }
            pos += 1;
            if ascii_lower(&value) == "url" {
                let mut up = pos;
                while lx.ws_at(up) {
                    up += 1;
                }
                if up >= n || (s[up] != '"' && s[up] != '\'') {
                    let (v, p, err) = lx.consume_url(pos);
                    pos = p;
                    if let Some(v) = v {
                        let mut repr = format!("url({})", serialize_url(&v));
                        match err {
                            Some("eof-in-string") => {
                                repr.truncate(repr.len() - 2);
                            }
                            Some(_) => {
                                repr.pop();
                            }
                            None => {}
                        }
                        tokens.push(Tok::Url { repr });
                    }
                    if let Some(e) = err {
                        tokens.push(Tok::Error(e.into()));
                    }
                    continue;
                }
            }
            open(&mut stack, &mut tokens, &mut end_char, b'f', value, ')');
            continue;
        }
        if let Some((end, _int)) = lx.number(pos) {
            pos = end;
            let repr: String = s[start..pos].iter().collect();
            if pos < n && lx.is_ident_start(pos) {
                let (unit, p) = lx.consume_ident(pos);
                pos = p;
                tokens.push(Tok::Dimension { repr, unit });
            } else if lx.at(pos, "%") {
                pos += 1;
                tokens.push(Tok::Percentage(repr));
            } else {
                tokens.push(Tok::Number(repr));
            }
        } else if c == '@' {
            pos += 1;
            if pos < n && lx.is_ident_start(pos) {
                let (v, p) = lx.consume_ident(pos);
                pos = p;
                tokens.push(Tok::AtKeyword(v));
            } else {
                tokens.push(Tok::Literal("@".into()));
            }
        } else if c == '#' {
            pos += 1;
            if pos < n && (is_name_char(s[pos]) || (s[pos] == '\\' && !lx.at(pos, "\\\n"))) {
                let is_identifier = lx.is_ident_start(pos);
                let (value, p) = lx.consume_ident(pos);
                pos = p;
                tokens.push(Tok::Hash {
                    value,
                    is_identifier,
                });
            } else {
                tokens.push(Tok::Literal("#".into()));
            }
        } else if c == '{' {
            open(
                &mut stack,
                &mut tokens,
                &mut end_char,
                b'{',
                String::new(),
                '}',
            );
            pos += 1;
        } else if c == '[' {
            open(
                &mut stack,
                &mut tokens,
                &mut end_char,
                b'[',
                String::new(),
                ']',
            );
            pos += 1;
        } else if c == '(' {
            open(
                &mut stack,
                &mut tokens,
                &mut end_char,
                b'(',
                String::new(),
                ')',
            );
            pos += 1;
        } else if Some(c) == end_char {
            close_block(&mut stack, &mut tokens, &mut end_char);
            pos += 1;
        } else if matches!(c, '}' | ']' | ')') {
            tokens.push(Tok::Error(c.to_string()));
            pos += 1;
        } else if c == '"' || c == '\'' {
            let (v, p, err) = lx.consume_quoted(pos);
            pos = p;
            if let Some(v) = v {
                let mut repr = format!("\"{}\"", serialize_string_value(&v));
                if err.is_some() {
                    repr.pop();
                }
                tokens.push(Tok::Str { repr });
            }
            if let Some(e) = err {
                tokens.push(Tok::Error(e.into()));
            }
        } else if lx.at(pos, "/*") {
            let body_start = pos + 2;
            let mut q = body_start;
            while q + 1 < n && !(s[q] == '*' && s[q + 1] == '/') {
                q += 1;
            }
            if q + 1 >= n {
                if !skip_comments {
                    tokens.push(Tok::Comment(s[body_start.min(n)..].iter().collect()));
                }
                break;
            }
            if !skip_comments {
                tokens.push(Tok::Comment(s[body_start..q].iter().collect()));
            }
            pos = q + 2;
        } else if lx.at(pos, "<!--") {
            tokens.push(Tok::Literal("<!--".into()));
            pos += 4;
        } else if lx.at(pos, "||") {
            tokens.push(Tok::Literal("||".into()));
            pos += 2;
        } else if matches!(c, '~' | '|' | '^' | '$' | '*') {
            pos += 1;
            if lx.at(pos, "=") {
                pos += 1;
                tokens.push(Tok::Literal(format!("{c}=")));
            } else {
                tokens.push(Tok::Literal(c.to_string()));
            }
        } else {
            tokens.push(Tok::Literal(c.to_string()));
            pos += 1;
        }
    }
    // unclosed blocks are closed at EOF
    while !stack.is_empty() {
        close_block(&mut stack, &mut tokens, &mut end_char);
    }
    tokens
}

type Stack = Vec<(Vec<Tok>, Option<char>, u8, String)>;

fn open(
    stack: &mut Stack,
    tokens: &mut Vec<Tok>,
    end_char: &mut Option<char>,
    kind: u8,
    name: String,
    close: char,
) {
    stack.push((std::mem::take(tokens), *end_char, kind, name));
    *end_char = Some(close);
}

fn close_block(stack: &mut Stack, tokens: &mut Vec<Tok>, end_char: &mut Option<char>) {
    let (mut outer, prev_end, kind, name) = stack.pop().unwrap();
    let inner = std::mem::take(tokens);
    outer.push(match kind {
        b'f' => Tok::Function { name, args: inner },
        b'{' => Tok::Curly(inner),
        b'[' => Tok::Square(inner),
        _ => Tok::Paren(inner),
    });
    *tokens = outer;
    *end_char = prev_end;
}

pub fn serialize_identifier(v: &str) -> String {
    if v == "-" {
        return r"\-".into();
    }
    if let Some(rest) = v.strip_prefix("--") {
        return format!("--{}", serialize_name(rest));
    }
    let (mut out, v) = match v.strip_prefix('-') {
        Some(r) => ("-".to_string(), r),
        None => (String::new(), v),
    };
    let mut cs = v.chars();
    let Some(c) = cs.next() else { return out };
    match c {
        c if is_name_start(c) => out.push(c),
        '\n' => out.push_str(r"\A "),
        '\r' => out.push_str(r"\D "),
        '\x0c' => out.push_str(r"\C "),
        c if c.is_ascii_digit() => out.push_str(&format!("\\{:X} ", c as u32)),
        c => {
            out.push('\\');
            out.push(c);
        }
    }
    out + &serialize_name(cs.as_str())
}

pub fn serialize_name(v: &str) -> String {
    let mut out = String::new();
    for c in v.chars() {
        match c {
            c if is_name_char(c) => out.push(c),
            '\n' => out.push_str(r"\A "),
            '\r' => out.push_str(r"\D "),
            '\x0c' => out.push_str(r"\C "),
            c => {
                out.push('\\');
                out.push(c);
            }
        }
    }
    out
}

fn serialize_string_value(v: &str) -> String {
    let mut out = String::new();
    for c in v.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str(r"\A "),
            '\r' => out.push_str(r"\D "),
            '\x0c' => out.push_str(r"\C "),
            c => out.push(c),
        }
    }
    out
}

fn serialize_url(v: &str) -> String {
    let mut out = String::new();
    for c in v.chars() {
        match c {
            '\'' => out.push_str("\\'"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' ' => out.push_str("\\ "),
            '\t' => out.push_str(r"\9 "),
            '\n' => out.push_str(r"\A "),
            '\r' => out.push_str(r"\D "),
            '\x0c' => out.push_str(r"\C "),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c => out.push(c),
        }
    }
    out
}

fn ser_type(t: &Tok) -> &str {
    match t {
        Tok::Literal(v) => v,
        t => t.kind(),
    }
}

fn bad_pair(a: &str, b: &str) -> bool {
    let i = |x: &str, l: &[&str]| l.contains(&x);
    (i(
        a,
        &[
            "ident",
            "at-keyword",
            "hash",
            "dimension",
            "#",
            "-",
            "number",
        ],
    ) && i(
        b,
        &[
            "ident",
            "function",
            "url",
            "number",
            "percentage",
            "dimension",
            "unicode-range",
        ],
    )) || (i(a, &["ident", "at-keyword", "hash", "dimension"]) && i(b, &["-", "-->"]))
        || (i(a, &["#", "-", "number", "@"]) && i(b, &["ident", "function", "url"]))
        || (i(a, &["unicode-range", ".", "+"]) && i(b, &["number", "percentage", "dimension"]))
        || (a == "@" && i(b, &["ident", "function", "url", "unicode-range", "-"]))
        || (a == "unicode-range" && i(b, &["ident", "function", "?"]))
        || (i(a, &["$", "*", "^", "~", "|"]) && b == "=")
        || (a == "ident" && b == "() block")
        || (a == "|" && b == "|")
        || (a == "/" && b == "*")
}

/// `tinycss2.serialize(nodes)`
pub fn serialize(nodes: &[Tok]) -> String {
    let mut out = String::new();
    ser_to(nodes, &mut out);
    out
}

fn ser_to(nodes: &[Tok], w: &mut String) {
    let mut prev: Option<&str> = None;
    for n in nodes {
        let st = ser_type(n);
        if let Some(p) = prev {
            if bad_pair(p, st) {
                w.push_str("/**/");
            } else if p == "\\" && !matches!(n, Tok::Whitespace(v) if v.starts_with('\n')) {
                w.push('\n');
            }
        }
        ser_node(n, w);
        prev = Some(st);
    }
}

fn ser_node(n: &Tok, w: &mut String) {
    match n {
        Tok::Whitespace(v) | Tok::Literal(v) => w.push_str(v),
        Tok::Ident(v) => w.push_str(&serialize_identifier(v)),
        Tok::AtKeyword(v) => {
            w.push('@');
            w.push_str(&serialize_identifier(v));
        }
        Tok::Hash {
            value,
            is_identifier,
        } => {
            w.push('#');
            w.push_str(&if *is_identifier {
                serialize_identifier(value)
            } else {
                serialize_name(value)
            });
        }
        Tok::Str { repr } | Tok::Url { repr } => w.push_str(repr),
        Tok::UnicodeRange(a, b) => w.push_str(&if a == b {
            format!("U+{a:X}")
        } else {
            format!("U+{a:X}-{b:X}")
        }),
        Tok::Number(r) => w.push_str(r),
        Tok::Percentage(r) => {
            w.push_str(r);
            w.push('%');
        }
        Tok::Dimension { repr, unit } => {
            w.push_str(repr);
            if unit == "e" || unit == "E" || unit.starts_with("e-") || unit.starts_with("E-") {
                w.push_str("\\65 ");
                w.push_str(&serialize_name(&unit[1..]));
            } else {
                w.push_str(&serialize_identifier(unit));
            }
        }
        Tok::Paren(c) => {
            w.push('(');
            ser_to(c, w);
            w.push(')');
        }
        Tok::Square(c) => {
            w.push('[');
            ser_to(c, w);
            w.push(']');
        }
        Tok::Curly(c) => {
            w.push('{');
            ser_to(c, w);
            w.push('}');
        }
        Tok::Function { name, args } => {
            w.push_str(&serialize_identifier(name));
            w.push('(');
            ser_to(args, w);
            // no ')' when the innermost last argument is an unterminated string
            let mut f = n;
            while let Tok::Function { args, .. } = f {
                match args.last() {
                    Some(Tok::Error(k)) if k == "eof-in-string" => return,
                    Some(last) => f = last,
                    None => break,
                }
            }
            w.push(')');
        }
        Tok::Error(k) => match k.as_str() {
            "bad-string" => w.push_str("\"[bad string]\n"),
            "bad-url" => w.push_str("url([bad url])"),
            ")" | "]" | "}" => w.push_str(k),
            _ => {}
        },
        Tok::Comment(v) => {
            w.push_str("/*");
            w.push_str(v);
            w.push_str("*/");
        }
    }
}

/// `parse_stylesheet(css, skip_comments=True, skip_whitespace=True)`
pub fn parse_stylesheet(css: &str) -> Vec<Rule> {
    let toks = tokenize(css, true);
    let mut it = toks.into_iter();
    let mut out = vec![];
    while let Some(t) = it.next() {
        match &t {
            Tok::Whitespace(_) | Tok::Comment(_) => {}
            Tok::Literal(v) if v == "<!--" || v == "-->" => {}
            Tok::AtKeyword(_) => out.push(consume_at_rule(t, &mut it)),
            _ => out.push(consume_qualified_rule(t, &mut it)),
        }
    }
    out
}

fn consume_at_rule(kw: Tok, it: &mut impl Iterator<Item = Tok>) -> Rule {
    let Tok::AtKeyword(k) = kw else {
        unreachable!()
    };
    let mut prelude = vec![];
    let mut content = None;
    for t in it.by_ref() {
        match t {
            Tok::Curly(c) => {
                content = Some(c);
                break;
            }
            t if t.is_lit(";") => break,
            t => prelude.push(t),
        }
    }
    Rule::At {
        lower_keyword: ascii_lower(&k),
        prelude,
        content,
    }
}

fn consume_qualified_rule(first: Tok, it: &mut impl Iterator<Item = Tok>) -> Rule {
    if let Tok::Curly(c) = first {
        return Rule::Qualified {
            prelude: vec![],
            content: c,
        };
    }
    let mut prelude = vec![first];
    for t in it.by_ref() {
        if let Tok::Curly(c) = t {
            return Rule::Qualified {
                prelude,
                content: c,
            };
        }
        prelude.push(t);
    }
    Rule::Error
}

/// `parse_declaration_list(tokens, skip_comments=True, skip_whitespace=True)` on component values
pub fn parse_declaration_list(toks: &[Tok]) -> Vec<Decl> {
    let mut it = toks.iter().cloned();
    let mut out = vec![];
    while let Some(t) = it.next() {
        match &t {
            Tok::Whitespace(_) | Tok::Comment(_) => {}
            Tok::AtKeyword(_) => {
                consume_at_rule(t, &mut it);
                out.push(Decl::Other);
            }
            t if t.is_lit(";") => {}
            _ => {
                let mut rest = vec![];
                for x in it.by_ref() {
                    if x.is_lit(";") {
                        break;
                    }
                    rest.push(x);
                }
                out.push(parse_declaration(t, rest));
            }
        }
    }
    out
}

fn parse_declaration(name: Tok, toks: Vec<Tok>) -> Decl {
    let Tok::Ident(name) = name else {
        return Decl::Other;
    };
    let mut it = toks.into_iter();
    let colon = it
        .by_ref()
        .find(|t| !matches!(t, Tok::Whitespace(_) | Tok::Comment(_)));
    if !colon.is_some_and(|c| c.is_lit(":")) {
        return Decl::Other;
    }
    let mut value = vec![];
    let (mut state, mut bang) = ("value", 0);
    let (mut non_ws, mut simple_block) = (false, false);
    for (i, t) in it.enumerate() {
        if state == "value" && t.is_lit("!") {
            state = "bang";
            bang = i;
        } else if state == "bang" && matches!(&t, Tok::Ident(v) if ascii_lower(v) == "important") {
            state = "important";
        } else if !matches!(t, Tok::Whitespace(_) | Tok::Comment(_)) {
            state = "value";
            if matches!(t, Tok::Curly(_)) {
                if non_ws {
                    simple_block = true;
                } else {
                    non_ws = true;
                }
            } else {
                non_ws = true;
            }
        }
        value.push(t);
    }
    if state == "important" {
        value.truncate(bang);
    }
    if simple_block && non_ws {
        return Decl::Other;
    }
    Decl::Declaration {
        lower_name: ascii_lower(&name),
        name,
        value,
        important: state == "important",
    }
}

/// debugging/oracle dump: one line per rule and declaration
pub fn dump(css: &str) -> String {
    let mut out = String::new();
    for r in parse_stylesheet(css) {
        match r {
            Rule::Error => out.push_str("ERROR\n"),
            Rule::At {
                lower_keyword,
                prelude,
                content,
            } => {
                out.push_str(&format!(
                    "AT\t{lower_keyword}\t{}\t{:?}\n",
                    serialize(&prelude),
                    content.as_deref().map(serialize)
                ));
            }
            Rule::Qualified { prelude, content } => {
                out.push_str(&format!("QR\t{}\n", serialize(&prelude)));
                for d in parse_declaration_list(&content) {
                    match d {
                        Decl::Other => out.push_str("\tOTHER\n"),
                        Decl::Declaration {
                            name,
                            lower_name,
                            value,
                            important,
                        } => {
                            out.push_str(&format!(
                                "\tD\t{name}\t{lower_name}\t{important}\t{}\n",
                                serialize(&value)
                            ));
                        }
                    }
                }
            }
        }
    }
    out
}
