//! ebook-toolkit command line (Rust port, in progress).
use clap::{Parser, Subcommand};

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
