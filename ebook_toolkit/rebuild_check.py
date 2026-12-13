"""Rebuild an EPUB into strict EPUB 3 and prove nothing was lost.

usage: rebuild_check.py in.epub out.epub [--meta meta.json] [--json report.json]

Steps:
  1. rebuild.py in.epub -> out.epub
  2. EPUBCheck on out.epub (skipped with a note if epubcheck is not installed)
  3. word-by-word comparison of the reading-order text of in.epub and out.epub

Exit code 0 only when the result is perfect: no EPUBCheck error or warning and no word lost.
Text that readers never see (HTML comments, a navigation page that was part of the spine,
reading-order duplicates) can legitimately differ; such differences are listed in the report.
"""
import argparse, difflib, json, os, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import analyze  # noqa: E402  (spine_text)


def words(path):
    return re.findall(r"\w+", " ".join(b[1] for b in analyze.spine_text(path)).lower())


def check(src, out, meta=None, timeout=3600):
    rep = {"source": src, "output": out}
    cmd = [sys.executable, "-I", os.path.join(HERE, "rebuild.py"), src, out] + ([meta] if meta else [])
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    if r.returncode:
        rep["error"] = r.stderr[-800:]
        return rep
    rep["rebuild"] = json.loads(r.stdout.strip().splitlines()[-1])
    if shutil.which("epubcheck"):
        with tempfile.TemporaryDirectory() as td:
            j = os.path.join(td, "c.json")
            subprocess.run(["epubcheck", out, "--json", j, "-q"], capture_output=True, timeout=timeout)
            msgs = json.load(open(j)).get("messages", [])
        rep["errors"] = [(m["ID"], m["message"], (m.get("locations") or [{}])[0].get("path"))
                         for m in msgs if m["severity"] in ("FATAL", "ERROR")]
        rep["warnings"] = [(m["ID"], m["message"]) for m in msgs if m["severity"] == "WARNING"]
    else:
        rep["epubcheck"] = "not installed"
    w0, w1 = words(src), words(out)
    rep["words_in"], rep["words_out"] = len(w0), len(w1)
    lost, diffs = 0, []
    if len(w0) < 400000:
        for op, a1, a2, b1, b2 in difflib.SequenceMatcher(None, w0, w1, autojunk=False).get_opcodes():
            if op in ("delete", "replace"):
                lost += a2 - a1
                if len(diffs) < 20:
                    diffs.append({"before": " ".join(w0[a1:a2])[:200], "after": " ".join(w1[b1:b2])[:200]})
    else:  # very large books: compare word multisets
        from collections import Counter
        d = Counter(w0) - Counter(w1)
        lost = sum(d.values())
        diffs = [{"before": w, "after": ""} for w, _ in d.most_common(20)]
    rep["words_lost"], rep["diff"] = lost, diffs
    rep["perfect"] = not rep.get("errors") and not rep.get("warnings") and lost == 0
    return rep


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("src"); ap.add_argument("out")
    ap.add_argument("--meta", help="JSON with title/authors/language/uuid/cover")
    ap.add_argument("--json", help="write the full report here")
    a = ap.parse_args()
    rep = check(a.src, a.out, a.meta)
    if a.json:
        json.dump(rep, open(a.json, "w"), ensure_ascii=False, indent=1)
    print(json.dumps({k: (len(v) if isinstance(v, list) else v) for k, v in rep.items()}, ensure_ascii=False))
    sys.exit(0 if rep.get("perfect") else 1)


if __name__ == "__main__":
    main()
