"""Apply hand-made text corrections to an EPUB, verifiably.

The corrections file is JSON: a list whose items are either
- ``["old paragraph text", "new paragraph text"]``: a block (p, li, h1-h6, dd, dt, td, blockquote, div without
  block children) whose whitespace-normalised text equals the old text gets the new text (``null`` deletes the
  block, e.g. a page number left alone in its paragraph); or
- ``{"find": "...", "replace": "...", "count": 1}``: a substring replaced inside single text nodes
  (``"word": true`` restricts it to whole words); or
- ``{"regex": "(?<!\\d)1 (\\d{3})(?!\\d)", "replace": "1\\1", "count": 40}``: a regular expression, for systematic
  scanning damage (spaced digits, ...), replaced inside single text nodes; or
- ``{"drop": "sub", "text": "z", "count": 1}``: inline elements of that tag whose whole text is the given text are
  removed, their tail kept (stray scanner letters, page numbers printed inside the text); or
- ``{"retag": "pre", "to": "p", "count": 13}``: elements renamed (e.g. footnotes wrongly set as preformatted text),
  applied before the text corrections; or
- ``{"join": "nombreux, et la", "count": 1}``: a block whose text starts with the given text is merged into the
  block just before it (a paragraph cut in two by a page break), joined with ``"sep"`` (default one space);
  applied after the text corrections, the key compared on letters and digits only.

Every correction must apply exactly as expected (a block pair at least once, a find/replace ``count`` times,
default 1), otherwise nothing is written and the mismatches are reported. Every change is logged.
"""
import json
import re
import zipfile

from lxml import etree

BLOCKS = {"p", "li", "h1", "h2", "h3", "h4", "h5", "h6", "dd", "dt", "td", "th", "blockquote", "div"}
SKIP = {"pre", "code", "script", "style"}


def norm(t):
    return re.sub(r"\s+", " ", t or "").strip()


class CorrectionError(ValueError):
    pass


def _space_insert(c):
    """index where the replacement only inserts one space into the find string, else None"""
    f, r = c["find"], c["replace"]
    if len(r) != len(f) + 1:
        return None
    k = next((i for i in range(len(f)) if f[i] != r[i]), len(f))
    return k if r[k] == " " and r[:k] + r[k + 1:] == f else None


def _space_delete(c):
    """index of the space the replacement removes from the find string, else None"""
    f, r = c["find"], c["replace"]
    if len(f) != len(r) + 1:
        return None
    k = next((i for i in range(len(r)) if f[i] != r[i]), len(r))
    return k if f[k] == " " and f[:k] + f[k + 1:] == r else None


def _cut(c):
    """what the replacement removes from the find string, when it straddles inline markup: one space, or a
    leftover line-break hyphen with its space ("tribu-</i> <i>nals"); returns (index, pattern, length) or None"""
    k = _space_delete(c)
    if k is not None:
        return k, r"\s+", 1
    f, r = c["find"], c["replace"]
    if f.count("- ") == 1 and f.replace("- ", "") == r:
        return f.index("- "), r"-\s+", 2
    return None


def _segments(el):
    """(node, attribute) text pieces of a block in reading order"""
    yield el, "text"
    for ch in el:
        if isinstance(ch.tag, str):
            yield from _segments(ch)
        yield ch, "tail"


def _letters(t):
    """letters and digits only: a join key still matches after spacing or punctuation fixes"""
    return re.sub(r"[\W_]+", "", t or "").lower()


def _leaf_block(el):
    """a block element (p, li, ...) without block children"""
    return (isinstance(el.tag, str) and etree.QName(el).localname.lower() in BLOCKS
            and not any(isinstance(ch.tag, str) and etree.QName(ch).localname.lower() in BLOCKS for ch in el))


def _join_into(prev, el, sep):
    """move EL's content to the end of PREV (separated by SEP) and remove EL, keeping the whitespace after it"""
    if len(prev):
        prev[-1].tail = (prev[-1].tail or "").rstrip() + sep + (el.text or "").lstrip()
    else:
        prev.text = (prev.text or "").rstrip() + sep + (el.text or "").lstrip()
    for ch in list(el):
        prev.append(ch)
    prev.tail = el.tail
    el.getparent().remove(el)


_K = 4


def _prepare(finds):
    """per find/regex entry: (compiled pattern or None, plain needle or None, index key); the key (first _K
    characters of the find's longest piece) lets a text node skip every entry whose needle it cannot contain"""
    prep = []
    for c in finds:
        if "regex" in c:
            prep.append((re.compile(c["regex"]), None, None))
        elif " " in c["find"] or c.get("word"):
            pat = r"\s+".join(re.escape(x) for x in c["find"].split(" "))
            if c.get("word"):
                pat = rf"(?<![\w’'-]){pat}(?![\w’'-])"
            needle = max(c["find"].split(" "), key=len)
            prep.append((re.compile(pat), needle, needle[:_K] if len(needle) >= _K else None))
        else:
            prep.append((None, c["find"], c["find"][:_K] if len(c["find"]) >= _K else None))
    index, always = {}, []
    for k, (_, _, key) in enumerate(prep):
        (index.setdefault(key, []) if key else always).append(k)
    return prep, index, always


