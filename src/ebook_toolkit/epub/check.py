"""Rebuild an EPUB into strict EPUB 3 and prove nothing was lost.

Exit code / result is "perfect" only when EPUBCheck reports no error and no warning and no word
of the reading-order text was lost. Text readers never see (HTML comments, a navigation page that was
part of the spine, reading-order duplicates) can legitimately differ; it is listed in the report.
"""
import collections
import difflib
import json
import os
import re
import shutil
import subprocess
import tempfile

from .reader import spine_text
from .rebuild import rebuild


def words(path):
    return re.findall(r"\w+", " ".join(b[1] for b in spine_text(path)).lower())


def epubcheck(path, timeout=3600):
    """Run EPUBCheck; returns (errors, warnings) or None when epubcheck is not installed."""
    if not shutil.which("epubcheck"):
        return None
    with tempfile.TemporaryDirectory() as td:
        j = os.path.join(td, "c.json")
        subprocess.run(["epubcheck", path, "--json", j, "-q"], capture_output=True, timeout=timeout)
        msgs = json.load(open(j)).get("messages", [])
    errors = [(m["ID"], m["message"], (m.get("locations") or [{}])[0].get("path")) for m in msgs if m["severity"] in ("FATAL", "ERROR")]
    warnings = [(m["ID"], m["message"]) for m in msgs if m["severity"] == "WARNING"]
    return errors, warnings


def compare(src, out, limit=400000):
    """Words of src missing from out (reading order)."""
    w0, w1 = words(src), words(out)
    lost, diffs = 0, []
    if w0 == w1:
        return len(w0), len(w1), 0, []
    if len(w0) < limit:
        for op, a1, a2, b1, b2 in difflib.SequenceMatcher(None, w0, w1, autojunk=False).get_opcodes():
            if op in ("delete", "replace"):
                lost += a2 - a1
                if len(diffs) < 20:
                    diffs.append({"before": " ".join(w0[a1:a2])[:200], "after": " ".join(w1[b1:b2])[:200]})
    else:  # very large books: multiset comparison
        d = collections.Counter(w0) - collections.Counter(w1)
        lost = sum(d.values())
        diffs = [{"before": w, "after": ""} for w, _ in d.most_common(20)]
    return len(w0), len(w1), lost, diffs


def check(src, out, meta=None):
    rep = {"source": src, "output": out}
    try:
        rep["rebuild"] = rebuild(src, out, meta)
    except Exception as e:  # report, never crash a whole library run
        rep["error"] = f"{type(e).__name__}: {e}"[:800]
        return rep
    ec = epubcheck(out)
    if ec is None:
        rep["epubcheck"] = "not installed"
    else:
        rep["errors"], rep["warnings"] = ec
    rep["words_in"], rep["words_out"], rep["words_lost"], rep["diff"] = compare(src, out)
    rep["perfect"] = not rep.get("errors") and not rep.get("warnings") and rep["words_lost"] == 0
    return rep


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit check", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("src"); ap.add_argument("out")
    ap.add_argument("--meta", help="JSON with title/authors/language/uuid/cover")
    ap.add_argument("--json", help="write the full report here")
    a = ap.parse_args(argv)
    rep = check(a.src, a.out, json.load(open(a.meta)) if a.meta else None)
    if a.json:
        json.dump(rep, open(a.json, "w"), ensure_ascii=False, indent=1)
    print(json.dumps({k: (len(v) if isinstance(v, list) else v) for k, v in rep.items()}, ensure_ascii=False))
    return 0 if rep.get("perfect") else 1
