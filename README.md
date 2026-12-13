# ebook-toolkit

Tools to turn PDFs into clean, reflowable EPUBs for e-ink readers (built for a Kobo Libra 2),
and to repair, validate and quality-check an existing EPUB library (e.g. a Calibre library).

Everything is verified rather than trusted: every converted page is checked against the
source, every output passes [EPUBCheck](https://www.w3.org/publishing/epubcheck/) with
zero errors and zero warnings, and the text of rebuilt books is compared word for word.

## Tools

| Tool | What it does |
|---|---|
| `pdf2epub.py` | PDF → EPUB 3. Removes running heads, page numbers and print slugs; rejoins paragraphs across lines, pages and figures; restores hyphenated and ligature-split words, drop caps and line-end fragments; keeps charts, tables and rotated tables as images (rotated upright); detects scanned pages and figures on them; moves small-print notes after their paragraph; fixes OCR letter confusions (`cxchanges` → `exchanges`) on scanned books. |
| `verify.py` | Page-by-page check of a conversion: every 4-word sequence of every source line must exist in the EPUB; reports dropped furniture, XML errors and leaked headers. |
| `convert_batch.py` | Batch pipeline from a CSV (`path,title,author,lang`): DjVu→PDF, OCR when needed, `pdf2epub`, `verify`, strict rebuild, EPUBCheck, optional rendered preview. |
| `calibre_cleanup.py` | Cleans a whole Calibre library: rebuilds every EPUB, validates it and proves the text is unchanged; dry run by default, `--apply` replaces books through `calibredb` after backing up originals; `--reflow` also repairs books damaged by old PDF conversions. |
| `rebuild_check.py` | `rebuild.py` + EPUBCheck + word-by-word comparison; exit code 0 only when the result is perfect. |
| `rebuild.py` | Rebuilds any EPUB into a strictly valid EPUB 3 (sanitised XHTML, valid ids/links/TOC, cleaned CSS, repaired images, NCX + nav) **without changing its text**. |
| `reflow.py` | Repairs EPUBs damaged by bad PDF conversions: sentences split across paragraphs, running heads and print slugs inside the text, hyphen splits, lost `fi`/`ll` ligatures. Logs every change. |
| `fixepub.py` | Minimal structural repair (mimetype, entities, malformed XHTML, mislabelled images). |
| `analyze.py` | Linguistic QA of a whole library: unknown-word rate, garbled text, broken paragraphs, lost ligatures, missing initials, repeated headers; writes a report per book. |
| `runcheck.py` | Runs EPUBCheck on every EPUB of a library in parallel. |
| `mont.py` | Renders sample pages of an EPUB at e-reader size into a contact sheet for visual review. |
| `ocrdiff.py` | Shows word-level differences between two EPUBs (to review automatic corrections). |
| `download.py` | Fetches public-domain books from Project Gutenberg / French Wikisource and validates them. |

## Install

```sh
python3 -m venv .venv && .venv/bin/pip install -r requirements.txt
brew install djvulibre                            # only for DjVu input
brew install ocrmypdf tesseract epubcheck        # OCR + validation (calibre optional, for rendering)
scripts/get_dicts.sh                              # word lists for OCR correction / QA
scripts/get_tessdata_best.sh                      # optional, more accurate OCR models
```

## Typical use

```sh
# scanned PDF: OCR first with the best models
TESSDATA_PREFIX=tessdata_best ocrmypdf --force-ocr --oversample 400 -l fra scan.pdf scan_ocr.pdf
.venv/bin/python ebook_toolkit/pdf2epub.py scan_ocr.pdf book.epub --title "Titre" --author "Auteur" --lang fr
.venv/bin/python ebook_toolkit/verify.py scan_ocr.pdf book.epub        # page-by-page check
.venv/bin/python ebook_toolkit/rebuild.py book.epub book_final.epub     # strict EPUB 3
epubcheck book_final.epub
```

## Batch conversion

```sh
cat > books.csv <<'CSV'
path,title,author,lang
/path/scan.pdf,Titre,Auteur,fr
/path/book.djvu,Title,Author,en
CSV
TESSDATA_PREFIX=tessdata_best .venv/bin/python ebook_toolkit/convert_batch.py books.csv out/ --render
```

## Cleaning a Calibre library

```sh
# dry run: rebuilds everything into work/ and writes work/report.json
.venv/bin/python ebook_toolkit/calibre_cleanup.py ~/Calibre\ Library work/ --reflow
# replace only the books whose result is perfect (originals copied to work/originals)
.venv/bin/python ebook_toolkit/calibre_cleanup.py ~/Calibre\ Library work/ --reflow --apply
# text-quality report for the whole library
.venv/bin/python ebook_toolkit/analyze.py ~/Calibre\ Library dict/ qa/
```

## Tests

```sh
.venv/bin/pip install pytest && .venv/bin/python -m pytest tests
```

## Limits

A conversion can only be as good as its source: badly scanned or multi-column magazine PDFs
may still contain OCR errors. `analyze.py` lists them so they can be replaced by a better source.

## License

MIT — see [LICENSE](LICENSE). Word lists downloaded by `scripts/get_dicts.sh` come from
[hermitdave/FrequencyWords](https://github.com/hermitdave/FrequencyWords) (CC BY-SA 4.0) and are not redistributed here.
