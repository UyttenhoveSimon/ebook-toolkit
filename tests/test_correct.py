import json
import zipfile

import pytest
from conftest import make_epub, read_epub_text

from ebook_toolkit.cli import main as cli
from ebook_toolkit.epub.correct import CorrectionError, correct

BODY = "<p>13 C.n. Me^bryHOB.  «KpacHbm Teppop»</p><p>The colIege was <i>open</i>.</p><p>twice</p><p>twice</p><pre>keep colIege</pre>"


def test_correct_blocks_and_finds(tmp_path):
    src = make_epub(str(tmp_path / "a.epub"), [("a.xhtml", BODY, "")])
    fx = [["13 C.n. Me^bryHOB. «KpacHbm Teppop»", "13 С.П. Мельгунов. «Красный террор»"],
          {"find": "colIege", "replace": "college"}, ["twice", "two times"]]
    out, log = str(tmp_path / "b.epub"), str(tmp_path / "b.log")
    assert correct(src, out, fx, log) == 4
    t = " ".join(read_epub_text(out).split())
    assert "С.П. Мельгунов. «Красный террор»" in t and "The college was open" in t and t.count("two times") == 2
    assert "keep colIege" in t and "BLOCK" in open(log).read()


def test_correct_refuses_partial_application(tmp_path, capsys):
    src = make_epub(str(tmp_path / "a.epub"), [("a.xhtml", BODY, ""), ("bad.xhtml", "<p>broken", "")])
    with pytest.raises(CorrectionError, match="block not found"):
        correct(src, str(tmp_path / "x.epub"), [["no such paragraph", "x"]])
    with pytest.raises(CorrectionError, match="2 hits, expected 1"):
        correct(src, str(tmp_path / "x.epub"), [{"find": "twice", "replace": "x"}])
    with pytest.raises(CorrectionError, match="inline markup"):
        correct(src, str(tmp_path / "x.epub"), [["The colIege was open.", "x"]])
    f = tmp_path / "fx.json"; f.write_text(json.dumps([{"find": "nothing", "replace": "x"}]))
    assert cli(["correct", src, str(tmp_path / "y.epub"), str(f)]) == 1
    f.write_text(json.dumps([{"find": "twice", "replace": "x", "count": 2}]))
    cli(["correct", src, str(tmp_path / "y.epub"), str(f)])
    assert "2 changes" in capsys.readouterr().out


def test_space_insertions_across_inline_markup(tmp_path):
    src = make_epub(str(tmp_path / "g.epub"), [("a.xhtml", "<p>Chapter of<i>Relaxation</i> and the<b>arm</b> again.</p><p>the arm</p>", "")])
    out = str(tmp_path / "h.epub")
    fx = [{"find": "ofRelaxation", "replace": "of Relaxation"}, {"find": "thearm", "replace": "the arm"}]
    assert correct(src, out, fx) == 2
    import zipfile
    html = zipfile.ZipFile(out).read("OEBPS/a.xhtml").decode()
    assert "of <i>Relaxation</i>" in html and "the <b>arm</b>" in html


def test_whole_word_finds(tmp_path):
    src = make_epub(str(tmp_path / "w.epub"), [("a.xhtml", "<p>diat is immediately diat.</p>", "")])
    out = str(tmp_path / "x.epub")
    assert correct(src, out, [{"find": "diat", "replace": "that", "count": 2, "word": True}]) == 1
    assert "that is immediately that." in read_epub_text(out)


def test_null_pair_deletes_the_block(tmp_path):
    src = make_epub(str(tmp_path / "d.epub"), [("a.xhtml", "<p>before</p><p> [111] </p><div><p>x</p>tail text<p>[112]</p></div>", "")])
    out, log = str(tmp_path / "e.epub"), str(tmp_path / "e.log")
    assert correct(src, out, [["[111]", None], ["[112]", None]], log) == 2
    t = " ".join(read_epub_text(out).split())
    assert "[111]" not in t and "[112]" not in t and "before" in t and "tail text" in t


def test_space_deletion_across_inline_markup(tmp_path):
    src = make_epub(str(tmp_path / "s.epub"), [("a.xhtml", "<p>may dama<span>g</span>\ne your machine</p><p>a damag e here</p>", "")])
    out = str(tmp_path / "t.epub")
    assert correct(src, out, [{"find": "damag e", "replace": "damage", "count": 2}]) == 2
    z = zipfile.ZipFile(out)
    x = next(z.read(n).decode() for n in z.namelist() if n.endswith("a.xhtml"))
    assert "dama<span>g</span>e your machine" in x and "a damage here" in x


