import sys, re, zipfile, html, difflib, collections
def words(p):
    z = zipfile.ZipFile(p)
    t = " ".join(html.unescape(re.sub(r"<[^>]+>", " ", z.read(n).decode())) for n in sorted(z.namelist()) if re.search(r"ch\d+\.xhtml$", n))
    return t.split()
a, b = words(sys.argv[1]), words(sys.argv[2])
sm = difflib.SequenceMatcher(None, a, b, autojunk=False)
ch = collections.Counter()
for op, a1, a2, b1, b2 in sm.get_opcodes():
    if op != "equal":
        ch[(" ".join(a[a1:a2])[:40], " ".join(b[b1:b2])[:40])] += 1
print(len(ch), sum(ch.values()))
import random; random.seed(1)
items = list(ch.items()); random.shuffle(items)
for (x, y), c in items[:int(sys.argv[3]) if len(sys.argv) > 3 else 60]: print(f"  {x!r} -> {y!r}")
