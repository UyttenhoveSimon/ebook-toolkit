//! Whole-library commands: calibre, batch, fetch, epubcheck (ports of `library/*.py` and `qa/epubcheck.py`).
use etk_core::pyjson::dumps;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn err<E: std::fmt::Display>(e: E) -> Box<dyn std::error::Error + Send + Sync> {
    e.to_string().into()
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn which(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

/// Map `items` over `jobs` threads, results in input order (ThreadPoolExecutor.map), `each` called in order.
fn pmap<T: Sync, R: Send>(
    items: &[T],
    jobs: usize,
    f: impl Fn(&T) -> R + Sync,
    mut each: impl FnMut(&R),
) -> Vec<R> {
    use std::sync::mpsc;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, R)>();
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
            let tx = tx.clone();
            let (next, f) = (&next, &f);
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(x) = items.get(i) else { break };
                    if tx.send((i, f(x))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut pending: std::collections::BTreeMap<usize, R> = Default::default();
        let mut out = vec![];
        for (i, r) in rx {
            pending.insert(i, r);
            while let Some(r) = pending.remove(&out.len()) {
                each(&r);
                out.push(r);
            }
        }
        out
    })
}

// ------------------------------------------------------------------ epubcheck

/// every `**/*.epub` under ROOT (hidden names skipped, as glob does), sorted
fn epubs_under(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "epub") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// `ebook-toolkit epubcheck ROOT [--json FILE] [--jobs N]`; returns the exit code
pub fn epubcheck_all(root: &str, json_out: Option<&str>, jobs: usize) -> Res<i32> {
    let files = epubs_under(Path::new(root));
    let res = pmap(
        &files,
        jobs,
        |f| {
            etk_epub::check::epubcheck(&f.to_string_lossy())
                .ok()
                .flatten()
        },
        |_| {},
    );
    let mut summary = Map::new();
    for (f, r) in files.iter().zip(&res) {
        let v = match r {
            None => Value::Null,
            Some((e, w)) => json!({"errors": e.len(), "warnings": w.len()}),
        };
        summary.insert(f.to_string_lossy().into_owned(), v);
    }
    if let Some(j) = json_out {
        std::fs::write(j, dumps(&Value::Object(summary.clone()), false, Some(1)))?;
    }
    let mut nbad = 0;
    for (f, s) in &summary {
        let (e, w) = (
            s["errors"].as_u64().unwrap_or(0),
            s["warnings"].as_u64().unwrap_or(0),
        );
        if e + w > 0 {
            nbad += 1;
            println!("{e:4} errors {w:4} warnings  {f}");
        }
    }
    println!(
        "{}/{} EPUBs without errors or warnings",
        summary.len() - nbad,
        summary.len()
    );
    Ok(if nbad == 0 { 0 } else { 1 })
}

// ------------------------------------------------------------------ calibre

const LANG: [(&str, &str); 8] = [
    ("fra", "fr"),
    ("eng", "en"),
    ("deu", "de"),
    ("ita", "it"),
    ("spa", "es"),
    ("lat", "la"),
    ("nld", "nl"),
    ("por", "pt"),
];

pub struct CalibreArgs {
    pub library: String,
    pub workdir: String,
    pub apply: bool,
    pub backup: Option<String>,
    pub ids: Option<Vec<String>>,
    pub jobs: usize,
    pub reflow: bool,
    pub lang_dict: Option<String>,
}

fn calibre_books(lib: &str) -> Res<Vec<Value>> {
    let out = Command::new("calibredb")
        .args([
            "--with-library",
            lib,
            "list",
            "--for-machine",
            "-f",
            "title,authors,languages,uuid,formats",
        ])
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "calibredb list failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    let books: Vec<Value> = serde_json::from_slice(&out.stdout)?;
    Ok(books
        .into_iter()
        .filter(|b| {
            b["formats"].as_array().is_some_and(|f| {
                f.iter().any(|f| {
                    f.as_str()
                        .is_some_and(|f| f.to_lowercase().ends_with(".epub"))
                })
            })
        })
        .collect())
}

