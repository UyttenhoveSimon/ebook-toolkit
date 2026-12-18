# Replacing MuPDF with hayro

**Status:** prototype (`rust/crates/spike_hayro`), December 2026, hayro 0.10.0.
**Goal:** release binaries under MIT instead of AGPL-3.0. MuPDF is the only AGPL dependency.

[hayro](https://github.com/LaurenzV/hayro) is a pure-Rust PDF reader and renderer (MIT/Apache-2.0), split into
crates that can be used one by one:

| Crate | Role here |
|---|---|
| `hayro-syntax` | reads PDF objects: pages, boxes, outlines (TOC) |
| `hayro-interpret` | runs page content into a `Device`: glyphs with Unicode and font data, paths, images |
| `hayro-font` | font programs, encodings, glyph name → Unicode, standard 14 fonts |
| `hayro-cmap` | CMaps and `ToUnicode` |
| `hayro` | rendering pages to pixmaps (figures, contact sheets) |
| `hayro-write` | rewriting pages into a new PDF, via `pdf-writer` (spread splitting) |
| `hayro-jbig2`, `hayro-jpeg2000`, `hayro-ccitt` | image decoders for scans |

## Prototype results

`spike_hayro` runs both engines on the same pages and compares hayro's text lines with
`etk_pdf::extract::page_lines` (MuPDF), and hayro's renders with MuPDF's. Corpus: 100 PDFs, 70,441
pages (8 of them pure scans without text, ignored in the text figures). Run it with
`cargo run --release -p spike_hayro -- PDF...` (`DBG=1` prints mismatched lines, `FFFD=1` glyphs
without Unicode).

| | hayro vs MuPDF |
|---|---|
| Words found, in MuPDF's order | 97.7 % |
| Lines with identical text | 92.0 % |
| Bold / italic / monospace flags agree | 97.6 % |
| Font size; line box | ±0.08 pt; ±0.8 pt |
| Text extraction time | 23.6 s vs 62.6 s (**2.7× faster**) |
| Rendering time (7,084 pages at 2×) | 17.7 s vs 42.3 s (**2.4× faster**) |
| Render difference | 3/255 per channel on average |

Line grouping in the prototype copies MuPDF's rules: same direction, baseline within 0.3 em, and a gap
below 0.8 em (wider gaps start a new line, as in justified text); a space is inserted for gaps above
0.15 em.

## What is left

### Upstream fixes (hayro)

1. **Font metadata for Type 1 fonts.** `OutlineGlyph::font_data()` returns `None` for every Type 1
   font (`hayro-font/src/outline.rs`, `Self::Type1(_) => None`), so the name, weight, italic and
   monospace flags are unknown. One book set in non-embedded Courier gets no monospace flag at all.
   Fix: fill `OutlineFontData` for Type 1 fonts too (the standard-14 data is already there, see
   `StandardFont::is_monospace`).
2. **Codes missing from a simple font's `/Encoding`.** `code_to_ps_name` (`hayro-font/src/type1.rs`)
   only falls back to the font program's built-in encoding when the PDF says `BuiltIn`. With
   `/WinAnsiEncoding` plus `/Differences`, codes the PDF leaves undefined (seen: 1, 2, 3 in a CFF font)
   get no glyph name and no Unicode. MuPDF falls back to the built-in encoding. Fix: try
   `program.builtin_encoding_glyph_name(code)` when the encoding gives nothing.
3. **CID fonts without `ToUnicode`.** `char_code_to_unicode` (`hayro-font/src/cid.rs`) returns `None`
   when there is no `ToUnicode`. MuPDF falls back to the embedded font's own tables (TrueType `cmap`
   reversed, CFF glyph names). Seen in Times New Roman subsets with `Identity-H`.

Fixes 2 and 3 account for 857 glyphs in 8 books that MuPDF reads and hayro does not.

### In ebook-toolkit

1. **A PDF layer behind a trait.** `etk_pdf::mu` is the only module that talks to MuPDF; put a
   `hayro` implementation next to it (text dict, drawings, image boxes, renders, TOC, page boxes).
2. **Block grouping.** MuPDF groups lines into blocks before the toolkit sees them; hayro gives
   glyphs in content-stream order. Most of the 2.3 % of words "out of order" come from that. Group
   lines into blocks the way MuPDF's stext device does, then check line order again.
3. **Font flags from names.** Keep the name heuristics MuPDF uses (`Bold`, `Black`, `Semibold`, `Italic`,
   `Oblique`) next to the font descriptor flags.
4. **Unassigned code points.** Some `ToUnicode` maps point to unassigned code points (one book maps
   every space to U+0E00). MuPDF reports them as they are; `page_lines` already turns them into
   spaces, so this needs nothing new once page_lines runs on hayro.
5. **TOC.** Read `/Outlines` with `hayro-syntax` (titles, destinations, named destinations):
   a small module, no new dependency.
6. **Spread splitting without lopdf.** Two options, both without lopdf:
   - *virtual pages*: treat each half of a spread as its own page (a crop rectangle applied to text,
     drawings and renders). No PDF is written. Preferred, since the split PDF only ever feeds the
     converter.
   - *`hayro-write`*: copy pages into a new PDF and set each half's `CropBox`, if a real split PDF is
     needed (e.g. to hand it to OCRmyPDF). `hayro-write` is marked internal by its author, so pin it.
7. **Validation.** Output will no longer be byte-identical to 2.0. Convert the 100-PDF corpus with
   both engines and compare with `verify` and word-level `diff`; then re-run the library checks
   (`check`, `analyze`) before switching the release binaries to hayro and to MIT.
