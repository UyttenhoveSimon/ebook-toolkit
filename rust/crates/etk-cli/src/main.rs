//! ebook-toolkit command line.
use clap::{Parser, Subcommand};

mod library;

#[derive(Parser)]
#[command(name = "ebook-toolkit", version, about = "EPUB/PDF cleaning toolkit")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the reading-order text blocks of an EPUB as JSON lines [kind, text, file]
    SpineText { epub: String },
    /// Print the words of an EPUB (lowercased, as the word proof compares them), one per line
    Words { epub: String },
    /// Parse and re-serialise every XHTML member (as lxml would): prints "name\tlength\thash" or "name\tERR"
    XmlRoundtrip { epub: String },
    /// Print one member parsed and re-serialised
    XmlDump { epub: String, member: String },
    /// Apply hand-made text corrections (JSON) to an EPUB, verifiably
    Correct {
        src: String,
        dst: String,
        corrections: String,
        #[arg(long)]
        log: Option<String>,
    },
    /// Conservative fixes of text artifacts (page markers, spaced apostrophes, broken hyphens, lost dashes)
    Polish {
        src: String,
        dst: String,
        #[arg(long)]
        dict: Option<String>,
        #[arg(long, default_value = "en")]
        lang: String,
        #[arg(long)]
        log: Option<String>,
        /// print the fixes by kind as a JSON object
        #[arg(long)]
        json: bool,
    },
    /// Minimal structural EPUB repair
    Fix { src: String, dst: String },
    /// Repair EPUB text damaged by bad PDF conversions
    Repair {
        src: String,
        dst: String,
        #[arg(long)]
        dict: Option<String>,
        #[arg(long, default_value = "en")]
        lang: String,
        #[arg(long, default_value = "/dev/null")]
        log: String,
    },
    /// Debug: tinycss2-style dump of a stylesheet read from stdin
    #[command(hide = true)]
    CssDump,
    /// Debug: text lines of PDF pages as JSON (one page per line), as `pdf.extract.page_lines` gives them
    #[command(hide = true)]
    PdfLines {
        pdf: String,
        from: Option<i32>,
        to: Option<i32>,
    },
    /// Debug: figure regions and rotated areas of each page (`figure_regions(page, page_lines(page))`)
    #[command(hide = true)]
    PdfFigs {
        pdf: String,
        from: Option<i32>,
        to: Option<i32>,
    },
    /// Debug: `page.get_text("dict", sort=True)` of one page as JSON
    #[command(hide = true)]
    PdfDict { pdf: String, page: i32 },
    /// Rebuild an EPUB into strict EPUB 3 (text unchanged); META is an optional JSON file
    Rebuild {
        src: String,
        dst: String,
        meta: Option<String>,
    },
    /// Convert a PDF to a reflowable EPUB 3
    Convert {
        pdf: String,
        out: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        author: String,
        #[arg(long, default_value = "en")]
        lang: String,
    },
    /// OCR + convert + verify + validate many PDFs from a CSV (path,title,author,lang)
    Batch {
        csv: String,
        outdir: String,
        #[arg(long, default_value_t = 3)]
        jobs: usize,
        #[arg(long)]
        force_ocr: bool,
        #[arg(long)]
        render: bool,
    },
    /// Page-by-page check of a PDF -> EPUB conversion
    Verify {
        pdf: String,
        epub: String,
        /// print the full result as JSON instead of the report
        #[arg(long)]
        json: bool,
    },
    /// Write a copy of PDF with two-page spreads split into single pages to OUT; prints true, or false when the
    /// PDF is not a spread book or the engine is hayro, which reads spreads as single pages itself (nothing written)
    #[command(hide = true)]
    SplitSpreads { pdf: String, out: String },
    /// Rebuild + EPUBCheck + word-by-word proof that nothing was lost
    Check {
        src: String,
        out: String,
        /// JSON with title/authors/language/uuid/cover
        #[arg(long)]
        meta: Option<String>,
        /// write the full report here
        #[arg(long)]
        json: Option<String>,
    },
    /// Clean a whole Calibre library (dry run by default)
    Calibre {
        library: String,
        workdir: String,
        #[arg(long)]
        apply: bool,
        #[arg(long)]
        backup: Option<String>,
        #[arg(long, num_args = 0..)]
        ids: Option<Vec<String>>,
        #[arg(long, default_value_t = 3)]
        jobs: usize,
        #[arg(long)]
        reflow: bool,
        #[arg(long)]
        lang_dict: Option<String>,
    },
    /// Text-quality report for a whole library
    Analyze {
        library: String,
        outdir: String,
        #[arg(long)]
        dict: Option<String>,
    },
    /// Run EPUBCheck on every EPUB of a folder tree
    Epubcheck {
        root: String,
        #[arg(long)]
        json: Option<String>,
        #[arg(long, default_value_t = 4)]
        jobs: usize,
    },
    /// Download public-domain books (Gutenberg, Wikisource)
    Fetch { manifest: String, outdir: String },
    /// Render sample pages of an EPUB to a PNG
    Preview { epub: String, png: String },
    /// Show word-level differences between two EPUBs
    Diff {
        a: String,
        b: String,
        #[arg(short, default_value_t = 60)]
        n: usize,
    },
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Fix { src, dst } => {
            let ch = etk_epub::fix::fix(&src, &dst).map_err(|e| anyhow::anyhow!("{e}"))?;
            let first: Vec<String> = ch.iter().take(8).map(|c| etk_core::pyre::repr(c)).collect();
            println!("{} [{}]", ch.len(), first.join(", "));
        }
        Cmd::Repair {
            src,
            dst,
            dict,
            lang,
            log,
        } => {
            let dir =
                dict.unwrap_or_else(|| etk_core::dicts::dict_dir().to_string_lossy().into_owned());
            let st = etk_epub::repair::reflow(&src, &dst, &dir, &lang, &log)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let s: Vec<String> = st.iter().map(|(k, v)| format!("{k}={v}")).collect();
            println!("{}", s.join(" "));
        }
        Cmd::PdfLines { pdf, from, to } => {
            let doc = etk_pdf::pdf::Doc::open(pdf.as_str()).map_err(|e| anyhow::anyhow!("{e}"))?;
            let n = doc.page_count().map_err(|e| anyhow::anyhow!("{e}"))? as i32;
            for p in from.unwrap_or(0)..to.unwrap_or(n).min(n) {
                let page = doc.page(p as usize).map_err(|e| anyhow::anyhow!("{e}"))?;
                let lines =
                    etk_pdf::extract::page_lines(&page).map_err(|e| anyhow::anyhow!("{e}"))?;
                let v: Vec<serde_json::Value> = lines
                    .iter()
                    .map(|l| {
                        serde_json::json!([
                            l.text,
                            [l.bbox.x0, l.bbox.y0, l.bbox.x1, l.bbox.y1],
                            l.size,
                            l.bold,
                            l.ital,
                            l.mono,
                            [l.dir.0, l.dir.1],
                            l.toc,
                            l.aside
                        ])
                    })
                    .collect();
                println!("{}", serde_json::json!([p, v]));
            }
        }
        Cmd::PdfFigs { pdf, from, to } => {
            let doc = etk_pdf::pdf::Doc::open(pdf.as_str()).map_err(|e| anyhow::anyhow!("{e}"))?;
            let n = doc.page_count().map_err(|e| anyhow::anyhow!("{e}"))? as i32;
            let cache = etk_pdf::layout::Cache::default();
            for p in from.unwrap_or(0)..to.unwrap_or(n).min(n) {
                let page = doc.page(p as usize).map_err(|e| anyhow::anyhow!("{e}"))?;
                let e = |e| anyhow::anyhow!("{e}");
                let lines = etk_pdf::extract::page_lines(&page).map_err(e)?;
                let pg = etk_pdf::layout::Pg {
                    page: &page,
                    pno: p as usize,
                    rect: page.bound(),
                    cache: &cache,
                };
                let (figs, rot) = etk_pdf::layout::figure_regions(&pg, &lines)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let f: Vec<_> = figs.iter().map(|r| [r.x0, r.y0, r.x1, r.y1]).collect();
                let r: Vec<_> = rot.iter().map(|(k, a)| serde_json::json!([k, a])).collect();
                println!("{}", serde_json::json!([p, f, r]));
            }
        }
        Cmd::PdfDict { pdf, page } => {
            let doc = etk_pdf::pdf::Doc::open(pdf.as_str()).map_err(|e| anyhow::anyhow!("{e}"))?;
            let page = doc
                .page(page as usize)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let flags = etk_pdf::types::TEXTFLAGS_DICT & !etk_pdf::types::TEXT_PRESERVE_IMAGES;
            for b in page
                .text_dict(flags, true)
                .map_err(|e| anyhow::anyhow!("{e}"))?
            {
                let lines: Vec<serde_json::Value> = b
                    .lines
                    .iter()
                    .map(|l| {
                        let t: String = l.spans.iter().map(|s| s.text.as_str()).collect();
                        serde_json::json!([t, [l.bbox.x0, l.bbox.y0, l.bbox.x1, l.bbox.y1]])
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::json!([[b.bbox.x0, b.bbox.y0, b.bbox.x1, b.bbox.y1], lines])
                );
            }
        }
        Cmd::CssDump => {
            let mut b = Vec::new();
            std::io::Read::read_to_end(&mut std::io::stdin(), &mut b)?;
            print!(
                "{}",
                etk_epub::css::dump(&etk_epub::zipfile::decode_ignore(&b))
            );
        }
        Cmd::Batch {
            csv,
            outdir,
            jobs,
            force_ocr,
            render,
        } => {
            library::batch(library::BatchArgs {
                csv,
                outdir,
                jobs,
                force_ocr,
                render,
            })
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        Cmd::Verify { pdf, epub, json } => {
            let r = etk_pdf::verify::verify(&pdf, &epub).map_err(|e| anyhow::anyhow!("{e}"))?;
            if json {
                use serde_json::json;
                let v = json!({
                    "pages_checked": r.pages_checked,
                    "below97": r.below97.iter().map(|(p, c, t)| json!([p, c, t])).collect::<Vec<_>>(),
                    "dropped_prose": r.dropped_prose.iter().map(|(p, t)| json!([p, t])).collect::<Vec<_>>(),
                    "leaked_heads": r.leaked_heads,
                    "xml_errors": r.xml_errors.iter().map(|(n, e)| json!([n, e])).collect::<Vec<_>>(),
                    "ctrl_chars": r.ctrl_chars,
                    "raw_pdf_words": r.raw_pdf_words,
                    "epub_words": r.epub_words,
                    "dropped_furniture": r.dropped_furniture.iter().map(|(k, c)| json!([k, c])).collect::<Vec<_>>(),
                });
                println!("{}", etk_core::pyjson::dumps(&v, false, None));
            } else {
                println!("{}", etk_pdf::verify::format_report(&r));
            }
        }
        // hayro reads spread books as virtual pages (convert, verify): nothing to split
        Cmd::SplitSpreads { .. } if etk_pdf::pdf::hayro_engine() => println!("false"),
        #[cfg(not(feature = "mupdf"))]
        Cmd::SplitSpreads { .. } => unreachable!(),
        #[cfg(feature = "mupdf")]
        Cmd::SplitSpreads { pdf, out } => {
            match etk_pdf::convert::split_spreads(&pdf).map_err(|e| anyhow::anyhow!("{e}"))? {
                Some((path, _)) => {
                    std::fs::copy(&path, &out)?;
                    std::fs::remove_file(&path)?;
                    println!("true");
                }
                None => println!("false"),
            }
        }
        Cmd::Check {
            src,
            out,
            meta,
            json,
        } => {
            let m: Option<serde_json::Value> = match meta {
                Some(p) => Some(serde_json::from_reader(std::fs::File::open(p)?)?),
                None => None,
            };
            let rep = etk_epub::check::check(&src, &out, m.as_ref());
            if let Some(j) = json {
                std::fs::write(j, etk_core::pyjson::dumps(&rep, false, Some(1)))?;
            }
            let short: serde_json::Map<String, serde_json::Value> = rep
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_array()
                            .map_or(v.clone(), |a| serde_json::json!(a.len())),
                    )
                })
                .collect();
            println!(
                "{}",
                etk_core::pyjson::dumps(&serde_json::Value::Object(short), false, None)
            );
            if rep.get("perfect") != Some(&serde_json::json!(true)) {
                std::process::exit(1);
            }
        }
        Cmd::Calibre {
            library,
            workdir,
            apply,
            backup,
            ids,
            jobs,
            reflow,
            lang_dict,
        } => {
            library::calibre(library::CalibreArgs {
                library,
                workdir,
                apply,
                backup,
                ids,
                jobs,
                reflow,
                lang_dict,
            })
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        Cmd::Analyze {
            library,
            outdir,
            dict,
        } => {
            let dir = dict
                .map(std::path::PathBuf::from)
                .unwrap_or_else(etk_core::dicts::dict_dir);
            let n = etk_epub::analyze::analyze_library(&library, &outdir, &dir, 6)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("{n}");
        }
        Cmd::Epubcheck { root, json, jobs } => {
            let rc = library::epubcheck_all(&root, json.as_deref(), jobs)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            std::process::exit(rc);
        }
        Cmd::Fetch { manifest, outdir } => {
            let rc = library::fetch(&manifest, &outdir).map_err(|e| anyhow::anyhow!("{e}"))?;
            std::process::exit(rc);
        }
        Cmd::Preview { epub, png } => {
            let idx = etk_pdf::preview::montage(&epub, &png).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!(
                "[{}]",
                idx.iter()
                    .map(|i| i.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        Cmd::Convert {
            pdf,
            out,
            title,
            author,
            lang,
        } => {
            let st = etk_pdf::convert::convert(&pdf, &out, &title, &author, &lang)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("ok {st}");
        }
        Cmd::Rebuild { src, dst, meta } => {
            let m: Option<serde_json::Value> = match meta {
                Some(p) => Some(serde_json::from_reader(std::fs::File::open(p)?)?),
                None => None,
            };
            println!(
                "{}",
                etk_epub::rebuild::rebuild(&src, &dst, m.as_ref())
                    .map_err(|e| anyhow::anyhow!("{e}"))?
            );
        }
        Cmd::Polish {
            src,
            dst,
            dict,
            lang,
            log,
            json,
        } => {
            let dir =
                dict.unwrap_or_else(|| etk_core::dicts::dict_dir().to_string_lossy().into_owned());
            let fixes = etk_epub::polish::polish(&src, &dst, &dir, &lang, log.as_deref())
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            if json {
                let m: serde_json::Map<String, serde_json::Value> = fixes
                    .iter()
                    .map(|(k, v)| (k.to_string(), serde_json::json!(v)))
                    .collect();
                println!(
                    "{}",
                    etk_core::pyjson::dumps(&serde_json::Value::Object(m), false, None)
                );
                return Ok(());
            }
            let s: Vec<String> = fixes.iter().map(|(k, v)| format!("{k}={v}")).collect();
            println!(
                "{}",
                if s.is_empty() {
                    "no changes".to_string()
                } else {
                    s.join(" ")
                }
            );
        }
        Cmd::Correct {
            src,
            dst,
            corrections,
            log,
        } => {
            let c: serde_json::Value = serde_json::from_reader(std::fs::File::open(&corrections)?)?;
            match etk_epub::correct::correct(&src, &dst, &c) {
                Ok((n, lines)) => {
                    if let Some(l) = log {
                        std::fs::write(l, lines.join("\n") + "\n")?;
                    }
                    println!("{n} changes");
                }
                Err(e) => {
                    println!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::SpineText { epub } => {
            for b in etk_epub::reader::spine_text(&epub).map_err(|e| anyhow::anyhow!("{e}"))? {
                println!("{}", serde_json::json!([b.0, b.1, b.2]));
            }
        }
        Cmd::Words { epub } => {
            for w in etk_epub::check::words(&epub).map_err(|e| anyhow::anyhow!("{e}"))? {
                println!("{w}");
            }
        }
        Cmd::XmlRoundtrip { epub } => {
            let mut z = etk_epub::zipfile::Zip::open(&epub)?;
            for n in z.namelist() {
                if !n.to_lowercase().ends_with(".xhtml")
                    && !n.to_lowercase().ends_with(".html")
                    && !n.to_lowercase().ends_with(".htm")
                {
                    continue;
                }
                match etk_epub::xml::parse(&z.read(&n)?) {
                    Ok(d) => {
                        let b = d.to_bytes();
                        println!("{n}\t{}\t{:016x}", b.len(), fnv(&b));
                    }
                    Err(_) => println!("{n}\tERR"),
                }
            }
        }
        Cmd::XmlDump { epub, member } => {
            let mut z = etk_epub::zipfile::Zip::open(&epub)?;
            let d = etk_epub::xml::parse(&z.read(&member)?)?;
            use std::io::Write;
            std::io::stdout().write_all(&d.to_bytes())?;
        }
        Cmd::Diff { a, b, n } => {
            let ch = etk_epub::textdiff::diff(&a, &b).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!(
                "{} distinct changes, {} in total",
                ch.len(),
                ch.iter().map(|c| c.1).sum::<usize>()
            );
            for ((x, y), c) in ch.into_iter().take(n) {
                println!("  {c:4}x  {x:?} -> {y:?}");
            }
        }
    }
    Ok(())
}

/// FNV-1a 64, to compare serialisations without printing them
fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |h, &x| {
        (h ^ x as u64).wrapping_mul(0x100000001b3)
    })
}
