//! Location of the word-frequency lists (see scripts/get_dicts.sh).
use std::path::{Path, PathBuf};

/// `$EBOOK_TOOLKIT_DICT`, else `./dict` in the current directory, else the repository's `dict/` folder.
pub fn dict_dir() -> PathBuf {
    if let Ok(e) = std::env::var("EBOOK_TOOLKIT_DICT")
        && !e.is_empty()
    {
        return PathBuf::from(e);
    }
    if Path::new("dict").is_dir() {
        return std::fs::canonicalize("dict").unwrap_or_else(|_| PathBuf::from("dict"));
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../dict")
}

/// System English word list (`EBOOK_TOOLKIT_SYSTEM_WORDS`, empty to disable), if it exists.
pub fn system_words() -> Option<PathBuf> {
    let p = std::env::var("EBOOK_TOOLKIT_SYSTEM_WORDS")
        .unwrap_or_else(|_| "/usr/share/dict/words".into());
    (!p.is_empty() && Path::new(&p).exists()).then(|| PathBuf::from(p))
}
