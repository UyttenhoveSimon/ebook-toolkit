import csv
import json
import os
import shutil

import pymupdf
import pytest
from conftest import make_epub, make_scanned_pdf, make_text_pdf

from ebook_toolkit import cli
from ebook_toolkit.library import batch, calibre, fetch
from ebook_toolkit.qa import analyze
from ebook_toolkit.qa import epubcheck as epubcheck_mod
from ebook_toolkit.util import dicts, render, textdiff


# ------------------------------------------------------------------ batch
def write_csv(path, rows):
    with open(path, "w", newline="") as f:
        w = csv.writer(f); w.writerow(["path", "title", "author", "lang"]); w.writerows(rows)


def test_batch_text_and_ocr(tmp_path, dict_dir, fake_bin):
    text_pdf = make_text_pdf(str(tmp_path / "t.pdf"), pages=3)
    blank = pymupdf.open(); blank.new_page(); blank.save(str(tmp_path / "scan.pdf"))  # no text layer -> OCR
    ocr_src = make_scanned_pdf(str(tmp_path / "ocr_result.pdf"))
    fake_bin("ocrmypdf", f"""
        import shutil, sys
        shutil.copy({ocr_src!r}, sys.argv[-1])
    """)
    fake_bin("ddjvu", f"""
        import shutil, sys
        shutil.copy({text_pdf!r}, sys.argv[-1])
    """)
    (tmp_path / "x.djvu").write_bytes(b"AT&TFORM")
    write_csv(tmp_path / "b.csv", [[text_pdf, "Text", "A", "en"], [str(tmp_path / "scan.pdf"), "Scan", "B", "en"],
                                   [str(tmp_path / "x.djvu"), "Djvu", "C", "fr"], [str(tmp_path / "missing.pdf"), "Missing", "D", "en"]])
    batch.main([str(tmp_path / "b.csv"), str(tmp_path / "out"), "--jobs", "2"])
    summary = {r["title"]: r for r in json.load(open(tmp_path / "out" / "summary.json"))}
    assert summary["Text"]["pages_below_97pct"] == 0 and "error" not in summary["Text"]
    assert summary["Scan"]["ocr"] is True and os.path.exists(tmp_path / "out" / "001" / "book.epub")
    assert "error" not in summary["Djvu"]
    assert "error" in summary["Missing"]


def test_batch_ocr_failure_and_render(tmp_path, dict_dir, fake_bin):
    fake_bin("ocrmypdf", "import sys; sys.exit(3)")
    fake_bin("ebook-convert", "import sys; sys.exit(0)")
    blank = pymupdf.open(); blank.new_page(); blank.save(str(tmp_path / "scan.pdf"))
    write_csv(tmp_path / "b.csv", [[str(tmp_path / "scan.pdf"), "Scan", "B", "en"]])
    batch.main([str(tmp_path / "b.csv"), str(tmp_path / "out"), "--force-ocr", "--render"])
    r = json.load(open(tmp_path / "out" / "summary.json"))[0]
    assert r["error"].startswith("ocr failed")


# ------------------------------------------------------------------ calibre
@pytest.fixture
def calibre_lib(tmp_path, fake_bin):
    lib = tmp_path / "lib"
    good = lib / "Ann Author" / "Good (1)"; good.mkdir(parents=True)
    make_epub(str(good / "Good.epub"), [("a.xhtml", "<p>" + "Plain good text for the reader. " * 30 + "</p>", "")])
    from PIL import Image
    Image.new("RGB", (40, 60), "white").save(good / "cover.jpg")
    dam = lib / "Bob Writer" / "Damaged (2)"; dam.mkdir(parents=True)
    body = "".join(f"<p>The sentence number {i} of the book goes on and on for a while about the market and then</p>"
                   f"<p>continues here in the next paragraph where it finally ends with a full stop.</p>" for i in range(40))
    make_epub(str(dam / "Damaged.epub"), [("a.xhtml", body, "")])
    meta = [{"id": 1, "title": "Good", "authors": "Ann Author", "languages": ["eng"], "uuid": "u1", "formats": [str(good / "Good.epub")]},
            {"id": 2, "title": "Damaged", "authors": "Bob Writer", "languages": ["fra"], "uuid": "u2", "formats": [str(dam / "Damaged.epub")]},
            {"id": 3, "title": "Pdf only", "authors": "C", "languages": [], "uuid": "u3", "formats": ["/x/y.pdf"]}]
    calls = tmp_path / "calls.txt"
    fake_bin("calibredb", f"""
        import json, sys
        args = sys.argv[1:]
        if "list" in args:
            print(json.dumps({meta!r}))
        else:
            open({str(calls)!r}, "a").write(" ".join(args) + "\\n")
    """)
    return lib, calls


def test_calibre_dry_run_and_apply(tmp_path, dict_dir, calibre_lib, monkeypatch):
    lib, calls = calibre_lib
    monkeypatch.setattr(shutil, "which", lambda n: None)  # no epubcheck: text comparison only
    calibre.main([str(lib), str(tmp_path / "work"), "--reflow", "--jobs", "1"])
    rep = {r["id"]: r for r in json.load(open(tmp_path / "work" / "report.json"))}
    assert set(rep) == {"1", "2"} and rep["2"]["reflowed"] and not calls.exists()
    calibre.main([str(lib), str(tmp_path / "work2"), "--apply", "--ids", "1", "--backup", str(tmp_path / "bk")])
    assert "add_format 1" in calls.read_text()
    assert (tmp_path / "bk" / "1_Good.epub").exists()


