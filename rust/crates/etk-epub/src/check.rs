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