def _node_texts(el, tag):
    """the element's own text and tail that find entries may change"""
    return [v for a, v in (("text", el.text), ("tail", el.tail)) if v and not (a == "text" and tag in SKIP)]


def _candidates(prep, texts):
    """entries that may apply to these texts, in list order (applying order is part of the result)"""
    _, index, always = prep
    ks = set(always)
    for v in texts:
        for i in range(len(v) - _K + 1):
            hit = index.get(v[i:i + _K])
            if hit:
                ks.update(hit)
    return sorted(ks)


def correct(src, dst, corrections, logf=None):
    """Apply CORRECTIONS (a list, or a path to a JSON file) to SRC and write DST; returns the number of changes."""
    if isinstance(corrections, str):
        with open(corrections, encoding="utf-8") as f:
            corrections = json.load(f)
    pairs = {norm(c[0]): c[1] for c in corrections if isinstance(c, list)}
    finds = [c if "find" in c else dict(c, find=c["regex"]) for c in corrections if isinstance(c, dict) and ("find" in c or "regex" in c)]
    retags = [c for c in corrections if isinstance(c, dict) and "retag" in c]
    rhits = [0] * len(retags)
    drops = [c for c in corrections if isinstance(c, dict) and "drop" in c]
    dhits = [0] * len(drops)
    joins = [c for c in corrections if isinstance(c, dict) and "join" in c]
    jhits = [0] * len(joins)
    used = dict.fromkeys(pairs, 0)
    hits = [0] * len(finds)
    prep = _prepare(finds)
    log = []
    z = zipfile.ZipFile(src)
    files = {i.filename: z.read(i.filename) for i in z.infolist() if not i.filename.endswith("/")}
    for n, raw in list(files.items()):
        if not n.lower().endswith((".xhtml", ".html", ".htm")):
            continue
        try:
            root = etree.fromstring(raw, etree.XMLParser(huge_tree=True, resolve_entities=False))
        except etree.XMLSyntaxError:
            continue
        changed = False
        drop = []
        for k, c in enumerate(drops):
            for el in list(root.iter()):
                if (isinstance(el.tag, str) and etree.QName(el).localname == c["drop"]
                        and norm("".join(el.itertext())) == norm(c["text"])):
                    parent, tail = el.getparent(), el.tail or ""
                    inner = "".join(el.itertext())
                    if inner[-1:].isspace() and not tail[:1].isspace():
                        tail = " " + tail  # the dropped letters carried the word space
                    prev = el.getprevious()
                    if prev is not None:
                        prev.tail = (prev.tail or "") + (tail or "")
                    else:
                        parent.text = (parent.text or "") + (tail or "")
                    parent.remove(el)
                    dhits[k] += 1; changed = True
                    log.append(f"DROP\t{c['drop']}:{c['text']}\t")
        for k, c in enumerate(retags):
            for el in list(root.iter()):
                if isinstance(el.tag, str) and etree.QName(el).localname == c["retag"]:
                    el.tag = etree.QName(etree.QName(el).namespace, c["to"]).text if etree.QName(el).namespace else c["to"]
                    rhits[k] += 1; changed = True
                    log.append(f"RETAG\t{c['retag']}\t{c['to']}")
        for el in root.iter():
            if not isinstance(el.tag, str):
                continue
            tag = etree.QName(el).localname.lower()
            if pairs and tag in BLOCKS and not any(isinstance(c.tag, str) and etree.QName(c).localname.lower() in BLOCKS for c in el):
                t = norm("".join(el.itertext()))
                if t in pairs:
                    if pairs[t] is None:
                        drop.append(el)
                        used[t] += 1; changed = True
                        log.append(f"BLOCK\t{t}\t")
                        continue
                    if len(el):
                        raise CorrectionError(f"block with inline markup, use find/replace: {t[:80]}")
                    el.text = pairs[t]
                    used[t] += 1; changed = True
                    log.append(f"BLOCK\t{t}\t{pairs[t]}")
                    continue
            todo = _candidates(prep, _node_texts(el, tag))
            while todo:
                k = todo.pop(0)
                c = finds[k]
                rx, needle = prep[0][k][0], prep[0][k][1]
                for attr in ("text", "tail"):
                    if attr == "text" and tag in SKIP:
                        continue
                    v = getattr(el, attr)
                    if not v:
                        continue
                    if "regex" in c:
                        nv, n_ = rx.subn(c["replace"], v)
                    elif rx is not None:
                        # a space in the find string matches any run of whitespace (source line breaks)
                        if needle not in v:
                            continue
                        nv, n_ = rx.subn(lambda m, r=c["replace"]: r, v)
                    elif needle in v:
                        nv, n_ = v.replace(needle, c["replace"]), v.count(needle)
                    else:
                        continue
                    if n_:
                        hits[k] += n_
                        setattr(el, attr, nv)
                        changed = True
                        # the new text may now hold what a later entry looks for: refresh the candidates
                        todo = [j for j in _candidates(prep, _node_texts(el, tag)) if j > k]
                        log.append(f"FIND\t{c['find']}\t{c['replace']}")
        for el in drop:
            parent, tail = el.getparent(), el.tail
            if tail and tail.strip():
                prev = el.getprevious()
                if prev is not None:
                    prev.tail = (prev.tail or "") + tail
                else:
                    parent.text = (parent.text or "") + tail
            parent.remove(el)
        # space insertions/deletions and line-break hyphens whose occurrence straddles inline markup
        # ("of<i>Relaxation</i>", "dama<span>g</span> e", "tribu-</i> <i>nals")
        for k, c in enumerate(finds):
            if "regex" in c:
                continue
            pos = _space_insert(c)
            cut = _cut(c) if pos is None else None
            if cut is not None:
                dpos, sep, n_sep = cut
                rx = re.compile(re.escape(c["find"][:dpos]) + sep + re.escape(c["find"][dpos + n_sep:]))
                for el in root.iter():
                    if not isinstance(el.tag, str) or etree.QName(el).localname.lower() not in BLOCKS:
                        continue
                    if any(isinstance(ch.tag, str) and etree.QName(ch).localname.lower() in BLOCKS for ch in el):
                        continue
                    while True:
                        segs = list(_segments(el))
                        full = "".join(getattr(o, a) or "" for o, a in segs)
                        m = rx.search(full)
                        if not m:
                            break
                        a0 = m.start() + dpos
                        a1 = a0 + len(re.match(sep, full[a0:]).group(0))
                        off = 0
                        for o, a in segs:
                            t = getattr(o, a) or ""
                            lo, hi = max(a0, off), min(a1, off + len(t))
                            if lo < hi:
                                setattr(o, a, t[:lo - off] + t[hi - off:])
                            off += len(t)
                        hits[k] += 1; changed = True
                        log.append(f"FIND*\t{c['find']}\t{c['replace']}")
                continue
            if pos is None:
                continue
            for el in root.iter():
                if not isinstance(el.tag, str) or etree.QName(el).localname.lower() not in BLOCKS:
                    continue
                if any(isinstance(ch.tag, str) and etree.QName(ch).localname.lower() in BLOCKS for ch in el):
                    continue
                segs = list(_segments(el))
                full = "".join(getattr(o, a) or "" for o, a in segs)
                start = 0
                while (j := full.find(c["find"], start)) >= 0:
                    start = j + len(c["find"])
                    at, off = j + pos, 0
                    for o, a in segs:
                        t = getattr(o, a) or ""
                        if off < at <= off + len(t) and at - off > 0:
                            setattr(o, a, t[:at - off] + " " + t[at - off:])
                            break
                        off += len(t)
                    hits[k] += 1; changed = True
                    log.append(f"FIND*\t{c['find']}\t{c['replace']}")
                    segs = list(_segments(el)); full = "".join(getattr(o, a) or "" for o, a in segs)
                    start = j + len(c["find"]) + 1
        for k, c in enumerate(joins):
            for el in list(root.iter()):
                if not _leaf_block(el) or not _letters("".join(el.itertext())).startswith(_letters(c["join"])):
                    continue
                prev = el.getprevious()
                while prev is not None and not isinstance(prev.tag, str):
                    prev = prev.getprevious()
                if prev is None or not _leaf_block(prev):
                    continue
                _join_into(prev, el, c.get("sep", " "))
                jhits[k] += 1; changed = True
                log.append(f"JOIN\t{c['join']}\t")
        if changed:
            files[n] = etree.tostring(root, xml_declaration=True, encoding="utf-8")
    problems = [f"block not found: {k[:80]}" for k, v in used.items() if not v]
    problems += [f"find {c['find'][:60]!r}: {h} hits, expected {c.get('count', 1)}" for c, h in zip(finds, hits) if h != c.get("count", 1)]
    problems += [f"drop {c['drop']}:{c['text']!r}: {h} hits, expected {c.get('count', 1)}" for c, h in zip(drops, dhits) if h != c.get("count", 1)]
    problems += [f"retag {c['retag']!r}: {h} hits, expected {c.get('count', 1)}" for c, h in zip(retags, rhits) if h != c.get("count", 1)]
    problems += [f"join {c['join'][:60]!r}: {h} hits, expected {c.get('count', 1)}" for c, h in zip(joins, jhits) if h != c.get("count", 1)]
    if problems:
        raise CorrectionError("; ".join(problems))
    with zipfile.ZipFile(dst, "w") as zo:
        zo.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
        for n, d in files.items():
            if n != "mimetype":
                zo.writestr(n, d, compress_type=zipfile.ZIP_DEFLATED)
    if logf:
        with open(logf, "w", encoding="utf-8") as f:
            f.write("\n".join(log) + "\n")
    return len(log)


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit correct", description="Apply hand-made text corrections (JSON) to an EPUB, verifiably.")
    ap.add_argument("src"); ap.add_argument("dst"); ap.add_argument("corrections"); ap.add_argument("--log", default=None)
    a = ap.parse_args(argv)
    try:
        print(f"{correct(a.src, a.dst, a.corrections, a.log)} changes")
    except CorrectionError as e:
        print(f"error: {e}")
        return 1
