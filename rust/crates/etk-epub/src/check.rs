//! Word lists and EPUBCheck (port of the reading side of `epub/check.py`).
use crate::reader::spine_text;
use etk_core::pytext;
use regex::Regex;
use std::sync::LazyLock;

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("{}+", pytext::W)).unwrap());

/// `re.findall(r"\w+", " ".join(texts).lower())`
pub fn words(path: &str) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let joined = spine_text(path)?
        .into_iter()
        .map(|b| b.1)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    Ok(WORD
        .find_iter(&joined)
        .map(|m| m.as_str().to_string())
        .collect())
}

/// (errors, warnings): errors are (ID, message, path of the first location), warnings (ID, message)
pub type EpubcheckResult = (Vec<(String, String, Option<String>)>, Vec<(String, String)>);

fn which(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

/// Run EPUBCheck; None when epubcheck is not installed.
pub fn epubcheck(path: &str) -> Result<Option<EpubcheckResult>, Box<dyn std::error::Error>> {
    if !which("epubcheck") {
        return Ok(None);
    }
    let td = tempfile::tempdir()?;
    let j = td.path().join("c.json");
    std::process::Command::new("epubcheck")
        .arg(path)
        .arg("--json")
        .arg(&j)
        .arg("-q")
        .output()?;
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&j)?)?;
    let s = |m: &serde_json::Value, k: &str| m[k].as_str().unwrap_or_default().to_string();
    let (mut errors, mut warnings) = (vec![], vec![]);
    for m in v["messages"].as_array().into_iter().flatten() {
        match m["severity"].as_str() {
            Some("FATAL" | "ERROR") => {
                let loc = m["locations"]
                    .as_array()
                    .and_then(|l| l.first())
                    .and_then(|l| l["path"].as_str())
                    .map(String::from);
                errors.push((s(m, "ID"), s(m, "message"), loc));
            }
            Some("WARNING") => warnings.push((s(m, "ID"), s(m, "message"))),
            _ => {}
        }
    }
    Ok(Some((errors, warnings)))
}

/// (words in, words out, words lost, first differences as (before, after))
pub type Comparison = (usize, usize, usize, Vec<(String, String)>);

/// Words of src missing from out (reading order): (words in, words out, lost, first differences)
pub fn compare(src: &str, out: &str) -> Result<Comparison, Box<dyn std::error::Error>> {
    compare_limit(src, out, 400_000)
}

/// `compare` switching to a multiset comparison from `limit` words on
pub fn compare_limit(
    src: &str,
    out: &str,
    limit: usize,
) -> Result<Comparison, Box<dyn std::error::Error>> {
    let (w0, w1) = (words(src)?, words(out)?);
    let (mut lost, mut diffs) = (0, vec![]);
    if w0 == w1 {
        return Ok((w0.len(), w1.len(), 0, diffs));
    }
    let head = |s: String| s.chars().take(200).collect::<String>();
    if w0.len() < limit {
        for o in etk_core::difflib::SequenceMatcher::new(&w0, &w1).get_opcodes() {
            use etk_core::difflib::Tag;
            if matches!(o.tag, Tag::Delete | Tag::Replace) {
                lost += o.a2 - o.a1;
                if diffs.len() < 20 {
                    diffs.push((
                        head(w0[o.a1..o.a2].join(" ")),
                        head(w1[o.b1..o.b2].join(" ")),
                    ));
                }
            }
        }
    } else {
        // very large books: multiset comparison (Counter subtraction, most_common order)
        let mut c: Vec<(String, i64)> = vec![];
        let mut idx: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for w in &w0 {
            match idx.get(w) {
                Some(&i) => c[i].1 += 1,
                None => {
                    idx.insert(w.clone(), c.len());
                    c.push((w.clone(), 1));
                }
            }
        }
        for w in &w1 {
            if let Some(&i) = idx.get(w) {
                c[i].1 -= 1;
            }
        }
        let mut d: Vec<(String, i64)> = c.into_iter().filter(|x| x.1 > 0).collect();
        lost = d.iter().map(|x| x.1 as usize).sum();
        d.sort_by_key(|x| -x.1); // stable: ties keep first-seen order, as most_common does
        diffs = d
            .into_iter()
            .take(20)
            .map(|(w, _)| (w, String::new()))
            .collect();
    }
    Ok((w0.len(), w1.len(), lost, diffs))
}

/// Rebuild SRC into OUT and prove nothing was lost; the report as Python's `check()` returns it.
pub fn check(src: &str, out: &str, meta: Option<&serde_json::Value>) -> serde_json::Value {
    use serde_json::{Value, json};
    let mut rep = serde_json::Map::new();
    rep.insert("source".into(), json!(src));
    rep.insert("output".into(), json!(out));
    match crate::rebuild::rebuild(src, out, meta) {
        Ok(stats) => {
            rep.insert(
                "rebuild".into(),
                serde_json::from_str(&stats).unwrap_or(Value::String(stats)),
            );
        }
        Err(e) => {
            // Python prefixes the exception class name; Rust errors have none, so only the message is kept
            let msg: String = e.to_string().chars().take(800).collect();
            rep.insert("error".into(), json!(msg));
            return Value::Object(rep);
        }
    }
    match epubcheck(out) {
        Ok(None) => {
            rep.insert("epubcheck".into(), json!("not installed"));
        }
        Ok(Some((e, w))) => {
            rep.insert(
                "errors".into(),
                json!(
                    e.iter()
                        .map(|(a, b, c)| json!([a, b, c]))
                        .collect::<Vec<_>>()
                ),
            );
            rep.insert(
                "warnings".into(),
                json!(w.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>()),
            );
        }
        Err(e) => {
            rep.insert("error".into(), json!(format!("epubcheck: {e}")));
            return Value::Object(rep);
        }
    }
    match compare(src, out) {
        Ok((a, b, lost, diffs)) => {
            rep.insert("words_in".into(), json!(a));
            rep.insert("words_out".into(), json!(b));
            rep.insert("words_lost".into(), json!(lost));
            rep.insert(
                "diff".into(),
                json!(
                    diffs
                        .iter()
                        .map(|(x, y)| json!({"before": x, "after": y}))
                        .collect::<Vec<_>>()
                ),
            );
            let empty = |k: &str| {
                rep.get(k)
                    .and_then(|v| v.as_array())
                    .is_none_or(|a| a.is_empty())
            };
            let perfect = empty("errors") && empty("warnings") && lost == 0;
            rep.insert("perfect".into(), json!(perfect));
        }
        Err(e) => {
            rep.insert("error".into(), json!(format!("compare: {e}")));
        }
    }
    Value::Object(rep)
}
