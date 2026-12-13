"""End-to-end smoke test: synthetic PDF -> convert_batch -> checks. Run: python -m pytest tests/"""
import csv, json, os, re, shutil, subprocess, sys, zipfile
import pymupdf
import pytest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TOOLS = os.path.join(ROOT, "ebook_toolkit")

PARA = ("It was the best of times, it was the worst of times, it was the age of wisdom, it was the age of "
        "foolishness, it was the epoch of belief, it was the epoch of incredulity, it was the season of Light, "
        "it was the season of Darkness, it was the spring of hope, it was the winter of despair. ")


def make_pdf(path):
    doc = pymupdf.open()
    text = (PARA * 6).split()
    i = 0
    for pno in range(4):
        page = doc.new_page(width=420, height=600)
        page.insert_text((60, 40), "A TALE OF TESTING", fontsize=9)          # running head
        page.insert_text((200, 580), str(pno + 1), fontsize=9)              # page number
        y = 80
        while y < 540 and i < len(text):
            line = ""
            while i < len(text) and len(line) + len(text[i]) < 58:
                line += text[i] + " "; i += 1
            if y + 16 >= 540 and i < len(text) and len(text[i]) > 6:       # hyphenate the last word of the page
                w = text[i]; line += w[:3] + "-"; text[i] = w[3:]
            page.insert_text((60, y), line.strip(), fontsize=11)
            y += 16
    doc.save(path)


def epub_text(path):
    z = zipfile.ZipFile(path)
    return " ".join(re.sub(r"<[^>]+>", " ", z.read(n).decode()) for n in sorted(z.namelist()) if n.startswith("OEBPS/text/"))


def test_convert_batch(tmp_path):
    pdf = tmp_path / "book.pdf"; make_pdf(str(pdf))
    with open(tmp_path / "books.csv", "w", newline="") as f:
        w = csv.writer(f); w.writerow(["path", "title", "author", "lang"]); w.writerow([str(pdf), "A Tale", "Anon", "en"])
    out = tmp_path / "out"
    r = subprocess.run([sys.executable, os.path.join(TOOLS, "convert_batch.py"), str(tmp_path / "books.csv"), str(out)],
                       capture_output=True, text=True, timeout=600)
    assert r.returncode == 0, r.stderr
    summary = json.load(open(out / "summary.json"))[0]
    assert "error" not in summary, summary
    assert summary["pages_below_97pct"] == 0
    txt = " ".join(epub_text(str(out / "000" / "book.epub")).split())
    assert "A TALE OF TESTING" not in txt                       # running head removed
    assert "season of Darkness" in txt                           # body kept
    assert not re.search(r"\b\w{2,4}- \w", txt)                  # hyphenated words rejoined
    if shutil.which("epubcheck"):
        assert summary["epubcheck_errors"] == 0 and summary["epubcheck_warnings"] == 0
