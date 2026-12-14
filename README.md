<div align="center">

# 📚 ebook-toolkit

**Turn PDFs into clean, reflowable EPUBs, and make an entire e-book library *provably* perfect.**

[![CI](https://github.com/UyttenhoveSimon/ebook-toolkit/actions/workflows/ci.yml/badge.svg)](https://github.com/UyttenhoveSimon/ebook-toolkit/actions/workflows/ci.yml)
![Python 3.15](https://img.shields.io/badge/python-3.15-blue)
![Coverage](https://img.shields.io/badge/coverage-%E2%89%A595%25-brightgreen)
![EPUBCheck](https://img.shields.io/badge/EPUBCheck-0%20errors%20%C2%B7%200%20warnings-brightgreen)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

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

Text extraction skips image payloads, which is 17× faster than a default `get_text("dict")`. Page
renders are cached. Page extraction and figure rendering run in parallel across processes.
All the heavy lifting happens in native code: MuPDF (C), lxml (libxml2) and Pillow.

| Book | Before | Now |
|---|---:|---:|
| 279-page OCR'd book | 28 s | **3.7 s** |
| 369-page text book | 8 s | **2.3 s** |
| 595-page OCR'd book, 330 figures | 209 s | **47 s** |

Set the number of worker processes with `EBOOK_TOOLKIT_JOBS` (default: CPU count, up to 8; `1` disables parallelism).

## 🚀 Quick start

```sh
git clone https://github.com/UyttenhoveSimon/ebook-toolkit && cd ebook-toolkit
uv venv --python 3.15 && uv pip install -e .            # or: python3.15 -m pip install -e .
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
src/ebook_toolkit/
├── pdf/       extract · layout · ocrfix · builder · writer · converter
├── epub/      reader · rebuild · repair · polish · correct · fix · check
├── qa/        verify · analyze · epubcheck
├── library/   batch · calibre · fetch
└── util/      dicts · render · textdiff
```

## 👩‍💻 Development

```sh
uv pip install -e '.[dev]'
pytest --cov                 # synthetic PDFs/EPUBs cover every layout feature and edge case
ruff check src tests
```

## ❓ FAQ

**Why not just use Calibre's `ebook-convert`?** It keeps the PDF's line and page structure.
ebook-toolkit rebuilds the logical text (paragraphs, headings, notes, figures) and then checks
that nothing was lost.

**Will it change my books' text?** `rebuild` and `check` never do; `check` proves it. `repair`
does change text on purpose, logs every change, and `calibre` applies a result only if it passes every check.

**What can't it fix?** A bad scan. When OCR has nothing legible to read, `analyze` reports
the book so you can find a better source.

## 📄 License

MIT, see [LICENSE](LICENSE). Word lists fetched by `scripts/get_dicts.sh` come from
[hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords) (CC BY-SA 4.0) and are not redistributed.
