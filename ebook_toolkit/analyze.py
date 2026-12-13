"""Linguistic QA of EPUBs: find text that does not read as real sentences.

usage: analyze.py LIBRARY DICTDIR OUTDIR
LIBRARY is a Calibre library folder (Author/Title (id)/*.epub).
Writes OUTDIR/<bookid>.txt (flagged passages) and OUTDIR/summary.json (metrics per book).
"""
import sys, os, re, glob, json, zipfile, html, collections, random, unicodedata, urllib.parse
from concurrent.futures import ProcessPoolExecutor

# dictionary folder (word-frequency lists): $EBOOK_TOOLKIT_DICT or ../dict; overridden by the CLI
D = os.environ.get("EBOOK_TOOLKIT_DICT", os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "dict"))

STOP = {
    "en": "the and of to in that is was he for it with as his on be at by i this had not are but from or have",
    "fr": "le la les de des et est un une que qui dans en du pour pas au sur il elle ne se plus par",
    "de": "der die das und ist nicht ein eine ich sie er zu den mit von sich es auf dem des wir",
    "it": "il di che la per non una sono del della con gli le nel questo anche",
}
STOP = {k: set(v.split()) for k, v in STOP.items()}
WORD = re.compile(r"[^\W\d_]+(?:['’][^\W\d_]+)?", re.U)
TERM = re.compile(r"[.!?:;…»\"”’)\]*]\s*$")


def load_dicts():
    dic = {}
    for lang in ("en", "fr", "de", "it"):
        s = set()
        with open(f"{D}/{lang}.txt", encoding="utf-8", errors="ignore") as f:
            for line in f:
                w, _, c = line.rstrip().rpartition(" ")
                if c.isdigit() and int(c) >= 3:
                    s.add(unicodedata.normalize("NFC", w.lower()))
        dic[lang] = s
    if os.path.exists("/usr/share/dict/words"):
        dic["en"] |= {w.strip().lower() for w in open("/usr/share/dict/words")}
    return dic


DIC = None


def spine_text(path):
    z = zipfile.ZipFile(path)
    names = z.namelist()
    opf = next((n for n in names if n.endswith(".opf")), None)
    order = []
    if opf:
        o = z.read(opf).decode("utf-8", "ignore")
        base = os.path.dirname(opf)
        items = dict(re.findall(r'<(?:\w+:)?item\b[^>]*?\bid="([^"]+)"[^>]*?href="([^"]+)"', o))
        items.update({i: h for h, i in re.findall(r'<(?:\w+:)?item\b[^>]*?href="([^"]+)"[^>]*?\bid="([^"]+)"', o)})
        for idref in re.findall(r'<(?:\w+:)?itemref\b[^>]*idref="([^"]+)"', o):
            h = items.get(idref)
            if h:
                p = os.path.normpath(os.path.join(base, urllib.parse.unquote(html.unescape(h).split("#")[0]))).replace("\\", "/")
                if p in names and p not in order:
                    order.append(p)
    if not order:
        order = sorted(n for n in names if re.search(r"\.(x?html?|xml)$", n) and "META-INF" not in n and not n.endswith(".opf"))
    blocks = []
    for n in order:
        t = z.read(n).decode("utf-8", "ignore")
        t = re.sub(r"(?is)<(script|style|head)\b.*?</\1>", " ", t)
        t = re.sub(r"(?is)<br\s*/?>", " ", t)
        # mark block boundaries, keep the tag name of the opening block
        t = re.sub(r"(?is)<(p|h[1-6]|li|blockquote|div|td|tr|section|dd|dt|pre)\b[^>]*>", lambda m: "\x01" + m.group(1).lower() + "\x02", t)
        t = re.sub(r"(?is)</(p|h[1-6]|li|blockquote|div|td|tr|section|dd|dt|pre)\s*>", "\x01", t)
        t = html.unescape(re.sub(r"<[^>]+>", "", t))
        for seg in t.split("\x01"):
            tag, _, txt = seg.partition("\x02") if "\x02" in seg else ("div", "", seg)
            txt = re.sub(r"\s+", " ", txt).strip()
            if txt:
                blocks.append((tag if tag in ("p", "li", "blockquote", "div", "td", "pre", "dd", "dt", "tr", "section") else ("h" if tag.startswith("h") else "div"), txt, n))
    return blocks