fn needs_reflow(epub: &str, dicts: &etk_epub::analyze::Dicts) -> bool {
    let (m, _) = etk_epub::analyze::analyse(epub, dicts);
    let Some(words) = m.get("words").and_then(|w| w.as_f64()) else {
        return false;
    };
    if !m.contains_key("unk_rate") {
        return false;
    }
    let per_k =
        m.get("para_break").and_then(|v| v.as_f64()).unwrap_or(0.0) / words.max(1.0) * 1000.0;
    per_k >= 0.8
}

fn calibre_one(
    book: &Value,
    a: &CalibreArgs,
    backup: &str,
    dicts: Option<&etk_epub::analyze::Dicts>,
) -> Value {
    let bid = book["id"].to_string();
    let src = book["formats"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f.as_str())
        .find(|f| f.to_lowercase().ends_with(".epub"))
        .unwrap();
    let d = Path::new(src).parent().unwrap();
    let lang3 = book["languages"]
        .as_array()
        .and_then(|l| l.first())
        .and_then(|l| l.as_str())
        .unwrap_or("eng");
    let lang = LANG.iter().find(|(k, _)| *k == lang3).map_or("en", |x| x.1);
    let authors: Value = match &book["authors"] {
        Value::String(s) => json!(s.split(" & ").collect::<Vec<_>>()),
        v => v.clone(),
    };
    let cover = d.join("cover.jpg");
    let meta = json!({
        "title": book["title"], "authors": authors, "language": lang, "uuid": book.get("uuid").cloned().unwrap_or(Value::Null),
        "cover": if cover.exists() { json!(cover.to_string_lossy()) } else { Value::Null },
    });
    let mut work_src = src.to_string();
    if dicts.is_some_and(|dc| needs_reflow(src, dc)) {
        work_src = format!("{}/{bid}.reflow.epub", a.workdir);
        let dir = a
            .lang_dict
            .clone()
            .unwrap_or_else(|| etk_core::dicts::dict_dir().to_string_lossy().into_owned());
        if let Err(e) = etk_epub::repair::reflow(
            src,
            &work_src,
            &dir,
            lang,
            &format!("{}/{bid}.reflow.log", a.workdir),
        ) {
            return json!({"id": bid, "title": book["title"], "error": head(&e.to_string(), 800)});
        }
    }
    let out = format!("{}/{bid}.epub", a.workdir);
    let mut rep = match etk_epub::check::check(&work_src, &out, Some(&meta)) {
        Value::Object(m) => m,
        _ => unreachable!(),
    };
    rep.insert("id".into(), json!(bid));
    rep.insert("title".into(), book["title"].clone());
    rep.insert("reflowed".into(), json!(work_src != src));
    if a.apply && rep.get("perfect") == Some(&json!(true)) && !rep.contains_key("error") {
        let r = (|| -> Res<bool> {
            std::fs::create_dir_all(backup)?;
            let dst = format!(
                "{backup}/{bid}_{}",
                Path::new(src).file_name().unwrap().to_string_lossy()
            );
            std::fs::copy(src, &dst)?;
            std::fs::File::options()
                .write(true)
                .open(&dst)?
                .set_modified(std::fs::metadata(src)?.modified()?)?;
            let st = Command::new("calibredb")
                .args(["--with-library", &a.library, "add_format", &bid, &out])
                .output()?;
            Ok(st.status.success())
        })();
        rep.insert("applied".into(), json!(r.unwrap_or(false)));
    }
    Value::Object(rep)
}

