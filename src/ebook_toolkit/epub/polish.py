"""Conservative in-text fixes for artifacts that survive in otherwise well-formed EPUBs.

Only text nodes change; markup, ids and files are kept. Every change is logged.
- page markers left by scanners: ``[[74]]``
- spaced apostrophes: ``won ’ t`` -> ``won’t``, ``l ’ homme`` -> ``l’homme``
- line-break hyphens followed by a space: ``cri- teria`` -> ``criteria``, ``par- dessus`` -> ``par-dessus``
- minus signs used as hyphens: ``celui−ci`` -> ``celui-ci``
- U+FFFD used throughout a book where an em-dash was lost: ``Mike� when`` -> ``Mike—when``
"""
import collections
import re
import zipfile

from lxml import etree

SKIP = {"pre", "code", "script", "style"}
WORD = re.compile(r"[^\W\d_]+", re.U)
PAGE_MARK = re.compile(r"\s*\[\[\d{1,4}\]\]\s*")
APOS_EN = re.compile(r"(?<=[^\W\d_]) ([’']) (?=(?:s|t|ll|re|ve|d|m)\b)")
APOS_FR = re.compile(r"\b(qu|Qu|[ldjnmcstLDJNMCST])(?: ([’'])\s?|([’']) )(?=[^\W\d_])")
HYPH = re.compile(r"\b([^\W\d_]{2,})- (?!(?:and|or|to|nor|et|ou|und|oder|bis)\b)([a-zà-ÿ]{2,})\b")
MINUS = re.compile(r"(?<=[^\W\d_])\u2212(?=[^\W\d_])")
CONT = re.compile(r"[^\W\d_](?:� ?)")


def load_words(dict_dir, lang):
    words = {}
    try:
        with open(f"{dict_dir}/{lang}.txt", encoding="utf-8", errors="ignore") as f:
            for line in f:
                w, _, c = line.rstrip().rpartition(" ")
                if c.isdigit() and int(c) >= 3:
                    words[w.lower()] = int(c)
    except OSError:
        pass
    return words


def polish(src, dst, dict_dir, lang, logf=None):
    """Apply the fixes to SRC and write DST; returns a Counter of fixes by kind."""
    z = zipfile.ZipFile(src)
    files = {i.filename: z.read(i.filename) for i in z.infolist() if not i.filename.endswith("/")}
    docs = {}
    for n, raw in files.items():
        if n.lower().endswith((".xhtml", ".html", ".htm")):
            try:
                docs[n] = etree.fromstring(raw, etree.XMLParser(huge_tree=True, resolve_entities=False))
            except etree.XMLSyntaxError:
                pass

    def nodes():
        for root in docs.values():
            for el in root.iter():
                if not isinstance(el.tag, str):
                    continue
                tag = etree.QName(el).localname.lower()
                if tag not in SKIP:
                    yield el, "text"
                parent = el.getparent()
                if parent is not None and etree.QName(parent).localname.lower() not in SKIP:
                    yield el, "tail"

    alltext = "".join(getattr(el, a) or "" for el, a in nodes())
    vocab = collections.Counter(w.lower() for w in WORD.findall(alltext))
    hyphenated = {m.group(0).lower() for m in re.finditer(r"[^\W\d_]+-[^\W\d_]+", alltext)}
    dic = load_words(dict_dir, lang)
    n_fffd = alltext.count("�")
    dash_book = n_fffd >= 10 and len(CONT.findall(alltext)) >= 0.9 * n_fffd

    fixes = collections.Counter()
    log = open(logf, "w", encoding="utf-8") if logf else None

    def note(kind, before, after):
        fixes[kind] += 1
        if log:
            log.write(f"{kind}\t{before}\t{after}\n")

    def score(w):
        w = w.lower()
        return dic.get(w, 0) + 1000 * (vocab[w] if "-" not in w else w in hyphenated)

    def hyph(m):
        """keep the hyphen of an attested compound, else join an attested word, else leave the text alone"""
        a, b = m.group(1), m.group(2)
        comp, joined = score(f"{a}-{b}"), score(a + b)
        if comp >= 200 and comp >= joined:
            out = f"{a}-{b}"
        elif joined >= 20:
            out = a + b
        else:
            return m.group(0)
        note("hyphen", m.group(0), out)
        return out

    def fix(t):
        if not t:
            return t
        t0 = t
        if PAGE_MARK.search(t):
            for m in PAGE_MARK.finditer(t):
                note("page_marker", m.group(0).strip(), "")
            t = PAGE_MARK.sub(lambda m: " " if m.start() and m.end() < len(t) else "", t)
        if lang == "fr":
            t = APOS_FR.sub(lambda m: (note("apostrophe", m.group(0), m.group(1) + (m.group(2) or m.group(3))), m.group(1) + (m.group(2) or m.group(3)))[1], t)
        else:
            t = APOS_EN.sub(lambda m: (note("apostrophe", m.group(0), m.group(1)), m.group(1))[1], t)
        if MINUS.search(t):
            fixes["minus"] += len(MINUS.findall(t))
            t = MINUS.sub("-", t)
        t = HYPH.sub(hyph, t)
        if dash_book and "�" in t:
            t = re.sub(r"(?<=\S)� ?", lambda m: (note("dash", m.group(0), "—"), "—")[1], t)
        return t if t != t0 else t0

    for el, attr in list(nodes()):
        v = getattr(el, attr)
        nv = fix(v)
        if nv is not v:
            setattr(el, attr, nv)

    for n, root in docs.items():
        files[n] = etree.tostring(root, xml_declaration=True, encoding="utf-8")
    with zipfile.ZipFile(dst, "w") as zo:
        zo.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
        for n, d in files.items():
            if n != "mimetype":
                zo.writestr(n, d, compress_type=zipfile.ZIP_DEFLATED)
    if log:
        log.close()
    return fixes


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit polish", description="Conservative fixes of text artifacts (page markers, "
                                 "spaced apostrophes, broken hyphens, lost dashes). Every change is logged.")
    ap.add_argument("src"); ap.add_argument("dst"); ap.add_argument("--dict", default=None); ap.add_argument("--lang", default="en")
    ap.add_argument("--log", default=None)
    a = ap.parse_args(argv)
    from ..util.dicts import dict_dir
    fixes = polish(a.src, a.dst, a.dict or dict_dir(), a.lang, a.log)
    print(" ".join(f"{k}={v}" for k, v in sorted(fixes.items())) or "no changes")