# ------------------------------------------------------------------ fetch
def test_fetch_gutenberg_and_wikisource(tmp_path, fake_bin, monkeypatch):
    good = make_epub(str(tmp_path / "g.epub"), [("a.xhtml", "<p>" + "word " * 4000 + "</p>", "")])
    small = make_epub(str(tmp_path / "s.epub"), [("a.xhtml", "<p>table of contents only</p>", "")])
    fake_bin("curl", f"""
        import shutil, sys
        url, out = sys.argv[-1], sys.argv[sys.argv.index("-o") + 1]
        if "gutenberg" in url: shutil.copy({good!r}, out)
        elif "Stub" in url: shutil.copy({small!r}, out)
        else: sys.exit(22)
    """)
    man = tmp_path / "m.txt"
    man.write_text("# comment\nG:1342|Pride|Austen|en\nW:Stub|Stub|X|fr\nW:Fail|Fail|Y|fr\n")
    monkeypatch.setattr(fetch.time, "sleep", lambda s: None)
    code = fetch.main([str(man), str(tmp_path / "dl")])
    st = json.load(open(tmp_path / "dl" / "status.json"))
    assert st["000"]["ok"] and not st["001"]["ok"] and st["002"]["err"]
    assert code == 1
    fetch.fetch(str(man), str(tmp_path / "dl"), sleep=False)  # already-ok entries are skipped
    with pytest.raises(ValueError):
        fetch.source_url("X:1")


# ------------------------------------------------------------------ qa
def test_analyze_library(tmp_path, dict_dir):
    lib = tmp_path / "lib"
    d = lib / "A" / "Book (7)"; d.mkdir(parents=True)
    paras = ("<p>The market is a place where the people trade stocks and the price of each order goes up</p>"
             "<p>and down every day.</p>") * 30 + "".join(f"<p>qwz{i}rt xkc{i}dd fjr{i}og glmp{i}ek trzq{i}vb plk{i}nm</p>".replace(str(i), "abcdefghijklmnopqrst"[i]) for i in range(20)) + "<p>T R A D E L I K E A K I N G</p>"
    make_epub(str(d / "b.epub"), [("a.xhtml", paras, "")])
    tiny = lib / "B" / "Tiny (8)"; tiny.mkdir(parents=True)
    make_epub(str(tiny / "t.epub"), [("a.xhtml", "<p>short</p>", "")])
    analyze.main([str(lib), str(tmp_path / "qa"), "--dict", dict_dir])
    s = json.load(open(tmp_path / "qa" / "summary.json"))
    assert s["7"]["para_break"] >= 1 and s["7"]["garbled"] >= 1 and s["8"].get("tiny")
    assert (tmp_path / "qa" / "7.txt").read_text().startswith("==")


def test_epubcheck_module(tmp_path, fake_bin, capsys):
    make_epub(str(tmp_path / "a.epub"), [("a.xhtml", "<p>x</p>", "")])
    fake_bin("epubcheck", """
        import json, sys
        out = sys.argv[sys.argv.index("--json") + 1]
        json.dump({"messages": [{"ID": "RSC-005", "severity": "ERROR", "message": "bad", "locations": [{"path": "x"}]},
                                {"ID": "W", "severity": "WARNING", "message": "warn", "locations": []}]}, open(out, "w"))
    """)
    code = epubcheck_mod.main([str(tmp_path), "--json", str(tmp_path / "r.json")])
    assert code == 1 and "1 errors" in capsys.readouterr().out.replace("   ", " ")


# ------------------------------------------------------------------ util + cli
def test_dict_dir(monkeypatch, tmp_path):
    monkeypatch.setenv("EBOOK_TOOLKIT_DICT", "/somewhere")
    assert dicts.dict_dir() == "/somewhere"
    monkeypatch.delenv("EBOOK_TOOLKIT_DICT")
    monkeypatch.chdir(tmp_path)
    (tmp_path / "dict").mkdir()
    assert dicts.dict_dir() == str(tmp_path / "dict")
    (tmp_path / "dict").rmdir()
    assert dicts.dict_dir().endswith("dict")


def test_render_and_diff(tmp_path, fake_bin, capsys):
    pdf = make_text_pdf(str(tmp_path / "r.pdf"), pages=2, figure=False, table=False)
    fake_bin("ebook-convert", f"""
        import shutil, sys
        shutil.copy({pdf!r}, sys.argv[2])
    """)
    a = make_epub(str(tmp_path / "a.epub"), [("a.xhtml", "<p>one two three four</p>", "")])
    b = make_epub(str(tmp_path / "b.epub"), [("a.xhtml", "<p>one two tree four</p>", "")])
    render.main([a, str(tmp_path / "m.png")])
    assert (tmp_path / "m.png").exists()
    textdiff.main([a, b])
    assert "'three' -> 'tree'" in capsys.readouterr().out


def test_cli(capsys):
    assert cli.main([]) == 0 and "commands:" in capsys.readouterr().out
    assert cli.main(["--version"]) == 0
    assert cli.main(["nope"]) == 2
    with pytest.raises(SystemExit):
        cli.main(["convert", "-h"])
