# Replacing MuPDF with hayro

**Status:** prototype (`rust/crates/spike_hayro`), December 2026, hayro 0.10.0 with one patch (below).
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

`spike_hayro` runs both engines on the same pages and compares what the converter reads from them. Its
`hy.rs` is the hayro side of `etk_pdf::mu`:

- **text blocks** grouped as MuPDF's structured-text device does (`fz_add_stext_char_imp` in
  `stext-device.c`: the same space, line and paragraph thresholds, fake-bold and ActualText handling), with
  PyMuPDF's span and box rules. They then go through the toolkit's own line code
  (`extract::lines_from_blocks`), as MuPDF's blocks do;
- **drawings** (`get_drawings()`: kind, box, fill colour);
- **image boxes** (`get_image_info()`: shadings count as images, as in MuPDF);
- **page box and rotation**, and the **TOC** (`/Outlines`, named destinations, `GoTo` actions).

Corpus: 100 PDFs, 70,446 pages (8 of them pure scans without text). Run it with
`cargo run --release -p spike_hayro -- PDF...` (`DBG=1` prints mismatched lines and TOCs, `DRAWDBG=1`
mismatched drawings).

| | hayro vs MuPDF |
|---|---|
| Words found, in MuPDF's order | 99.94 % |
| Lines with identical text | 99.97 % |
| Bold / italic / monospace flags agree | 100.0 % |
| Font size; line box | ±0.00 pt; ±0.18 pt |
| Drawings (kind, box, white or not) | 100.0 % (15 extra in hayro) |
| Image boxes | 100.0 % |
| Page boxes, rotation | 100 %, 100 % |
| TOC identical | 47 of 47 books |
| Text extraction, toolkit line code included | 59.9 s vs 61.0 s |
| Rendering time (7,084 pages at 2×) | 17.6 s vs 41.3 s (**2.3× faster**) |
| Render difference | 3/255 per channel on average |

Text and rendering times are from the run before the patch (the patched run skipped rendering).
No book is under 99.5 % identical lines (lowest: L413, 99.55 %).

Differences between the engines that the prototype absorbs, to keep in the real implementation:

- hayro calls the device once per `Tj`/`TJ`; MuPDF starts a "text object" per `BT … ET`, which
  feeds its indented-paragraph rule. Treating the whole page as one text object matches MuPDF best
  (`PER_RUN=1` tries the other way; on an earlier full run it found 99.63 % of words against 99.66 %);
- fill-and-stroke text arrives twice (fill, then stroke): the stroke is dropped, as MuPDF does;
- a fill-and-stroke path arrives as a fill then a stroke: merged into `fs`, as PyMuPDF does;
- hayro turns zero-area fills into a one-pixel stroke (pdf.js issue 4260): reported as the fill;
- an image's transform maps its pixels, not the unit square;
- a broken outline destination (`[null /XYZ …]`) goes to page 1 in MuPDF.

## What is left

### Upstream fix (hayro)

**Font names and styles for every outline font.** `OutlineGlyph::font_data()` only describes fonts
with an embedded TrueType or CFF program, so Type 1 fonts and non-embedded standard fonts have no name,
weight, italic, serif or monospace flag (one book set in non-embedded Courier got no monospace flag at
all). The fix adds `OutlineGlyph::font_info()`, filled from the font dictionary (`BaseFont`), the font
descriptor (`Flags`, `FontWeight`) and the font program. It is on the `font-info` branch of
[UyttenhoveSimon/hayro](https://github.com/UyttenhoveSimon/hayro) (on `main`) and `font-info-0.10`
(on the 0.10.0 release), which the workspace uses through `[patch.crates-io]` until upstream has it.
Flag agreement went from 98.3 % to 100.0 %.

Checked and not needed upstream:

- *Codes missing from a simple font's `/Encoding`* (codes 1–4 in three books): all in symbol fonts
  (MathematicalPi, Minion Ornaments, Wingdings); MuPDF also returns the raw codes, as the prototype
  does with its character-code fallback (`TEXT_USE_CID_FOR_UNKNOWN_UNICODE`).
- *CID fonts without `ToUnicode`*: identical output in both engines.
- *WinAnsi 0xAD*: hayro gives U+00AD, which is what the PDF specification (Annex D) says the code means;
  MuPDF gives a hyphen. The toolkit maps it to a hyphen itself (character code 0xAD with Unicode U+00AD),
  which lifted the three books that differed most (L414, L495, L413) to 99.5–100 % identical lines.

### In ebook-toolkit

1. **A PDF layer behind a trait.** `etk_pdf::mu` is the only module that talks to MuPDF; move
   `spike_hayro/src/hy.rs` next to it as the hayro implementation (text dict, drawings, image boxes,
   renders, TOC, page boxes), behind a cargo feature. Block grouping, drawings, images, page boxes and the
   TOC are done in the prototype (results above); the font cache should live across pages.
2. **Unassigned code points.** Some `ToUnicode` maps point to unassigned code points (one book maps
   every space to U+0E00). MuPDF reports them as they are; `lines_from_blocks` turns them into spaces,
   so nothing new is needed.
3. **Annotations.** MuPDF's `run_page` draws annotation appearances too; hayro runs the page content
   only. No difference showed up in the corpus.
4. **Ascender and descender** come from the font's `hhea`/`OS/2` tables through `skrifa`; bare CFF and
   Type 1 programs fall back to 0.8 / −0.2, as MuPDF does without FreeType metrics.
5. **Spread splitting without lopdf.** Two options, both without lopdf:
   - *virtual pages*: treat each half of a spread as its own page (a crop rectangle applied to text,
     drawings and renders). No PDF is written. Preferred, since the split PDF only ever feeds the
     converter.
   - *`hayro-write`*: copy pages into a new PDF and set each half's `CropBox`, if a real split PDF is
     needed (e.g. to hand it to OCRmyPDF). `hayro-write` is marked internal by its author, so pin it.
6. **Validation.** Output will no longer be byte-identical to 2.0. Convert the 100-PDF corpus with
   both engines and compare with `verify` and word-level `diff`; then re-run the library checks
   (`check`, `analyze`) before switching the release binaries to hayro and to MIT.