fn pystr_value(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".into(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// `ebook-toolkit calibre`: rebuild every EPUB of a Calibre library (dry run unless apply)
pub fn calibre(a: CalibreArgs) -> Res<()> {
    std::fs::create_dir_all(&a.workdir)?;
    let backup = a
        .backup
        .clone()
        .unwrap_or_else(|| format!("{}/originals", a.workdir));
    let mut books = calibre_books(&a.library)?;
    if let Some(ids) = a.ids.as_ref().filter(|i| !i.is_empty()) {
        books.retain(|b| ids.contains(&b["id"].to_string()));
    }
    let dicts = if a.reflow {
        let dir = a
            .lang_dict
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(etk_core::dicts::dict_dir);
        Some(etk_epub::analyze::load_dicts(&dir)?)
    } else {
        None
    };
    let mut report: Vec<Value> = vec![];
    let mut write_err = None;
    pmap(
        &books,
        a.jobs,
        |b| calibre_one(b, &a, &backup, dicts.as_ref()),
        |rep| {
            report.push(rep.clone());
            let flag = if rep.get("perfect") == Some(&json!(true)) {
                "OK "
            } else {
                "!! "
            };
            let n = |k: &str| rep.get(k).and_then(|v| v.as_array()).map_or(0, |v| v.len());
            println!(
                "{flag} {} {} errors {} warnings {} lost {} {}",
                pystr_value(rep.get("id")),
                head(&pystr_value(rep.get("title")), 60),
                n("errors"),
                n("warnings"),
                pystr_value(rep.get("words_lost")),
                if rep.get("applied") == Some(&json!(true)) {
                    "applied"
                } else {
                    ""
                }
            );
            if let Err(e) = std::fs::write(
                format!("{}/report.json", a.workdir),
                dumps(&Value::Array(report.clone()), false, Some(1)),
            ) {
                write_err = Some(e);
            }
        },
    );
    if let Some(e) = write_err {
        return Err(e.into());
    }
    let perfect = report
        .iter()
        .filter(|r| r.get("perfect") == Some(&json!(true)))
        .count();
    println!(
        "{perfect}/{} perfect{}",
        report.len(),
        if a.apply {
            " (applied)"
        } else {
            " (dry run: use --apply to replace)"
        }
    );
    Ok(())
}

// ------------------------------------------------------------------ batch

const L3: [(&str, &str); 8] = [
    ("en", "eng"),
    ("fr", "fra"),
    ("de", "deu"),
    ("it", "ita"),
    ("es", "spa"),
    ("nl", "nld"),
    ("pt", "por"),
    ("la", "lat"),
];

pub struct BatchArgs {
    pub csv: String,
    pub outdir: String,
    pub jobs: usize,
    pub force_ocr: bool,
    pub render: bool,
}

fn chars_per_page(pdf: &str) -> Res<f64> {
    let d = mupdf::Document::open(pdf).map_err(err)?;
    let n = d.page_count().map_err(err)? as usize;
    let idx: Vec<usize> = (0..n).step_by((n / 20).max(1)).collect();
    let mut tot = 0;
    for &i in &idx {
        let p = d.load_page(i as i32).map_err(err)?;
        tot += etk_core::pystr::strip(&etk_pdf::mu::plain_text(&p).map_err(err)?)
            .chars()
            .count();
    }
    Ok(tot as f64 / idx.len().max(1) as f64)
}

fn batch_one(n: usize, row: &Map<String, Value>, a: &BatchArgs) -> Map<String, Value> {
    let w = format!("{}/{n:03}", a.outdir);
    let mut res = Map::new();
    res.insert("n".into(), json!(n));
    res.extend(row.clone());
    let s = |k: &str| {
        row.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let r = (|| -> Res<()> {
        std::fs::create_dir_all(&w)?;
        let mut src = s("path");
        if src.to_lowercase().ends_with(".djvu") {
            let st = Command::new("ddjvu")
                .args(["-format=pdf", &src, &format!("{w}/src.pdf")])
                .output()?;
            if !st.status.success() {
                return Err(
                    format!("ddjvu failed: {}", String::from_utf8_lossy(&st.stderr)).into(),
                );
            }
            src = format!("{w}/src.pdf");
        }
        let cpp = chars_per_page(&src)?;
        res.insert("chars_per_page".into(), json!(cpp.round_ties_even() as i64));
        if a.force_ocr || cpp < 150.0 {
            let lang = s("lang");
            let l3 = L3.iter().find(|x| x.0 == lang).map_or("eng", |x| x.1);
            let mode = if a.force_ocr {
                "--force-ocr"
            } else {
                "--skip-text"
            };
            let st = Command::new("ocrmypdf")
                .args([
                    mode,
                    "--oversample",
                    "400",
                    "-l",
                    l3,
                    "-O",
                    "0",
                    "--jobs",
                    "4",
                    &src,
                    &format!("{w}/ocr.pdf"),
                ])
                .output()?;
            if !matches!(st.status.code(), Some(0 | 6)) {
                let e = String::from_utf8_lossy(&st.stderr);
                let c: Vec<char> = e.chars().collect();
                return Err(format!(
                    "ocr failed: {}",
                    c[c.len().saturating_sub(300)..].iter().collect::<String>()
                )
                .into());
            }
            src = format!("{w}/ocr.pdf");
            res.insert("ocr".into(), json!(true));
        }
        let raw = format!("{w}/raw.epub");
        let st = etk_pdf::convert::convert(&src, &raw, &s("title"), &s("author"), &s("lang"))
            .map_err(err)?;
        let mut stats = Map::new();
        stats.insert("chapters".into(), json!(st.chapters));
        stats.insert("images".into(), json!(st.images));
        stats.insert("words".into(), json!(st.words));
        stats.insert(
            "body".into(),
            if st.body_default {
                json!(10)
            } else {
                json!(st.body)
            },
        );
        stats.insert("running".into(), json!(st.running));
        res.insert("convert".into(), Value::Object(stats));
        let v = etk_pdf::verify::verify(&src, &raw).map_err(err)?;
        std::fs::write(
            format!("{w}/verify.txt"),
            etk_pdf::verify::format_report(&v),
        )?;
        res.insert("pages_checked".into(), json!(v.pages_checked));
        res.insert("pages_below_97pct".into(), json!(v.below97.len()));
        let rep = etk_epub::check::check(&raw, &format!("{w}/book.epub"), None);
        let n = |k: &str| rep.get(k).and_then(|v| v.as_array()).map_or(0, |v| v.len());
        res.insert("epubcheck_errors".into(), json!(n("errors")));
        res.insert("epubcheck_warnings".into(), json!(n("warnings")));
        res.insert(
            "perfect_structure".into(),
            rep.get("perfect").cloned().unwrap_or(Value::Null),
        );
        if a.render && which("ebook-convert") {
            etk_pdf::preview::montage(&format!("{w}/book.epub"), &format!("{w}/montage.png"))
                .map_err(err)?;
        }
        Ok(())
    })();
    if let Err(e) = r {
        res.insert("error".into(), json!(head(&e.to_string(), 500)));
    }
    res
}

/// `ebook-toolkit batch books.csv OUTDIR`: OCR + convert + verify + validate many PDFs
pub fn batch(a: BatchArgs) -> Res<()> {
    std::fs::create_dir_all(&a.outdir)?;
    let mut rd = csv::Reader::from_path(&a.csv)?;
    let hdr: Vec<String> = rd.headers()?.iter().map(String::from).collect();
    let rows: Vec<Map<String, Value>> = rd
        .records()
        .map(|r| {
            r.map(|r| {
                hdr.iter()
                    .cloned()
                    .zip(r.iter().map(|x| json!(x)))
                    .collect()
            })
        })
        .collect::<Result<_, _>>()?;
    let items: Vec<(usize, &Map<String, Value>)> = rows.iter().enumerate().collect();
    let mut out: Vec<Value> = vec![];
    let mut write_err = None;
    pmap(
        &items,
        a.jobs,
        |(n, row)| batch_one(*n, row, &a),
        |r| {
            out.push(Value::Object(r.clone()));
            let mut line = Map::new();
            for k in [
                "n",
                "title",
                "ocr",
                "pages_checked",
                "pages_below_97pct",
                "epubcheck_errors",
                "epubcheck_warnings",
                "error",
            ] {
                line.insert(k.into(), r.get(k).cloned().unwrap_or(Value::Null));
            }
            println!("{}", dumps(&Value::Object(line), false, None));
            if let Err(e) = std::fs::write(
                format!("{}/summary.json", a.outdir),
                dumps(&Value::Array(out.clone()), false, Some(1)),
            ) {
                write_err = Some(e);
            }
        },
    );
    match write_err {
        Some(e) => Err(e.into()),
        None => Ok(()),
    }
}

// ------------------------------------------------------------------ fetch

const UA: &str = "ebook-toolkit/0.1";

fn text_size(path: &str) -> Res<usize> {
    use std::io::Read;
    let re = regex::Regex::new(r"\.x?html?$").unwrap();
    let tag = regex::bytes::Regex::new(r"<[^>]+>").unwrap();
    let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let mut n = 0;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        if f.name().is_ok_and(|n| re.is_match(&n)) {
            let mut b = vec![];
            f.read_to_end(&mut b)?;
            n += tag.replace_all(&b, &b""[..]).len();
        }
    }
    Ok(n)
}

/// `zipfile.ZipFile(p).testzip()`: every member reads back with a good CRC
fn testzip(path: &str) -> Res<()> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    for i in 0..z.len() {
        std::io::copy(&mut z.by_index(i)?, &mut std::io::sink())?;
    }
    Ok(())
}

