"""Repair text damage left by PDF->EPUB conversions inside an existing EPUB.

usage: reflow.py in.epub out.epub DICTDIR LANG LOG
- drops running-header paragraphs repeated through the book (page numbers, letter-spaced titles, *.indd slugs)
- merges a paragraph into the previous one when the sentence obviously continues
  (previous has no closing punctuation and the next starts lowercase / with a word fragment)
- rejoins hyphenated words split at old line ends ("rudimen-tary" -> "rudimentary") when the result is a word
- restores dropped "ll"/"ff"/"fi"/"fl" ligatures ("col ege" -> "college") when the result is a word
Everything it changes is written to LOG so it can be reviewed.
"""
import collections
import os
import posixpath
import re
import urllib.parse
import zipfile

from lxml import etree


def reflow(src, dst, D, LANG, LOGF):
    """Repair text damage from old PDF conversions in SRC, write DST; every change is logged to LOGF."""
    XH = "{http://www.w3.org/1999/xhtml}"
    TERM = re.compile(r"[.!?:;…»\"”’)\]*]\s*$")
    WORD = re.compile(r"[^\W\d_]+", re.U)

    dic, freq = set(), {}
    with open(f"{D}/{LANG}.txt", encoding="utf-8", errors="ignore") as f:
        for line in f:
            w, _, c = line.rstrip().rpartition(" ")
            if c.isdigit() and int(c) >= 3:
                dic.add(w.lower()); freq[w.lower()] = int(c)
    if LANG == "en" and os.path.exists("/usr/share/dict/words"):
        dic |= {w.strip().lower() for w in open("/usr/share/dict/words")}

    z = zipfile.ZipFile(src)
    files = {n: z.read(n) for n in z.namelist() if not n.endswith("/")}
    container = files.get("META-INF/container.xml", b"").decode("utf-8", "ignore")
    m = re.search(r'full-path="([^"]+)"', container)
    opf_path = m.group(1) if m else next(n for n in files if n.endswith(".opf"))
    base = posixpath.dirname(opf_path)
    opf = files[opf_path].decode("utf-8", "ignore")
    items = {}
    for it in re.findall(r"<(?:\w+:)?item\b[^>]*>", opf):
        i = re.search(r'\bid="([^"]+)"', it); h = re.search(r'href="([^"]+)"', it); mt = re.search(r'media-type="([^"]+)"', it)
        if i and h:
            items[i.group(1)] = (posixpath.normpath(posixpath.join(base, urllib.parse.unquote(h.group(1)))), mt.group(1) if mt else "")
    spine = [items[i][0] for i in re.findall(r'<(?:\w+:)?itemref[^>]*idref="([^"]+)"', opf) if i in items and "html" in items[i][1]]

    log = open(LOGF, "w")
    trees = {}
    for n in spine:
        try:
            trees[n] = etree.fromstring(files[n])
        except Exception:
            pass


    def blocks(root):
        out = []
        for el in root.iter():
            if not isinstance(el.tag, str):
                continue
            tag = el.tag.replace(XH, "").lower()
            if tag in ("p", "div") and not any(isinstance(c.tag, str) and c.tag.replace(XH, "").lower() in ("p", "div", "table", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre") for c in el):
                if el.getparent() is not None and el.getparent().tag.replace(XH, "").lower() in ("li", "td", "th", "pre"):
                    continue
                out.append(el)
        return out


    def text(el):
        return re.sub(r"\s+", " ", "".join(el.itertext())).strip()


    def known(w):
        return w.lower() in dic


    # corpus word counts (book vocabulary) to accept book-specific words
    allblocks = [(n, el) for n in spine if n in trees for el in blocks(trees[n])]
    vocab = collections.Counter(w.lower() for _, el in allblocks for w in WORD.findall(text(el)))


    def isword(w):
        return known(w) or vocab[w.lower()] >= 3


    # 1. running heads
    TITLEK = set()
    for tag in ("title",):
        for v in re.findall(rf"<dc:{tag}[^>]*>([^<]+)</dc:{tag}>", opf):
            TITLEK.add(re.sub(r"[\W\d_]+", "", v.lower()))
            TITLEK.add(re.sub(r"[\W\d_]+", "", re.split(r"[:(]", v)[0].lower()))
    exact = collections.Counter(re.sub(r"\s+", " ", text(el).lower()) for _, el in allblocks if 0 < len(text(el)) <= 120)
    norm = lambda t: re.sub(r"\d+", "#", re.sub(r"\s+", "", t.lower()))
    cnt = collections.Counter(norm(text(el)) for _, el in allblocks if 0 < len(text(el)) <= 90)
    nbooks = max(1, len(allblocks))
    {k for k, c in cnt.items() if c >= max(5, nbooks * 0.004) and len(k) >= 4
             and not re.fullmatch(r"[*#•·~\-–—_.]+", k)}
    dropped = 0
    SLUG = re.compile(r"\.indd\s+[ivxlc\d]+(\s+\d{1,2}/\d{1,2}/\d{2,4}\s+\d{1,2}:\d{2}(:\d{2})?(\s*[AP]M)?)?\s*$|^\d{1,2}/\d{1,2}/\d{2,4}\s+\d{1,2}:\d{2}(:\d{2})?\s*([AP]M)?$")
    kill = set()
    lscount = collections.Counter(re.sub(r"[\d\s\[\]]+", "", text(el).lower()) for _, el in allblocks
                                  if re.fullmatch(r"(\[\s*[\dxivlc ]+\]\s*)?([A-Z0-9&’'] ){6,}[A-Z0-9&’']?(\s*\[?\s*[\dxivlc ]+\]?)?", text(el)))
    for idx, (n, el) in enumerate(allblocks):
        t = text(el)
        letterspaced = re.fullmatch(r"(\[\s*[\dxivlc ]+\]\s*)?([A-Z0-9&’'] ){6,}[A-Z0-9&’']?(\s*\[?\s*[\dxivlc ]+\]?)?", t)
        pageno = re.fullmatch(r"\[ (\d ?){1,4}\]|\[ [xivlc ]{1,9}\]", t)
        tk = re.sub(r"[\W\d_]+", "", t.lower())
        titled = len(tk) >= 6 and not re.search(r"www\.|@|http", t) and (
            any(tk == x or (tk in x and len(tk) >= 0.6 * len(x)) or (x in tk and len(x) >= 8 and len(x) >= 0.6 * len(tk)) for x in TITLEK if x))
        ex = exact[re.sub(r"\s+", " ", t.lower())]
        slug = SLUG.search(t)
        if slug and len(t[:slug.start()].split()) > 3:
            # slug glued to real text: cut only the slug
            for node in [el] + list(el.iterdescendants()):
                for attr in ("text", "tail"):
                    v = getattr(node, attr)
                    if v and re.search(r"\S+\.indd\s+[ivxlc\d]+", v):
                        setattr(node, attr, re.sub(r"\s*\S+\.indd\s+[ivxlc\d]+(\s+\d{1,2}/\d{1,2}/\d{2,4}\s+\d{1,2}:\d{2}(:\d{2})?(\s*[AP]M)?)?", " ", v))
            log.write(f"SLUGCUT\t{t[-80:]}\n")
            continue
        lsk = re.sub(r"[\d\s\[\]]+", "", t.lower())
        if (ex >= 15 and titled and len(t.split()) <= 12) or (letterspaced and (ex >= 3 or lscount[lsk] >= 3)) or slug or pageno:
            kill.add(idx)
            # bare page number sitting right next to a print slug
            for j in (idx - 1, idx + 1):
                if 0 <= j < len(allblocks) and allblocks[j][0] == n and re.fullmatch(r"\d{1,4}", text(allblocks[j][1])) and SLUG.search(t):
                    kill.add(j)
    for idx in sorted(kill):
        n, el = allblocks[idx]
        if el.getparent() is not None:
            log.write(f"DROP\t{text(el)[:120]}\n"); el.getparent().remove(el); dropped += 1

    # 2. merge continued sentences across paragraphs (within the same file)
    def in_run(bl, i):
        """a run of >=3 short consecutive blocks that keep continuing in lowercase = one broken paragraph"""
        def cont(k):
            if k + 1 >= len(bl):
                return False
            ta_, tb_ = text(bl[k]), text(bl[k + 1])
            return 0 < len(ta_) < 70 and 0 < len(tb_) and not TERM.search(ta_) and tb_[:1].islower() and bl[k + 1].getprevious() is bl[k]
        j = i
        while j > 0 and cont(j - 1):
            j -= 1
        k = i
        while cont(k):
            k += 1
        return k - j >= 2


    INDEXY = re.compile(r"(\d+[–-]?\d*|[ivxlc]+|see also [^,]+)\s*$", re.I)
    merged = 0
    for n in spine:
        if n not in trees:
            continue
        bl = blocks(trees[n])
        i = 0
        while i < len(bl) - 1:
            a, b = bl[i], bl[i + 1]
            ta, tb = text(a), text(b)
            if a.getparent() is None or b.getparent() is None or not ta or not tb:
                i += 1; continue
            # adjacent siblings only (nothing like an image or heading in between)
            if b.getprevious() is not a:
                i += 1; continue
            cont = False
            fa = WORD.findall(ta); fb = WORD.findall(tb)
            lasta = fa[-1] if fa else ""; firstb = fb[0] if fb else ""
            glue = ""
            if ta.endswith(("-", "­")) and firstb[:1].islower() and isword(lasta + firstb):
                cont, glue = True, "dehyph"
            elif (not TERM.search(ta) and not INDEXY.search(ta) and len(ta) > 25 and len(tb.split()) > 3
                  and not (len(ta) < 70 and len(tb) < 70 and not in_run(bl, i))
                  and not re.search(r"(,\s*\d+([–-]\d+)?|\b[Ss]ee( also)?\b[^.]*)$", ta)
                  and not re.search(r",\s*\d+([–-]\d+)?[a-z]?\s*$|\b[Ss]ee( also)?\b", tb)
                  and not re.match(r"\s*([•▪◦■\-–—*]|\(?\d+[.)]|[a-z][.)]\s)", tb)
                  and not re.match(r"\s*([•▪◦■\-–—*]|\(?\d+[.)])", ta)):
                if firstb[:1].islower() and tb[:1].isalpha():
                    # fragment continuation: "maj" + "ority"
                    if firstb and lasta and isword(lasta + firstb) and ((not isword(firstb) and not isword(lasta))
                                                                         or (len(lasta) == 1 and lasta.lower() not in "aày" and ta.endswith(" " + lasta))):
                        cont, glue = True, "nospace"
                    else:
                        cont, glue = True, "space"
            if not cont:
                i += 1; continue
            log.write(f"MERGE[{glue}]\t…{ta[-70:]} ¶ {tb[:70]}…\n")
            # move b's content into a
            last = a[-1] if len(a) else None
            btext = b.text or ""
            if glue == "dehyph":
                if last is not None:
                    last.tail = re.sub(r"[-­]\s*$", "", last.tail or "") if (last.tail or "").strip() else last.tail
                    if last.tail is None or not last.tail.strip():
                        if last.text and last.text.rstrip().endswith(("-", "­")) and len(last) == 0:
                            last.text = last.text.rstrip()[:-1]
                else:
                    a.text = re.sub(r"[-­]\s*$", "", a.text or "")
                sep = ""
            else:
                sep = "" if glue == "nospace" else " "
                if last is not None:
                    last.tail = (last.tail or "").rstrip() + sep
                else:
                    a.text = (a.text or "").rstrip() + sep
            if len(a):
                a[-1].tail = (a[-1].tail or "") + btext.lstrip()
            else:
                a.text = (a.text or "") + btext.lstrip()
            for c in list(b):
                a.append(c)
            b.getparent().remove(b)
            bl.pop(i + 1)
            merged += 1

    # 3. in-paragraph hyphen and ligature repairs on text nodes
    fixes = collections.Counter()


    def fix_text(t):
        if not t:
            return t
        def dehy(m):
            a, b = m.group(1), m.group(2)
            spaced = " " in m.group(0) or "\u00ad" in m.group(0)
            if isword(a + b) and ((spaced and not (isword(a) and isword(b))) or (not isword(a) and not isword(b))):
                fixes["hyph"] += 1; log.write(f"HYPH\t{a}-{b} -> {a + b}\n"); return a + b
            return m.group(0)
        t = re.sub(r"([^\W\d_]{2,})[-­] ?([a-zà-ÿ]{2,})", dehy, t)
        def lig(m):
            a, b = m.group(1), m.group(2)
            for ins in ("ll", "ff", "fi", "fl", "ffi", "ffl", "l", "f"):
                j = (a + ins + b).lower()
                fj = freq.get(j, 0) + 1000 * vocab[j]
                common_parts = max(freq.get(a.lower(), 0), freq.get(b.lower(), 0) if len(b) > 2 else 0)
                if isword(a + ins + b) and fj > 5 * common_parts and (not isword(a) or freq.get(a.lower(), 0) < 1000) \
                        and (not isword(b) or len(b) <= 2 or freq.get(b.lower(), 0) < 1000):
                    fixes["lig"] += 1; log.write(f"LIG\t{a} {b} -> {a + ins + b}\n"); return a + ins + b
            return m.group(0)
        t = re.sub(r"\b([^\W\d_]{1,12}) ([a-zà-ÿ]{1,12})\b", lig, t)
        return t


    TITLES = [re.split(r"[:(]", v)[0].strip() for v in re.findall(r"<dc:title[^>]*>([^<]+)</dc:title>", opf)]
    HEADRX = [re.compile(r"(?<![\w])\d{1,4}\s+" + re.escape(t.upper()) + r"(?=\s)") for t in TITLES if len(t) >= 6]
    HEADRX.append(re.compile(r"(?<![\w])\d{1,4}\s+NOTES(?=\s+[A-Z])"))


    def strip_heads(t):
        if not t:
            return t
        for rx in HEADRX:
            t2 = rx.sub(" ", t)
            if t2 != t:
                fixes["head"] += 1; log.write(f"HEAD\t{rx.pattern[:40]}\n"); t = re.sub(r"  +", " ", t2)
        return t


    for n, root in trees.items():
        for el in root.iter():
            if not isinstance(el.tag, str) or el.tag.replace(XH, "").lower() in ("pre", "code", "script", "style"):
                continue
            el.text = strip_heads(fix_text(el.text))
            if el.getparent() is not None and el.getparent().tag.replace(XH, "").lower() not in ("pre", "code"):
                el.tail = strip_heads(fix_text(el.tail))
        files[n] = etree.tostring(root, xml_declaration=True, encoding="utf-8")

    files.pop("mimetype", None)
    zo = zipfile.ZipFile(dst, "w")
    zo.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
    for n, d in files.items():
        zo.writestr(n, d, compress_type=zipfile.ZIP_DEFLATED)
    zo.close()
    log.close()
    return {"dropped": dropped, "merged": merged, "hyph": fixes['hyph'], "lig": fixes['lig'], "head": fixes['head']}



def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit repair", description="Repair EPUB text damaged by bad PDF conversions.")
    ap.add_argument("src"); ap.add_argument("dst"); ap.add_argument("--dict", default=None); ap.add_argument("--lang", default="en")
    ap.add_argument("--log", default="/dev/null")
    a = ap.parse_args(argv)
    from ..util.dicts import dict_dir
    print(" ".join(f"{k}={v}" for k, v in reflow(a.src, a.dst, a.dict or dict_dir(), a.lang, a.log).items()))