def test_retag_then_fix_text_inside(tmp_path):
    src = make_epub(str(tmp_path / "r.epub"), [("a.xhtml", "<pre>A note, liv.XXI here.</pre><pre>Another note.</pre>", "")])
    out = str(tmp_path / "s.epub")
    assert correct(src, out, [{"retag": "pre", "to": "p", "count": 2}, {"find": "liv.XXI", "replace": "liv. XXI"}]) == 3
    z = zipfile.ZipFile(out)
    x = next(z.read(n).decode() for n in z.namelist() if n.endswith("a.xhtml"))
    assert "<pre" not in x and "<p>A note, liv. XXI here.</p>" in x
    with pytest.raises(CorrectionError, match="retag 'pre': 2 hits, expected 3"):
        correct(src, out, [{"retag": "pre", "to": "p", "count": 3}])


def test_space_in_find_matches_source_line_breaks(tmp_path):
    src = make_epub(str(tmp_path / "w.epub"), [("a.xhtml", "<p>Thefirstknown Jews in Romein\n161BC,were here.</p>", "")])
    out = str(tmp_path / "x.epub")
    assert correct(src, out, [{"find": "Romein 161BC,were", "replace": "Rome in 161BC, were"}]) == 1
    assert "Rome in 161BC, were here." in " ".join(read_epub_text(out).split())


def test_regex_corrections(tmp_path):
    src = make_epub(str(tmp_path / "g.epub"), [("a.xhtml", "<p>In the 1 8th century and in 1 968 ( 1 ) and 1 950s.</p>", "")])
    out = str(tmp_path / "h.epub")
    fx = [{"regex": r"(?<![\d,.])1 (\d{3}s?|\dth)\b", "replace": r"1\1", "count": 3}]
    assert correct(src, out, fx) == 1
    assert "In the 18th century and in 1968 ( 1 ) and 1950s." in " ".join(read_epub_text(out).split())
    with pytest.raises(CorrectionError, match="3 hits, expected 4"):
        correct(src, out, [dict(fx[0], count=4)])


def test_drop_inline_elements(tmp_path):
    src = make_epub(str(tmp_path / "d.epub"), [("a.xhtml", "<p>nos minutes<sub>z </sub>valent cher, <i>x</i>campaign and <sub>2</sub></p>", "")])
    out = str(tmp_path / "e.epub")
    assert correct(src, out, [{"drop": "sub", "text": "z", "count": 1}, {"drop": "i", "text": "x", "count": 1}]) == 2
    t = " ".join(read_epub_text(out).split())
    assert "nos minutes valent cher, campaign and 2" in t
    with pytest.raises(CorrectionError, match="drop sub:'q': 0 hits, expected 1"):
        correct(src, out, [{"drop": "sub", "text": "q"}])


def test_join_paragraph_cut_by_page_break(tmp_path):
    body = "<p>The market was <i>very</i></p>\n<p>volatile that year.</p>\n<p>Next.</p><p>hyphen- </p><p>ated</p>"
    src = make_epub(str(tmp_path / "j.epub"), [("a.xhtml", body, "")])
    out = str(tmp_path / "k.epub")
    fx = [{"join": "volatile that", "count": 1}, {"join": "ated", "sep": "", "count": 1}, {"find": "hyphen-", "replace": "hyphen"}]
    assert correct(src, out, fx) == 3
    z = zipfile.ZipFile(out).read("OEBPS/a.xhtml").decode()
    assert "<p>The market was <i>very</i> volatile that year.</p>" in z and "<p>hyphenated</p>" in z and z.count("<p>") == 3
    with pytest.raises(CorrectionError, match="join 'Next.': 0 hits, expected 1"):
        correct(src, out, [{"join": "Next.", "count": 1}, {"join": "volatile", "count": 1}, {"join": "Next.", "count": 1}])


def test_join_key_ignores_spacing_fixed_before(tmp_path):
    src = make_epub(str(tmp_path / "s.epub"), [("a.xhtml", "<p>the most</p><p>cost - effective way</p>", "")])
    out = str(tmp_path / "t.epub")
    assert correct(src, out, [{"regex": r"(?<=\w) - (?=\w)", "replace": "-"}, {"join": "cost - effective"}]) == 2
    assert "<p>the most cost-effective way</p>" in zipfile.ZipFile(out).read("OEBPS/a.xhtml").decode()


def test_line_break_hyphen_across_inline_markup(tmp_path):
    src = make_epub(str(tmp_path / "h.epub"), [("a.xhtml", "<p><i>these tribu-</i> <i>nals</i> and pro- tests</p>", "")])
    out = str(tmp_path / "i.epub")
    assert correct(src, out, [{"find": "tribu- nals", "replace": "tribunals"}, {"find": "pro- tests", "replace": "protests"}]) == 2
    x = zipfile.ZipFile(out).read("OEBPS/a.xhtml").decode()
    assert "<i>these tribu</i><i>nals</i> and protests" in x