fn source_url(src: &str, lang: &str) -> Res<String> {
    if let Some(id) = src.strip_prefix("G:") {
        return Ok(format!(
            "https://www.gutenberg.org/ebooks/{id}.epub3.images"
        ));
    }
    if let Some(page) = src.strip_prefix("W:") {
        let q = |s: &str| {
            // urllib.parse.urlencode: quote_plus
            let mut o = String::new();
            for b in s.bytes() {
                match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                        o.push(b as char)
                    }
                    b' ' => o.push('+'),
                    _ => o.push_str(&format!("%{b:02X}")),
                }
            }
            o
        };
        return Ok(format!(
            "https://ws-export.wmcloud.org/?format=epub-3&lang={}&page={}&fonts=",
            q(lang),
            q(page)
        ));
    }
    Err(format!("unknown source {}", etk_core::pyre::repr(src)).into())
}

/// Download the books of MANIFEST (`SOURCE|title|author|lang`) into OUTDIR; returns the exit code.
pub fn fetch(manifest: &str, outdir: &str) -> Res<i32> {
    let text = std::fs::read_to_string(manifest)?;
    let items: Vec<Vec<String>> = text
        .split_inclusive('\n')
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            l.trim_end_matches('\n')
                .split('|')
                .map(String::from)
                .collect()
        })
        .collect();
    std::fs::create_dir_all(outdir)?;
    let stp = format!("{outdir}/status.json");
    let mut status: Map<String, Value> = if Path::new(&stp).exists() {
        serde_json::from_slice(&std::fs::read(&stp)?)?
    } else {
        Map::new()
    };
    let sleep = |s: u64| std::thread::sleep(std::time::Duration::from_secs(s));
    for (i, it) in items.iter().enumerate() {
        let [src, title, author, lang] = &it[..] else {
            return Err(format!("bad manifest line: {}", it.join("|")).into());
        };
        let key = format!("{i:03}");
        if status.get(&key).and_then(|s| s.get("ok")) == Some(&json!(true)) {
            continue;
        }
        let d = format!("{outdir}/{key}");
        std::fs::create_dir_all(&d)?;
        let p = format!("{d}/book.epub");
        let url = source_url(src, lang)?;
        let mut e: Option<String> = None;
        for attempt in 0..3u64 {
            let r = Command::new("curl")
                .args(["-sSL", "-f", "-m", "900", "-A", UA, "-o", &p, &url])
                .output()?;
            e = if r.status.success() {
                None
            } else {
                Some(head(String::from_utf8_lossy(&r.stderr).trim(), 200))
            };
            if e.is_none() {
                match testzip(&p) {
                    Ok(()) => break,
                    Err(x) => e = Some(head(&format!("bad zip {x}"), 200)),
                }
            }
            sleep(60 * (attempt + 1));
        }
        let ts = if e.is_none() {
            text_size(&p).ok()
        } else {
            None
        };
        let ok = e.is_none() && ts.is_some_and(|t| t > 15000);
        status.insert(
            key.clone(),
            json!({"src": src, "title": title, "author": author, "lang": lang, "ok": ok, "err": e, "text": ts, "path": p}),
        );
        println!(
            "{key} {} {} {title} {}",
            if ok { "OK " } else { "BAD" },
            ts.map_or("None".into(), |t| t.to_string()),
            e.as_deref().unwrap_or("")
        );
        std::fs::write(&stp, dumps(&Value::Object(status.clone()), false, Some(1)))?;
        sleep(if src.starts_with("W:") { 15 } else { 2 });
    }
    Ok(if status.values().all(|v| v["ok"] == json!(true)) {
        0
    } else {
        1
    })
}
