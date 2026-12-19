# Replacing MuPDF with hayro

**Status:** the default PDF engine since December 2026 (hayro 0.10.0 with one patch, below). MuPDF is an
optional second engine: build with `--features mupdf`, pick it with `ETK_PDF_ENGINE=mupdf`. Without it the
binaries have no AGPL code, so they can be MIT.

[hayro](https://github.com/LaurenzV/hayro) is a pure-Rust PDF reader and renderer (MIT/Apache-2.0), split into
crates that can be used one by one:

| Crate | Role here |
|---|---|
| `hayro-syntax` | reads PDF objects: pages, boxes, outlines (TOC) |
| `hayro-interpret` | runs page content into a `Device`: glyphs with Unicode and font data, paths, images |
| `hayro-font` | font programs, encodings, glyph name → Unicode, standard 14 fonts |
| `hayro-cmap` | CMaps and `ToUnicode` |
| `hayro` | rendering pages to pixmaps (figures, contact sheets) |
| `hayro-jbig2`, `hayro-jpeg2000`, `hayro-ccitt` | image decoders for scans |

## Prototype results

The converter reads PDFs through `etk_pdf::pdf` (`Doc`, `Page`, `Pix`), which dispatches to `mu.rs` (MuPDF) or
`hy.rs` (hayro). `spike_hayro` opens each PDF with both engines and compares what the converter reads. `hy.rs` gives:

- **text blocks** grouped as MuPDF's structured-text device does (`fz_add_stext_char_imp` in
  `stext-device.c`: the same space, line and paragraph thresholds, fake-bold and ActualText handling), with
  PyMuPDF's span and box rules. They then go through the toolkit's own line code
  (`extract::lines_from_blocks`), as MuPDF's blocks do;
- **drawings** (`get_drawings()`: kind, box, fill colour);
- **image boxes** (`get_image_info()`: shadings count as images, as in MuPDF);
- **page box and rotation**, and the **TOC** (`/Outlines`, named destinations, `GoTo` actions);
- **renders** with MuPDF's matrix, clip and pixel rounding (gray or RGB, PNG through `image`).

Fonts, objects and glyphs are cached per document.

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

Times are from the run before the patch, on a less busy machine; through `etk_pdf::pdf` the same corpus took
91.7 s vs 90.5 s for text and 43.6 s vs 63.9 s for renders, with a render difference of 2.99.
No book is under 99.5 % identical lines (lowest: L413, 99.55 %).

Whole conversions of the 100 books with each engine, compared with `ebook-toolkit diff` and checked with
`verify` against their PDF:

| | hayro vs MuPDF |
|---|---|
| Books word for word identical | 64 of 100 (53 on the first run) |
| Word-level changes, all books | 437 (875 on the first run) |
| Pages differing in `pdf-lines` (text, order, boxes) | 285 of 70,446 (0.40 %; 539 on the first run) |
| `verify`: pages below 97 % | 1,121 and 1,121, the same pages in every book |
| `verify`: prose lines dropped | 6 and 6, the same lines |

What is left of the differences:

- paragraph or table-cell order on a few pages, where MuPDF's float arithmetic puts a gap or a baseline
  offset on the other side of a threshold (0.79990 em against 0.80006 em);
- garbled OCR layers (L415): MuPDF keeps some junk glyphs that hayro clips;
- spots where hayro reads better: hyphenated words rejoined across a footnote ("Reli- gion"), a code font's
  "s" that MuPDF reads as a bullet.

Rules matched to get there, besides the stext ones above: glyph clipping against the clip stack with exact
outline boxes (`FZ_STEXT_CLIP`), ActualText spans, f32 distances, ascender and descender as
`pdf_load_font_descriptor` sets them (descriptor `Ascent`/`Descent` first, then the TrueType program, the CFF
`FontBBox`, the URW substitute's `FontBBox`), char boxes through the line rotation (`JM_char_quad`), and
codes mapped to U+FFFD read as unknown (the CID stands in, `TEXT_USE_CID_FOR_UNKNOWN_UNICODE`).

Differences between the engines that the prototype absorbs, to keep in the real implementation:

- hayro calls the device once per `Tj`/`TJ`; MuPDF starts a "text object" per `BT … ET`, which
  feeds its indented-paragraph rule. Treating the whole page as one text object matches MuPDF best
  (starting one at every `Tj`/`TJ` found 99.63 % of words against 99.66 % on an earlier full run);
- fill-and-stroke text arrives twice (fill, then stroke): the stroke is dropped, as MuPDF does;
- a fill-and-stroke path arrives as a fill then a stroke: merged into `fs`, as PyMuPDF does;
- hayro turns zero-area fills into a one-pixel stroke (pdf.js issue 4260): reported as the fill;
- an image's transform maps its pixels, not the unit square;
- a broken outline destination (`[null /XYZ …]`) goes to page 1 in MuPDF.

## Upstream fix (hayro)

**Font names and styles for every outline font.** `OutlineGlyph::font_data()` only describes fonts
with an embedded TrueType or CFF program, so Type 1 fonts and non-embedded standard fonts have no name,
weight, italic, serif or monospace flag (one book set in non-embedded Courier got no monospace flag at
all). The fix adds `OutlineGlyph::font_info()`, filled from the font dictionary (`BaseFont`), the font
descriptor (`Flags`, `FontWeight`, `Ascent`, `Descent`) and the font program. It is on the `font-info` branch of
[UyttenhoveSimon/hayro](https://github.com/UyttenhoveSimon/hayro) (on `main`) and `font-info-0.10`
(on the 0.10.0 release), which the workspace uses through `[patch.crates-io]` until upstream has it.
Flag agreement went from 98.3 % to 100.0 %. Proposed in
[LaurenzV/hayro#2004](https://github.com/LaurenzV/hayro/issues/2004).

Checked and not needed upstream:

- *Codes missing from a simple font's `/Encoding`* (codes 1–4 in three books): all in symbol fonts
  (MathematicalPi, Minion Ornaments, Wingdings); MuPDF also returns the raw codes, as the prototype
  does with its character-code fallback (`TEXT_USE_CID_FOR_UNKNOWN_UNICODE`).
- *CID fonts without `ToUnicode`*: identical output in both engines.
- *WinAnsi 0xAD*: hayro gives U+00AD, which is what the PDF specification (Annex D) says the code means;
  MuPDF gives a hyphen. The toolkit maps it to a hyphen itself (character code 0xAD with Unicode U+00AD),
  which lifted the three books that differed most (L414, L495, L413) to 99.5–100 % identical lines.

## Notes

- **Spread books** are read as virtual pages: each half of a spread is a page of its own (an x range of
  the source page applied to text, drawings and renders), so no split PDF is written. `split-spreads` still
  writes one with MuPDF; with hayro it prints `false`, and `verify` reads the spreads itself.
- **SVG images** in EPUBs are rendered with resvg (MuPDF with etk-epub's `mupdf` feature).
- **Unassigned code points.** Some `ToUnicode` maps point to unassigned code points (one book maps
  every space to U+0E00). MuPDF reports them as they are; `lines_from_blocks` turns them into spaces.
- **Annotations.** MuPDF's `run_page` draws annotation appearances too; hayro runs the page content
  only. No difference showed up in the corpus.
- **2.x output.** A binary built with `--features mupdf` and run with `ETK_PDF_ENGINE=mupdf` gives the
  same files as 2.0 (the golden tests check it).
