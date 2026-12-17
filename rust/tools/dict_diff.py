"""Debug: diff `page.get_text("dict", sort=True)` (Python) against `ebook-toolkit pdf-dict` for one page."""
import json, subprocess, sys
from pathlib import Path
import pymupdf

pdf, pno = sys.argv[1], int(sys.argv[2])
BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")
d = pymupdf.open(pdf)[pno].get_text("dict", sort=True, flags=pymupdf.TEXTFLAGS_DICT & ~pymupdf.TEXT_PRESERVE_IMAGES)
py = [[list(b["bbox"]), [["".join(s["text"] for s in l["spans"]), list(l["bbox"])] for l in b["lines"]]] for b in d["blocks"]]
rs = [json.loads(x) for x in subprocess.run([BIN, "pdf-dict", pdf, str(pno)], capture_output=True, text=True).stdout.splitlines()]
print("blocks", len(py), len(rs))
for i, (a, b) in enumerate(zip(py, rs)):
    if a != b:
        print("first diff at block", i)
        print(" py", json.dumps(a, ensure_ascii=False)[:600])
        print(" rs", json.dumps(b, ensure_ascii=False)[:600])
        break