def detect_lang(text):
    toks = re.findall(r"[a-zàâäéèêëîïôöùûüç]+", text.lower()[:400000])
    c = collections.Counter(toks)
    sc = {l: sum(c[w] for w in s) for l, s in STOP.items()}
    return max(sc, key=sc.get), sc


def known(w, dic, bookvoc):
    lw = w.lower().replace("’", "'")
    if lw in dic or bookvoc[lw] >= 3:
        return True
    if "'" in lw:
        parts = lw.split("'")
        return all((p in dic or len(p) <= 2) for p in parts if p)
    return False


def analyse(path):
    global DIC
    if DIC is None:
        DIC = load_dicts()
    try:
        blocks = spine_text(path)
    except Exception as e:
        return path, {"error": str(e)[:200]}, ""
    body = [b for b in blocks if b[0] != "h" and b[0] != "pre"]
    alltext = " ".join(b[1] for b in body)
    if len(alltext) < 2000:
        return path, {"tiny": True, "chars": len(alltext)}, ""
    lang, _ = detect_lang(alltext)
    dic = DIC[lang]
    bookvoc = collections.Counter(w.lower() for w in WORD.findall(alltext))
    flags = collections.Counter()
    samples = collections.defaultdict(list)
    n_tok = n_unk = 0
    unk_words = collections.Counter()

    def add(kind, txt, ctx=""):
        flags[kind] += 1
        samples[kind].append((txt[:400], ctx))

    paras = [b[1] for b in body]
    for i, p in enumerate(paras):
        words = WORD.findall(p)
        lower = [w for w in words if len(w) >= 3 and w[0].islower()]
        unk = [w for w in lower if not known(w, dic, bookvoc)]
        n_tok += len(lower); n_unk += len(unk)
        unk_words.update(w.lower() for w in unk)
        for w in unk:
            if len(w) >= 3 and any(c + w.lower() in dic and len(c + w) >= 5 for c in "abcdefghijklmnopqrstuvwxyzéèàçô"):
                if words and w == words[0]:
                    add("missing_initial", w, p[:150])
        # garbage paragraph: many unknown words or symbol soup
        sym = len(re.findall(r"[~^|{}<>@#\\§¤°]|[a-z][A-Z][a-z]|\b[a-zA-Z]\d|\d[a-zA-Z]{2,}", p))
        if (len(lower) >= 6 and len(unk) / len(lower) > 0.2) or (len(p) > 30 and sym / max(1, len(p.split())) > 0.25):
            add("garbled", p)
        # letter-spaced text "T H E  L I T T L E"
        if re.search(r"(?:\b\w ){5,}\w\b", p) and not re.search(r"\d \d \d", p):
            add("spaced", p)
        # broken hyphenation "exam- ple" where join is a word
        for a, b in re.findall(r"([^\W\d_]{2,})- ([a-zà-ÿ]{2,})", p):
            if known(a + b, dic, bookvoc) and not known(b, dic, bookvoc):
                add("hyphen_split", f"{a}- {b}", p[:200])
        # glued words (unknown token that splits into two known words)
        for w in unk:
            if len(w) >= 8:
                for k in range(3, len(w) - 2):
                    if w[:k].lower() in dic and w[k:].lower() in dic and len(w[k:]) >= 3:
                        add("glued", w, p[:200])
                        break
        # sentence broken across paragraphs (ignore indexes, glossaries, lists)
        INDEXY = re.compile(r"(\d+[–-]?\d*|[ivxlc]+|see also [^,]+|See [^,]+)\s*$|^\S+(\s\S+){0,6}$")
        if i + 1 < len(paras) and len(p) > 20 and not TERM.search(p) and re.match(r"[a-zà-ÿ]", paras[i + 1]) \
                and not p.endswith((",", "-", "—", "–")):
            nx = paras[i + 1]
            if INDEXY.search(p) or re.search(r",\s*\d+[–-]?\d*\s*$", nx) or len(nx.split()) <= 3:
                add("para_break_list", p[-80:] + " ¶ " + nx[:80])
            else:
                add("para_break", p[-120:] + " ¶ " + nx[:120])
        # lost ligatures / letters inside words: "bil s" -> "bills", "dif erent" -> "different"
        toks = re.findall(r"[^\W\d_]+|\S", p)
        for a_, b_ in zip(toks, toks[1:] + [""]):
            if not a_[:1].isalpha() or known(a_, dic, bookvoc) or len(a_) < 2:
                continue
            bb = b_ if b_[:1].isalpha() else ""
            for ins in ("l", "ll", "f", "ff", "fi", "fl", "ffi", "t", "tt"):
                cand = (a_ + ins + bb).lower()
                if len(cand) >= 4 and cand in dic and (not bb or not known(bb, dic, bookvoc) or len(bb) <= 2):
                    add("lig_loss", f"{a_} {bb} -> {cand}", p[:160])
                    break
        # very long paragraph (merged paragraphs)
        if len(p) > 6000:
            add("huge_para", p[:300])
    # repeated phrases inside body text (running heads glued into prose)
    grams = collections.Counter()
    for p in paras:
        ws = p.split()
        for k in range(len(ws) - 3):
            g = " ".join(ws[k:k + 4])
            if re.search(r"[A-Z]{3,}", g) or re.match(r"^\d+ [A-Z]", g):
                grams[g] += 1
    for g, c in grams.most_common(5):
        if c >= 12 and sum(1 for p in paras if p.strip() == g) < c * 0.5:
            add("repeated_head", f"{c}x {g}")
    m = dict(lang=lang, paras=len(paras), words=len(alltext.split()), unk_rate=round(n_unk / max(1, n_tok), 4),
             **{k: v for k, v in flags.items()},
             top_unknown=[w for w, _ in unk_words.most_common(25)])
    rep = [f"== {path}", json.dumps(m, ensure_ascii=False)]
    for k, v in samples.items():
        rep.append(f"--- {k} ({flags[k]})")
        if len(v) > 30:
            step = len(v) / 30
            v = [v[int(i * step)] for i in range(30)]
        for t, ctx in v:
            rep.append(f"  • {t}" + (f"   [ctx: {ctx}]" if ctx else ""))
    # random sample paragraphs for human reading
    rnd = random.Random(hash(path) & 0xffff)
    longp = [p for p in paras if len(p) > 200]
    rep.append("--- random_sample")
    for p in rnd.sample(longp, min(3, len(longp))):
        rep.append("  • " + p[:700])
    return path, m, "\n".join(rep)


if __name__ == "__main__":
    L, D, OUT = sys.argv[1], sys.argv[2], sys.argv[3]
    os.makedirs(OUT, exist_ok=True)
    files = sorted(glob.glob(f"{L}/*/*/*.epub"))
    summary = {}
    with ProcessPoolExecutor(6) as ex:
        for path, m, rep in ex.map(analyse, files, chunksize=4):
            bid = re.search(r"\((\d+)\)/[^/]+$", path)
            bid = bid.group(1) if bid else re.sub(r"\W", "_", path[-40:])
            summary[bid] = dict(path=path, **m)
            if rep:
                open(f"{OUT}/{bid}.txt", "w").write(rep)
    json.dump(summary, open(f"{OUT}/summary.json", "w"), ensure_ascii=False, indent=0)
    print(len(summary))
