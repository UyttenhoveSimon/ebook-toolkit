//! Word-level differences between two EPUBs (port of `util/textdiff.py`).
use crate::reader::spine_text;
use etk_core::difflib::{SequenceMatcher, Tag};
use etk_core::pytext;
use std::collections::HashMap;

/// ((before, after), count)
pub type Change = ((String, String), usize);

pub fn words(path: &str) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let joined = spine_text(path)?
        .into_iter()
        .map(|b| b.1)
        .collect::<Vec<_>>()
        .join(" ");
    Ok(pytext::split(&joined)
        .into_iter()
        .map(str::to_string)
        .collect())
}

fn cut(ws: &[String]) -> String {
    ws.join(" ").chars().take(60).collect()
}

/// Distinct (before, after) changes with their counts, most frequent first (ties: first seen first).
pub fn diff(a: &str, b: &str) -> Result<Vec<Change>, Box<dyn std::error::Error>> {
    let (a, b) = (words(a)?, words(b)?);
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut count: HashMap<(String, String), usize> = HashMap::new();
    for o in SequenceMatcher::new(&a, &b).get_opcodes() {
        if o.tag != Tag::Equal {
            let k = (cut(&a[o.a1..o.a2]), cut(&b[o.b1..o.b2]));
            if !count.contains_key(&k) {
                seen.push(k.clone());
            }
            *count.entry(k).or_default() += 1;
        }
    }
    let mut out: Vec<_> = seen
        .into_iter()
        .map(|k| {
            let c = count[&k];
            (k, c)
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.1)); // stable, like Counter.most_common
    Ok(out)
}
