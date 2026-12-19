<div align="center">

# 📚 ebook-toolkit

**Turn PDFs into clean, reflowable EPUBs, and make an entire e-book library *provably* perfect.**

[![Rust](https://github.com/UyttenhoveSimon/ebook-toolkit/actions/workflows/rust.yml/badge.svg)](https://github.com/UyttenhoveSimon/ebook-toolkit/actions/workflows/rust.yml)
![EPUBCheck](https://img.shields.io/badge/EPUBCheck-0%20errors%20%C2%B7%200%20warnings-brightgreen)
[![License: MIT](https://img.shields.io/badge/source-MIT-green)](LICENSE)
![Binaries: MIT from 3.0](https://img.shields.io/badge/binaries-MIT%20from%203.0-green)

</div>

---

Most PDF → EPUB converters give you a book that *looks* fine on page one. Further in, you find
sentences cut in half by page breaks, running heads in the middle of paragraphs, `ﬁ` ligatures gone,
and OCR noise like `cxchanges`. **ebook-toolkit checks its output instead of assuming it is right:**

- ✅ every converted page is compared with its source, phrase by phrase
- ✅ every output passes [EPUBCheck](https://www.w3.org/publishing/epubcheck/) with **0 errors and 0 warnings**
- ✅ every rebuilt book is proven **word-for-word identical** to the original

It was built to clean a real 700-book Calibre library for a Kobo e-reader. Every book now ends
with zero validation messages and unchanged text.

## ✨ Features

| | |
|---|---|
| **PDF → EPUB 3** | Removes running heads, page numbers and print slugs. Rejoins paragraphs across lines, pages and figures. Restores hyphenated and ligature-split words, drop caps and baseline fragments. Keeps charts and tables as images, with rotated tables turned upright. Moves footnotes after their paragraph. Builds headings and the table of contents. |
| **Scanned books** | Detects scans, finds figures from ink regions, and fixes OCR letter confusions (`rn`→`m`, `c`→`e`, …) with dictionary-checked rules. |
| **Strict rebuild** | Rewrites any EPUB as valid EPUB 3: sanitised XHTML, unique ids, working links, ordered TOC (nav + NCX), cleaned CSS, repaired images, no encrypted leftovers. **The text is never changed.** |
| **Text repair** | Fixes books damaged by earlier bad conversions: sentences split across paragraphs, heads and slugs in the text, hyphen splits, lost `fi`/`ll`. Every change is logged. |
| **Library QA** | Language-aware report for a whole library: unknown-word rate, garbled passages, broken paragraphs, lost ligatures, missing initials, repeated headers. |
| **Calibre integration** | Dry run by default. `--apply` replaces only the books whose result is perfect, through `calibredb`, after backing up the originals. |

## ⚡ Speed

Since 2.0 the toolkit is a single native binary written in Rust, and needs no Python. 2.0 produces the
same files as the 1.x Python version, byte for byte (checked on 100 PDFs and 862 EPUBs before the
Python code was removed; see [History](#%EF%B8%8F-history)). Since 3.0 it reads PDFs with
[hayro](https://github.com/LaurenzV/hayro), in pure Rust, instead of MuPDF (see [PDF engine](#-pdf-engine)).

| PDF → EPUB | 1.x (Python) | 2.0 (Rust) |
|---|---:|---:|
| 122-page novel | 0.83 s | **0.24 s** |
| 223-page text book | 2.2 s | **0.80 s** |
| 250-page book with charts | 3.7 s | **2.1 s** |

Page extraction and figure rendering run in parallel; set the number of threads with
`EBOOK_TOOLKIT_JOBS` (default: CPU count, up to 8; `1` disables parallelism).

## 🚀 Quick start

Download the binary for your platform from the
[latest release](https://github.com/UyttenhoveSimon/ebook-toolkit/releases/latest) (macOS arm64, Linux x86_64),
or build it (Rust 1.89+):

```sh
git clone https://github.com/UyttenhoveSimon/ebook-toolkit && cd ebook-toolkit
cargo install --path rust/crates/etk-cli                 # installs `ebook-toolkit`
scripts/get_dicts.sh                                    # word lists (OCR fixes + QA)
brew install epubcheck ocrmypdf tesseract djvulibre     # validation, OCR, DjVu input

ebook-toolkit convert book.pdf book.epub --title "Title" --author "Author" --lang en
ebook-toolkit verify  book.pdf book.epub                # page-by-page proof
ebook-toolkit check   book.epub book_final.epub         # strict EPUB 3 + EPUBCheck + text proof
```

For scanned books, OCR first with the best models:

```sh
scripts/get_tessdata_best.sh
TESSDATA_PREFIX=tessdata_best ocrmypdf --force-ocr --oversample 400 -l fra scan.pdf scan_ocr.pdf
ebook-toolkit convert scan_ocr.pdf livre.epub --title "Titre" --author "Auteur" --lang fr
```

## 🧰 Commands

| Command | What it does |
|---|---|
| `convert PDF OUT --title --author [--lang]` | PDF → reflowable EPUB 3 |
| `batch CSV OUTDIR [--jobs] [--force-ocr] [--render]` | DjVu→PDF, OCR when needed, convert, verify, rebuild and validate many books (`path,title,author,lang`) |
| `verify PDF EPUB` | Page-by-page check: every 4-word sequence of every source line must be in the EPUB |
| `rebuild SRC DST [META]` | Strict EPUB 3 rebuild, text unchanged |
| `check SRC OUT [--meta] [--json]` | `rebuild` + EPUBCheck + word-by-word comparison; exit 0 only when perfect |
| `repair SRC DST [--dict] [--lang] [--log]` | Repair text damaged by bad PDF conversions |
| `polish SRC DST [--dict] [--lang] [--log]` | Conservative text fixes: scanner page markers, spaced apostrophes, broken hyphens (`cri- teria`, `par- dessus`), lost dashes. Every change is logged |
| `correct SRC DST FIXES.json [--log]` | Apply hand-made corrections (replace or delete whole paragraphs, find/replace); each must apply exactly as expected, or nothing is written |
| `fix SRC DST` | Minimal structural repair (mimetype, entities, malformed XHTML, image types) |
| `calibre LIBRARY WORKDIR [--apply] [--backup] [--ids] [--reflow]` | Clean a whole Calibre library |
| `analyze LIBRARY OUTDIR [--dict]` | Text-quality report per book |
| `epubcheck DIR` | EPUBCheck on every EPUB of a folder tree, in parallel |
| `fetch MANIFEST OUTDIR` | Download public-domain books from Gutenberg and French Wikisource |
| `preview EPUB PNG` | Render sample pages at e-reader size into a contact sheet |
| `diff A.epub B.epub` | Word-level differences between two EPUBs |

Run `ebook-toolkit <command> -h` for every option.

## 🏛️ Cleaning a Calibre library

```sh
ebook-toolkit calibre ~/Calibre\ Library work/ --reflow             # dry run → work/report.json
ebook-toolkit calibre ~/Calibre\ Library work/ --reflow --apply \
              --backup ~/ebook-backups                              # replace perfect results only
ebook-toolkit analyze ~/Calibre\ Library qa/                         # what is left to look at
```

## 🧪 How "perfect" is checked

```
PDF ──convert──► EPUB ──verify──► every source line found?   (per page, ≥ 97 % of 4-grams)
                   │
                   └──rebuild──► strict EPUB 3 ──EPUBCheck──► 0 errors, 0 warnings
                                       │
                                       └──compare──► same words, same order as the source
```

## 🗂️ Project layout

```
rust/crates/
├── etk-core/  Python-compatible text classes and regexes · difflib · json · dictionaries
├── etk-epub/  xml tree · reader · rebuild · repair · polish · correct · fix · check · analyze
├── etk-pdf/   PDF layer (hayro, MuPDF) · extract · layout · ocrfix · builder · writer · convert · verify · preview
└── etk-cli/   the `ebook-toolkit` binary · calibre · batch · fetch · epubcheck
rust/crates/spike_hayro/   compares the MuPDF and hayro engines (see docs/hayro.md)
rust/tools/gen_unidata.py  regenerates the Unicode tables of etk-core
docs/                      design notes
```

## 👩‍💻 Development

```sh
cd rust
cargo test --release         # hayro engine
cargo test --release --features etk-pdf/mupdf,etk-cli/mupdf   # + golden files of the 1.x Python version (MuPDF)
cargo clippy --all-targets -- -D warnings
```

## 🕰️ History

Up to 1.1 the toolkit was a Python package (PyMuPDF, lxml, Pillow). 2.0 is a port to Rust that was
checked command by command against it, byte for byte, on 100 PDFs and 862 EPUBs; the Python code was
then removed. To use it, install its last commit
(`pip install git+https://github.com/UyttenhoveSimon/ebook-toolkit@0a6dc33`), which has the fixes made after
the `v1.1.0` release.

Differences on purpose: 2.0 keeps entities in attribute values (1.x dropped them, as libxml2 does),
and adds no Content-Type `<meta>` and no `id` copied from `name` to XHTML 1.0 files. The random
paragraphs in `analyze` reports use a fixed seed.

## 🔧 PDF engine

PDFs are read with [hayro](https://github.com/LaurenzV/hayro) (pure Rust, MIT/Apache-2.0), which replaced
MuPDF (AGPL-3.0) so that the binaries can be MIT. On a 100-book corpus (70,446 pages) the conversions pass
`verify` exactly as MuPDF's do (same pages flagged, same lines dropped), 64 books come out word for word the
same, and figures render about twice as fast; [docs/hayro.md](docs/hayro.md) has the details.

MuPDF remains available as a cargo feature, to compare the engines or to reproduce 2.x output:
`cargo install --path rust/crates/etk-cli --features mupdf`, then `ETK_PDF_ENGINE=mupdf` picks it at run
time. Such a binary links MuPDF and is AGPL-3.0 as a whole. `split-spreads` writes a split PDF only with
MuPDF; hayro reads spread books as single pages directly.

## ❓ FAQ

**Why not just use Calibre's `ebook-convert`?** It keeps the PDF's line and page structure.
ebook-toolkit rebuilds the logical text (paragraphs, headings, notes, figures) and then checks
that nothing was lost.

**Will it change my books' text?** `rebuild` and `check` never do; `check` proves it. `repair`
does change text on purpose, logs every change, and `calibre` applies a result only if it passes every check.

**What can't it fix?** A bad scan. When OCR has nothing legible to read, `analyze` reports
the book so you can find a better source.

## 📄 License

The source code is MIT, see [LICENSE](LICENSE).

From 3.0 the release binaries are MIT too: all their dependencies are under MIT, Apache-2.0 or similar
permissive licences.

Binaries up to 2.x, and binaries built with the `mupdf` feature, link [MuPDF](https://mupdf.com)
(© Artifex Software), which is licensed under the GNU AGPL 3.0, so they are distributed as a whole under
the AGPL 3.0 (the full text ships in the archive as `COPYING`). The 1.x Python version had the same terms
through PyMuPDF.

Word lists fetched by `scripts/get_dicts.sh` come from
[hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords) (CC BY-SA 4.0) and are not redistributed.
