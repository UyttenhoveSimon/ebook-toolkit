"""Run the Python PDF tests and keep every convert() call they make: the input PDF (compacted, deduplicated), the
arguments, the stats and the SHA-256 of each member of the EPUB Python makes from it, plus the word lists of the
dict_dir fixture. The Rust golden test converts each PDF again and must reproduce every member (the OPF with its
random uuid masked).
Use the PyMuPDF that bundles the same MuPDF as the mupdf crate (.venv-mupdf127).
usage: make_pdf_fixtures.py OUTDIR"""
import hashlib, json, os, re, shutil, sys, tempfile, zipfile
from pathlib import Path

import pytest

OUT = Path(sys.argv[1]).resolve()
ROOT = Path(__file__).resolve().parents[2]
UUID = re.compile(rb"urn:uuid:[0-9a-f-]{36}")


def test_name():
    return re.sub(r"\W+", "_", os.environ["PYTEST_CURRENT_TEST"].split("::")[-1].split(" ")[0]).strip("_")


def from_test():
    import inspect
    return "/tests/test_" in inspect.stack()[2].filename


def keep(data):
    """store a PDF (compacted) under its hash; returns (file name, path of the compacted copy)"""
    import pymupdf
    fd, tmp = tempfile.mkstemp(suffix=".pdf"); os.close(fd)
    pymupdf.open("pdf", data).save(tmp, garbage=4, deflate=True, deflate_images=True)
    data = open(tmp, "rb").read()
    fname = "pdf_" + hashlib.sha256(data).hexdigest()[:12] + ".pdf"
    (OUT / fname).write_bytes(data)
    return fname, tmp


class Capture:
    def __init__(self):
        self.cases, self.lines, self.spreads, self.n = [], [], [], {}

    def pytest_configure(self, config):
        import ebook_toolkit.pdf as pkg
        from ebook_toolkit.pdf import converter
        orig = converter.convert

        def convert(pdf, out, title, author, lang="en"):
            st = orig(pdf, out, title, author, lang)
            test = test_name()
            k = self.n[test] = self.n.get(test, 0) + 1
            name = f"{test}_{k}"
            fname, tmp = keep(open(pdf, "rb").read())
            ep = tmp + ".epub"
            st2 = orig(tmp, ep, title, author, lang)
            z = zipfile.ZipFile(ep)
            members = {n: hashlib.sha256(UUID.sub(b"", z.read(n))).hexdigest() for n in z.namelist()}
            os.remove(tmp); os.remove(ep)
            self.cases.append(dict(name=name, pdf=fname, title=title, author=author, lang=lang, stats=st2,
                                   jobs=os.environ.get("EBOOK_TOOLKIT_JOBS"), members=members))
            if not (OUT / "words").exists():
                shutil.copytree(os.environ["EBOOK_TOOLKIT_DICT"], OUT / "words")
            return st
        converter.convert = pkg.convert = convert

        import pymupdf
        from ebook_toolkit.pdf import extract
        orig_lines = extract.page_lines

        def page_lines(page):
            out = orig_lines(page)
            if from_test():
                fname, tmp = keep(page.parent.tobytes())
                want = [[l["text"], bool(l.get("toc"))] for l in orig_lines(pymupdf.open(tmp)[page.number])]
                os.remove(tmp)
                self.lines.append(dict(name=test_name(), pdf=fname, page=page.number, lines=want))
            return out
        extract.page_lines = page_lines

        orig_split = converter.split_spreads

        def split_spreads(pdf):
            out = orig_split(pdf)
            if from_test():
                fname, tmp = keep(open(pdf, "rb").read())
                res = orig_split(tmp)
                pages = None if res is None else [p.get_text() for p in pymupdf.open(res)]
                os.remove(tmp)
                self.spreads.append(dict(name=test_name(), pdf=fname, pages=pages))
            return out
        converter.split_spreads = split_spreads


if __name__ == "__main__":
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    cap = Capture()
    rc = pytest.main(["-q", "-p", "no:cacheprovider", str(ROOT / "tests/test_pdf.py"), str(ROOT / "tests/test_pdf_features.py")],
                     plugins=[cap])
    (OUT / "cases.json").write_text(json.dumps(cap.cases, indent=1) + "\n")
    (OUT / "lines.json").write_text(json.dumps(cap.lines, indent=1, ensure_ascii=False) + "\n")
    (OUT / "spreads.json").write_text(json.dumps(cap.spreads, indent=1, ensure_ascii=False) + "\n")
    print(len(cap.cases), "cases", sum(f.stat().st_size for f in OUT.iterdir() if f.is_file()) // 1024, "KiB")
    sys.exit(rc)
