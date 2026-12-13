import zipfile

from conftest import make_epub, read_epub_text

from ebook_toolkit.cli import main as cli
from ebook_toolkit.epub.polish import polish

EN = ("<p>He had [[74]] spent half an hour there ’ s nothing, it won ’ t be voluntary. [[5]]</p>"
      "<p>[[6]] The subjective cri- teria and the two- thirds rule, pre- and post-war.</p>"
      "<p>You can’t slip up on um; you’ve swore ’t if you didn’t. A zorbleh- quux remains, fat- but fine.</p><pre>keep [[1]] it</pre>")


def test_polish_en(tmp_path, dict_dir):
    src = make_epub(str(tmp_path / "a.epub"), [("a.xhtml", EN, "")])
    out, log = str(tmp_path / "b.epub"), str(tmp_path / "b.log")
    fx = polish(src, out, dict_dir, "en", log)
    t = " ".join(read_epub_text(out).split())
    assert "had spent" in t and "there’s nothing" in t and "won’t be voluntary." in t and "[[6]]" not in t
    assert "criteria" in t and "two-thirds" in t and "pre- and post-war" in t
    assert "swore ’t" in t and "zorbleh- quux" in t and "fat- but" in t and "keep [[1]] it" in t
    assert fx["page_marker"] == 3 and fx["apostrophe"] == 2 and fx["hyphen"] == 2
    assert "page_marker" in open(log).read()
    assert zipfile.ZipFile(out).namelist()[0] == "mimetype"


def test_polish_fr_and_dashes(tmp_path, dict_dir, capsys):
    body = "<p>Il dit que l ’ homme et qu’ il était par- dessus tout, celui\u2212ci, 3 \u2212 2.</p>" + "<p>Mike� when� and inside� yes.</p>" * 4
    src = make_epub(str(tmp_path / "f.epub"), [("a.xhtml", body, ""), ("bad.xhtml", "<p>broken", "")])
    out = str(tmp_path / "g.epub")
    fx = polish(src, out, dict_dir, "fr")
    t = read_epub_text(out)
    assert "l’homme" in t and "qu’il" in t and "par-dessus" in t and "Mike—when—and inside—yes." in t and "celui-ci, 3 \u2212 2" in t
    assert fx["dash"] == 12 and fx["minus"] == 1
    cli(["polish", src, str(tmp_path / "h.epub"), "--lang", "fr", "--dict", dict_dir])
    assert "dash=12" in capsys.readouterr().out


def test_polish_leaves_scattered_replacement_chars(tmp_path, dict_dir, capsys):
    src = make_epub(str(tmp_path / "r.epub"), [("a.xhtml", "<p>diversit�r the�' together</p>", "")])
    assert not polish(src, str(tmp_path / "s.epub"), str(tmp_path / "nodict"), "en")
    cli(["polish", src, str(tmp_path / "t.epub")])
    assert "no changes" in capsys.readouterr().out
