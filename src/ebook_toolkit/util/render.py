"""Render sample pages of an EPUB at e-reader size into one contact sheet (needs calibre's ebook-convert)."""
import os
import subprocess
import tempfile

import pymupdf

PAGE_SIZE = ("4.3x5.7", "inch")  # Kobo Libra 2 screen


def montage(epub, out_png, fractions=(0.1, 0.2, 0.3, 0.45, 0.6, 0.75)):
    with tempfile.TemporaryDirectory() as td:
        pdf = os.path.join(td, "render.pdf")
        subprocess.run(["ebook-convert", epub, pdf, "--custom-size", PAGE_SIZE[0], "--unit", PAGE_SIZE[1],
                        "--pdf-default-font-size", "16"], capture_output=True, check=True)
        d = pymupdf.open(pdf)
        n = d.page_count
        idx = [min(n - 1, int(f * n)) for f in fractions]
        W, H = 300, 400
        o = pymupdf.open(); pg = o.new_page(width=W * 3, height=H * 2)
        for k, p in enumerate(idx[:6]):
            r = pymupdf.Rect((k % 3) * W, (k // 3) * H, (k % 3 + 1) * W, (k // 3 + 1) * H)
            pg.insert_image(r, pixmap=d[p].get_pixmap(dpi=60)); pg.draw_rect(r, color=(0, 0, 0), width=1)
        pg.get_pixmap(dpi=72).save(out_png)
    return idx


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit preview", description="Render sample pages of an EPUB to a PNG contact sheet.")
    ap.add_argument("epub"); ap.add_argument("png")
    a = ap.parse_args(argv)
    print(montage(a.epub, a.png))
