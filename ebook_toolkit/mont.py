import sys, subprocess, pymupdf
epub, out = sys.argv[1], sys.argv[2]
fr = [float(x) for x in sys.argv[3:]] or [0.1, 0.2, 0.3, 0.45, 0.6, 0.75]
pdf = out + ".pdf"
subprocess.run(["ebook-convert", epub, pdf, "--custom-size", "4.3x5.7", "--unit", "inch", "--pdf-default-font-size", "16"], capture_output=True)
d = pymupdf.open(pdf); n = d.page_count
idx = [min(n - 1, int(f * n)) for f in fr]
W, H = 300, 400; o = pymupdf.open(); pg = o.new_page(width=W * 3, height=H * 2)
for k, p in enumerate(idx[:6]):
    r = pymupdf.Rect((k % 3) * W, (k // 3) * H, (k % 3 + 1) * W, (k // 3 + 1) * H)
    pg.insert_image(r, pixmap=d[p].get_pixmap(dpi=60)); pg.draw_rect(r, color=(0, 0, 0), width=1)
pg.get_pixmap(dpi=72).save(out)
print(n, idx)
