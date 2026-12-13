"""Word-level differences between two EPUBs (to review automatic corrections)."""
import collections
import difflib

from ..epub.reader import spine_text


def words(path):
    return " ".join(b[1] for b in spine_text(path)).split()


def diff(a_path, b_path):
    a, b = words(a_path), words(b_path)
    ch = collections.Counter()
    for op, a1, a2, b1, b2 in difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes():
        if op != "equal":
            ch[(" ".join(a[a1:a2])[:60], " ".join(b[b1:b2])[:60])] += 1
    return ch


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit diff", description="Show word-level differences between two EPUBs.")
    ap.add_argument("a"); ap.add_argument("b"); ap.add_argument("-n", type=int, default=60)
    a = ap.parse_args(argv)
    ch = diff(a.a, a.b)
    print(len(ch), "distinct changes,", sum(ch.values()), "in total")
    for (x, y), c in ch.most_common(a.n):
        print(f"  {c:4d}x  {x!r} -> {y!r}")
