"""Rebuild any EPUB into a strictly valid EPUB 3 without changing its text.

usage: rebuild.py in.epub out.epub [META_JSON]
META_JSON (optional, e.g. exported from Calibre):
  {"title":..., "authors":[...], "language":"fr", "uuid":..., "cover": "/path/cover.jpg" or null}
Without it, title/authors/language are read from the source OPF.
"""
import datetime
import html
import html.entities
import io
import json
import os
import posixpath
import re
import urllib.parse
import uuid
import zipfile

import html5lib
import pymupdf
import tinycss2
from lxml import etree
from PIL import Image

_ENT = html.entities.name2codepoint

def valid_selector(sel):
    """Conservative CSS selector grammar check (EPUBCheck rejects invalid rules)."""
    if not sel or not re.fullmatch(r"[\w\s.#:,>+~*()\[\]=\"'|^$-]+", sel) or re.search(r"[{};]", sel):
        return False
    for part in sel.split(","):
        p = re.sub(r"\s*([>+~])\s*", r"\1", part.strip())
        if not p or p[0] in ">+~" or p[-1] in ">+~" or re.search(r"[>+~]{2,}", p):
            return False
        if p.count("[") != p.count("]") or p.count("(") != p.count(")"):
            return False
        if re.search(r"(^|[\s>+~])[.#]($|[\s>+~.#:])|::?$|::?[\s>+~]", p):
            return False
    return True

def rebuild(SRC, DST, META=None):
    """Rebuild SRC into a strictly valid EPUB 3 at DST; returns stats."""
    META = dict(META or {})
    XHTML = "http://www.w3.org/1999/xhtml"
    EPUBNS = "http://www.idpf.org/2007/ops"

    z = zipfile.ZipFile(SRC)
    names = [n for n in z.namelist() if not n.endswith("/")]
    data = {n: z.read(n) for n in names}

    # ---------- locate OPF, spine, TOC
    cont = data.get("META-INF/container.xml", b"").decode("utf-8", "ignore")
    m = re.search(r'full-path="([^"]+)"', cont)
    opf_path = m.group(1) if m and m.group(1) in data else next(n for n in names if n.lower().endswith(".opf"))
    base = posixpath.dirname(opf_path)
    opf = data[opf_path].decode("utf-8", "ignore")
    if not META.get("title"):
        _t = re.search(r"<dc:title[^>]*>(.*?)</dc:title>", opf, re.S)
        META["title"] = html.unescape(re.sub(r"<[^>]+>", "", _t.group(1))).strip() if _t else os.path.splitext(os.path.basename(SRC))[0]
    if not META.get("authors"):
        META["authors"] = [html.unescape(re.sub(r"<[^>]+>", "", a)).strip() for a in re.findall(r"<dc:creator[^>]*>(.*?)</dc:creator>", opf, re.S)] or ["Unknown"]
    if not META.get("language"):
        _l = re.search(r"<dc:language[^>]*>([^<]+)</dc:language>", opf)
        META["language"] = (_l.group(1).strip().split("-")[0] if _l else "en")


    def resolve(frm_dir, href):
        href = html.unescape(href).strip()
        path, _, frag = href.partition("#")
        path = urllib.parse.unquote(path)
        if not path:
            return None, frag
        p = posixpath.normpath(posixpath.join(frm_dir, path)) if frm_dir else posixpath.normpath(path)
        return p, frag


    manifest = {}
    for it in re.findall(r"<(?:\w+:)?item\b[^>]*>", opf):
        a = dict(re.findall(r'([\w:-]+)="([^"]*)"', it))
        if "href" in a and "id" in a:
            p, _ = resolve(base, a["href"])
            manifest[a["id"]] = (p, a.get("media-type", ""), a.get("properties", ""))
    spine = []
    for idref in re.findall(r'<(?:\w+:)?itemref\b[^>]*idref="([^"]+)"', opf):
        if idref in manifest and manifest[idref][0] in data and manifest[idref][0] not in spine:
            spine.append(manifest[idref][0])
    if not spine:
        spine = sorted(n for n in names if re.search(r"\.x?html?$", n, re.I))

    ENCRYPTED = set()
    if "META-INF/encryption.xml" in data:
        for u in re.findall(r'URI="([^"]+)"', data["META-INF/encryption.xml"].decode("utf-8", "ignore")):
            ENCRYPTED.add(posixpath.normpath(urllib.parse.unquote(u)))

    # ---------- new names
    renames = {}
    counter = {"x": 0, "i": 0, "c": 0, "f": 0}


    def newname(old, kind, ext):
        counter[kind] += 1
        folder = {"x": "text", "i": "images", "c": "styles", "f": "fonts"}[kind]
        renames[old] = f"{folder}/{kind}{counter[kind]:04d}{ext}"
        return renames[old]


    for p in spine:
        newname(p, "x", ".xhtml")

    # ---------- images: verify / re-encode
    images = {}  # old path -> (new path, media type, bytes)


    def take_image(old):
        if old in images:
            return images[old][0]
        raw = data.get(old)
        if raw is None or old in ENCRYPTED:
            return None
        ext = None
        if raw[:3] == b"\xff\xd8\xff":
            ext, mt = ".jpg", "image/jpeg"
        elif raw[:4] == b"\x89PNG":
            ext, mt = ".png", "image/png"
        elif raw[:4] == b"GIF8":
            ext, mt = ".gif", "image/gif"
        elif b"<svg" in raw[:2000]:
            try:
                sd = pymupdf.open(stream=raw, filetype="svg")
                pg = sd[0]
                zoom = max(1.0, 1200 / max(pg.rect.width, pg.rect.height, 1))
                raw = pg.get_pixmap(matrix=pymupdf.Matrix(zoom, zoom), alpha=False).tobytes("png")
                ext, mt = ".png", "image/png"
            except Exception:
                return None
        try:
            if ext in (".jpg", ".png", ".gif"):
                im = Image.open(io.BytesIO(raw)); im.load()  # must decode completely
            elif ext is None:
                im = Image.open(io.BytesIO(raw)); im.load()
                buf = io.BytesIO(); im.convert("RGB" if im.mode not in ("L", "RGB") else im.mode).save(buf, "PNG")
                raw, ext, mt = buf.getvalue(), ".png", "image/png"
        except Exception:
            return None  # undecodable image: dropped (an empty/broken image is worse for readers)
        nn = newname(old, "i", ext)
        images[old] = (nn, mt, raw)
        return nn


    fonts = {}


    def take_font(old):
        if old in fonts:
            return fonts[old][0]
        raw = data.get(old)
        if raw is None or old in ENCRYPTED:
            return None
        ext = os.path.splitext(old)[1].lower()
        mt = {".ttf": "font/ttf", ".otf": "font/otf", ".woff": "font/woff", ".woff2": "font/woff2"}.get(ext)
        if not mt:
            return None
        nn = newname(old, "f", ext)
        fonts[old] = (nn, mt, raw)
        return nn


    # ---------- CSS sanitiser
    css_out = {}


    def clean_css(text, frm_dir, new_dir):
        rules = tinycss2.parse_stylesheet(text, skip_comments=True, skip_whitespace=True)
        out = []
        for r in rules:
            if r.type == "error":
                continue
            if r.type == "at-rule":
                kw = r.lower_at_keyword
                if kw == "font-face" and r.content:
                    decls = tinycss2.parse_declaration_list(r.content, skip_comments=True, skip_whitespace=True)
                    good = []
                    for d in decls:
                        if d.type != "declaration":
                            continue
                        val = tinycss2.serialize(d.value).strip()
                        if d.lower_name == "src":
                            urls = re.findall(r"url\(\s*['\"]?([^'\")]+)['\"]?\s*\)", val)
                            new = []
                            for u in urls:
                                p, _ = resolve(frm_dir, u)
                                nn = take_font(p) if p else None
                                if nn:
                                    new.append(f'url("{posixpath.relpath(nn, new_dir)}")')
                            if not new:
                                good = None; break
                            val = ", ".join(new)
                        good.append(f"{d.name}: {val}")
                    if good:
                        out.append("@font-face { " + "; ".join(good) + " }")
                elif kw == "media" and r.content is not None:
                    inner = clean_css(tinycss2.serialize(r.content), frm_dir, new_dir)
                    if inner.strip():
                        out.append("@media " + tinycss2.serialize(r.prelude).strip() + " { " + inner + " }")
                continue  # drop @import, @page, @namespace, unknown at-rules
            sel = re.sub(r"\s+", " ", tinycss2.serialize(r.prelude)).strip()
            if not valid_selector(sel):
                continue
            decls = tinycss2.parse_declaration_list(r.content, skip_comments=True, skip_whitespace=True)
            good = []
            for d in decls:
                if d.type != "declaration" or not re.fullmatch(r"-?[a-z][a-z0-9-]*", d.lower_name):
                    continue
                if d.lower_name in ("direction", "unicode-bidi") or d.lower_name.startswith(("-webkit-", "-moz-", "-ms-", "-o-", "-epub-", "-adobe-", "-kobo")):
                    continue
                val = tinycss2.serialize(d.value).strip()
                if not val or re.search(r"[{};\n\r<>=]|expression\(", re.sub(r"url\([^)]*\)", "", val)):
                    continue
                if "url(" in val:
                    def fix(mm):
                        p, _ = resolve(frm_dir, mm.group(1))
                        nn = take_image(p) if p else None
                        return f'url("{posixpath.relpath(nn, new_dir)}")' if nn else "none"
                    val = re.sub(r"url\(\s*['\"]?([^'\")]+)['\"]?\s*\)", fix, val)
                good.append(f"{d.lower_name}: {val}" + (" !important" if d.important else ""))
            if good:
                out.append(sel + " { " + "; ".join(good) + " }")
        return "\n".join(out)


    def take_css(old):
        if old in css_out:
            return css_out[old][0]
        raw = data.get(old)
        if raw is None:
            return None
        nn = newname(old, "c", ".css")
        css_out[old] = (nn, None)
        txt = raw.decode("utf-8", "ignore")
        css_out[old] = (nn, clean_css(txt, posixpath.dirname(old), posixpath.dirname(nn)))
        return nn


    # ---------- XHTML sanitiser
    INLINE = {"a", "abbr", "b", "bdi", "bdo", "br", "cite", "code", "dfn", "em", "i", "img", "kbd", "mark", "q", "s", "samp",
              "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr", "ruby", "rt", "rp", "del", "ins"}
    BLOCK = {"address", "article", "aside", "blockquote", "div", "dl", "dt", "dd", "figure", "figcaption", "footer", "h1", "h2",
             "h3", "h4", "h5", "h6", "header", "hr", "li", "nav", "ol", "p", "pre", "section", "table", "caption", "colgroup",
             "col", "thead", "tbody", "tfoot", "tr", "td", "th", "ul", "main"}
    RENAME = {"center": "div", "font": "span", "big": "span", "tt": "code", "strike": "s", "blink": "span", "acronym": "abbr",
              "listing": "pre", "xmp": "pre", "plaintext": "pre", "dir": "ul", "menu": "ul", "image": "img", "nobr": "span",
              "marquee": "div", "frame": None, "frameset": None, "iframe": None, "object": None, "embed": None,
              "script": None, "style": None, "link": None, "meta": None, "form": "div", "input": None, "button": "span",
              "select": None, "textarea": None, "label": "span", "fieldset": "div", "legend": "div", "basefont": None,
              "noscript": "div", "audio": None, "video": None, "source": None, "canvas": None, "map": None, "area": None,
              "math": None, "body": "div", "html": "div", "head": None, "title": None, "article": "div",
              "header": "div", "footer": "div", "main": "div", "aside": "div", "address": "div", "figure": "div",
              "figcaption": "div", "nav": "div", "section": "div", "hgroup": "div", "summary": "div", "details": "div",
              "picture": "span", "template": None, "dialog": "div", "time": "span", "data": "span", "output": "span"}
    ATTR_OK = {"*": {"id", "class", "title", "lang", "dir"},
               "a": {"href"}, "img": {"src", "alt", "width", "height"}, "td": {"colspan", "rowspan"},
               "th": {"colspan", "rowspan"}, "ol": {"start", "reversed"}, "li": {"value"}, "col": {"span"},
               "colgroup": {"span"}, "q": {"cite"}, "blockquote": {"cite"}, "del": {"cite"}, "ins": {"cite"}}
    LANGRX = re.compile(r"^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$")


    def tag(el):
        return el.tag.split("}")[-1].lower() if el is not None and isinstance(el.tag, str) else None


    def unwrap(el):
        parent = el.getparent()
        idx = parent.index(el)
        prev = el.getprevious()
        if el.text:
            if prev is not None:
                prev.tail = (prev.tail or "") + el.text
            else:
                parent.text = (parent.text or "") + el.text
        children = list(el)
        for i, c in enumerate(children):
            parent.insert(idx + i, c)
        last = children[-1] if children else el.getprevious()
        if el.tail:
            if children:
                children[-1].tail = (children[-1].tail or "") + el.tail
            elif last is not None:
                last.tail = (last.tail or "") + el.tail
            else:
                parent.text = (parent.text or "") + el.tail
        parent.remove(el)


    def drop_keep_tail(el):
        parent = el.getparent()
        prev = el.getprevious()
        if el.tail:
            if prev is not None:
                prev.tail = (prev.tail or "") + el.tail
            else:
                parent.text = (parent.text or "") + el.tail
        parent.remove(el)


    docs = {}  # old path -> lxml body element (cleaned), title
    for p in spine:
        raw = data[p]
        txt = raw.decode("utf-8", "ignore")
        head_title = re.search(r"(?is)<title[^>]*>(.*?)</title>", txt)
        body = None
        txt = re.sub(r"&([A-Za-z][A-Za-z0-9]*);", lambda m: m.group(0) if m.group(1) in ("amp", "lt", "gt", "quot", "apos")
                     else (f"&#{_ENT[m.group(1)]};" if m.group(1) in _ENT else m.group(0)), txt)
        txt = re.sub(r"(?is)<!DOCTYPE[^>]*>", "", txt)
        try:
            xr = etree.fromstring(txt.encode("utf-8"), etree.XMLParser(huge_tree=True, resolve_entities=False, no_network=True))
            for e in xr.iter():
                if isinstance(e.tag, str):
                    e.tag = e.tag.split("}")[-1].lower()
            etree.cleanup_namespaces(xr)
            body = xr.find(".//body")
        except Exception:
            body = None
        if body is None:
            t2 = re.sub(r"(?is)<(script|style|title|textarea)\b([^>]*)/>", r"<\1\2></\1>", txt)
            t2 = re.sub(r"(?is)<(a|div|span|p|i|b|em|strong|td|th|li|section)\b([^>]*)/>", r"<\1\2></\1>", t2)
            parsed = html5lib.parse(t2, treebuilder="lxml", namespaceHTMLElements=False)
            body = parsed.find(".//body")  # the HTML5 parser always creates a <body>
        # page-level CSS links
        links = re.findall(r'(?is)<link[^>]+rel=["\']?stylesheet[^>]*>', txt)
        hrefs = [re.search(r'href=["\']([^"\']+)', l).group(1) for l in links if re.search(r'href=["\']([^"\']+)', l)]
        docs[p] = {"body": body, "title": html.unescape(re.sub(r"<[^>]+>", "", head_title.group(1))).strip() if head_title else "",
                   "css": [resolve(posixpath.dirname(p), h)[0] for h in hrefs],
                   "inline_css": "\n".join(re.findall(r"(?is)<style[^>]*>(.*?)</style>", txt))}

    for p, d in docs.items():
        body = d["body"]
        # svg wrappers holding a single <image>: turn into <img>
        for svg in list(body.iter()):
            if tag(svg) == "svg":
                imgs = [e for e in svg.iter() if tag(e) == "image"]
                href = None
                if imgs:
                    for k, v in imgs[0].attrib.items():
                        if k.endswith("href"):
                            href = v
                if href:
                    new = etree.Element("img"); new.set("src", href); new.set("alt", "")
                    new.tail = svg.tail
                    svg.getparent().replace(svg, new) if svg.getparent() is not None else None
                elif svg.getparent() is not None:
                    words = " ".join("".join(svg.itertext()).split())
                    if words:  # keep text drawn in the SVG (labels, captions)
                        sp = etree.Element("span"); sp.text = words; sp.tail = svg.tail
                        svg.getparent().replace(svg, sp)
                    else:
                        drop_keep_tail(svg)
        for el in list(body.iter()):
            if not isinstance(el.tag, str):  # comments / PIs
                if el.getparent() is not None:
                    drop_keep_tail(el)
                continue
            t = tag(el)
            if el is body:
                continue
            if t in RENAME:
                r = RENAME[t]
                if r is None:
                    if t in ("script", "style", "head", "title", "meta", "link", "template"):
                        drop_keep_tail(el)
                    else:
                        unwrap(el)
                    continue
                el.tag = r
            elif t not in INLINE and t not in BLOCK:
                unwrap(el); continue
        # attributes
        for el in body.iter():  # only elements are left: comments/PIs were dropped above
            t = tag(el)
            ok = ATTR_OK["*"] | ATTR_OK.get(t, set())
            el.get("style")
            for k in list(el.attrib):
                kk = k.split("}")[-1]
                v = el.attrib[k]
                if k == "{http://www.w3.org/XML/1998/namespace}lang":
                    kk = "lang"
                if kk not in ok:
                    del el.attrib[k]; continue
                if kk != k:
                    del el.attrib[k]; el.set(kk, v)
            if t in ("td", "th") and el.get("colspan") and not el.get("colspan").isdigit():
                del el.attrib["colspan"]
            if t in ("td", "th") and el.get("rowspan") and not el.get("rowspan").isdigit():
                del el.attrib["rowspan"]
            for a in ("width", "height"):
                if el.get(a) and not re.fullmatch(r"\d+", el.get(a)):
                    del el.attrib[a]
            if el.get("lang") and not LANGRX.match(el.get("lang")):
                del el.attrib["lang"]
            if el.get("dir") and el.get("dir") not in ("ltr", "rtl", "auto"):
                del el.attrib["dir"]
            if el.get("start") and not re.fullmatch(r"-?\d+", el.get("start")):
                del el.attrib["start"]
            if el.get("value") is not None and (not re.fullmatch(r"-?\d+", el.get("value")) or t != "li"):
                del el.attrib["value"]
            if el.get("class"):
                el.set("class", " ".join(c for c in re.split(r"\s+", el.get("class")) if re.fullmatch(r"[A-Za-z_][\w-]*", c)) or "x")
            if t == "img" and el.get("alt") is None:
                el.set("alt", "")
            if "reversed" in el.attrib:
                el.set("reversed", "reversed")

    # ---------- ids (valid NCName, unique per file) and link targets
    idmap = {}  # (oldpath, oldid) -> newid
    for p, d in docs.items():
        seen = set()
        for el in d["body"].iter():
            for attr in ("id",):
                v = el.get(attr)
                if v is None:
                    continue
                nid = re.sub(r"[^\w.-]", "_", v)
                if not re.match(r"[A-Za-z_]", nid):
                    nid = "id_" + nid
                base_id = nid; k = 2
                while nid in seen:
                    nid = f"{base_id}_{k}"; k += 1
                seen.add(nid)
                idmap.setdefault((p, v), nid)
                el.set("id", nid)
        # also legacy <a name="..."> targets
        d["ids"] = seen

    for p, d in docs.items():
        pdir = posixpath.dirname(p)
        for el in list(d["body"].iter()):
            t = tag(el)
            if t == "a" and el.get("href") is not None:
                href = el.get("href").strip()
                if re.match(r"^(https?|mailto|ftp):", href, re.I):
                    href2 = re.sub(r"\s+", "", href).replace("\\", "/")
                    href2 = urllib.parse.quote(href2, safe=":/?#[]@!$&'()*+,;=%~-._")
                    href2 = re.sub(r"%(?![0-9A-Fa-f]{2})", "%25", href2)
                    try:
                        u = urllib.parse.urlsplit(href2)
                        if not u.netloc and not href2.lower().startswith("mailto:"):
                            raise ValueError
                        host = u.hostname or ""
                        if href2.lower().startswith(("http", "ftp")) and not re.fullmatch(r"[A-Za-z0-9.-]+", host):
                            raise ValueError
                        el.set("href", urllib.parse.quote(href2, safe=":/?#[]@!$&'()*+,;=%~-._"))
                    except Exception:
                        del el.attrib["href"]
                    continue
                if href.startswith("#"):
                    tp, frag = p, href[1:]
                else:
                    tp, frag = resolve(pdir, href)
                if tp not in docs:
                    del el.attrib["href"]; continue
                frag = urllib.parse.unquote(frag)
                nf = idmap.get((tp, frag)) if frag else None
                target = renames[tp]
                rel = posixpath.relpath(target, posixpath.dirname(renames[p]))
                el.set("href", rel + (f"#{nf}" if nf else ""))
            elif t == "img":
                src = el.get("src", "")
                ip, _ = resolve(pdir, src) if not re.match(r"^\w+:", src) else (None, None)
                nn = take_image(ip) if ip else None
                if nn:
                    el.set("src", posixpath.relpath(nn, posixpath.dirname(renames[p])))
                else:
                    drop_keep_tail(el)
        # nested links: unwrap inner <a>
        for a in list(d["body"].iter("a")):
            anc = a.getparent()
            while anc is not None and anc is not d["body"]:
                if tag(anc) == "a":
                    unwrap(a); break
                anc = anc.getparent()

    # ---------- structural validity fixes
    INLINE | {"br"}
    LISTS = {"ul", "ol"}


    def wrap_loose_text(el, row_tag):
        """Move text sitting directly inside a table section into its own row/cell instead of losing it."""
        changed = False
        if el.text and el.text.strip():
            tr = etree.Element("tr"); td = etree.SubElement(tr, "td"); td.text = el.text.strip(); el.text = None
            el.insert(0, tr); changed = True
        for c in list(el):
            if c.tail and c.tail.strip():
                tr = etree.Element("tr"); td = etree.SubElement(tr, "td"); td.text = c.tail.strip(); c.tail = None
                el.insert(el.index(c) + 1, tr); changed = True
        return changed


    def fix_table(el):
        """Make a table valid HTML: known children only, loose content kept in rows, sections in the required order."""
        changed = wrap_loose_text(el, "tr")
        for c in list(el):
            if isinstance(c.tag, str) and tag(c) not in ("caption", "colgroup", "thead", "tbody", "tfoot", "tr"):
                tr = etree.Element("tr"); td = etree.SubElement(tr, "td"); el.replace(c, tr); td.append(c); changed = True
        kids = [c for c in el if isinstance(c.tag, str)]
        if not any(tag(c) in ("tr", "tbody", "thead", "tfoot") for c in kids):
            el.tag = "div"
            return True
        caption = [c for c in kids if tag(c) == "caption"]
        cols = [c for c in kids if tag(c) == "colgroup"]
        heads = [c for c in kids if tag(c) == "thead"]
        feet = [c for c in kids if tag(c) == "tfoot"]
        for extra in caption[1:]:
            extra.tag = "tbody"
            inner = etree.Element("tr"); td = etree.SubElement(inner, "td")
            td.text, extra.text = extra.text, None
            for g in list(extra):
                td.append(g)
            extra.append(inner)
        for extra in heads[1:] + feet[1:]:
            extra.tag = "tbody"
        body_parts = [c for c in kids if tag(c) in ("tbody", "tr") or c in heads[1:] + feet[1:] + caption[1:]]
        if any(tag(c) == "tbody" for c in body_parts) and any(tag(c) == "tr" for c in body_parts):
            grouped, run = [], None
            for c in body_parts:
                if tag(c) == "tr":
                    if run is None:
                        run = etree.Element("tbody"); grouped.append(run)
                    run.append(c)
                else:
                    run = None; grouped.append(c)
            body_parts = grouped
        order = caption[:1] + cols + heads[:1] + body_parts + feet[:1]
        if [id(c) for c in order] != [id(c) for c in el if isinstance(c.tag, str)]:
            for c in list(el):
                if isinstance(c.tag, str):
                    el.remove(c)
            for c in order:
                el.append(c)
            changed = True
        return changed

    def fix_structure(body):
        changed = True
        rounds = 0
        while changed and rounds < 8:
            changed = False; rounds += 1
            for el in list(body.iter()):
                if el.getparent() is None and el is not body:
                    continue  # detached earlier in this round
                t = tag(el)
                kids = [c for c in el if isinstance(c.tag, str)]
                kidtags = {tag(c) for c in kids}
                # an empty block inside phrasing content is only a line break: keep the parent inline
                if (t in INLINE or t in ("p", "h1", "h2", "h3", "h4", "h5", "h6", "dt")) and kidtags & BLOCK:
                    emptied = False
                    for c in kids:
                        if tag(c) in BLOCK and tag(c) != "br" and not len(c) and not (c.text or "").strip():
                            br = etree.Element("br"); br.tail = c.tail; el.replace(c, br); emptied = True
                    if emptied:
                        changed = True; continue
                # inline element containing block content -> make it a div (a may stay transparent only in flow parents)
                if t in INLINE - {"a", "img", "br"} and kidtags & BLOCK:
                    el.tag = "div"; changed = True; continue
                if t == "a" and kidtags & BLOCK:
                    par = el.getparent()
                    if par is not None and (tag(par) in INLINE or tag(par) in ("p", "h1", "h2", "h3", "h4", "h5", "h6", "dt", "pre")):
                        unwrap(el); changed = True; continue
                # paragraphs / headings may hold only phrasing content
                if t in ("p", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "dt") and kidtags & (BLOCK - {"br"}):
                    el.tag = "div"; changed = True; continue
                # lists: only li children; stray text/elements get wrapped
                if t in LISTS:
                    for c in list(el):
                        if isinstance(c.tag, str) and tag(c) != "li":
                            li = etree.Element("li"); el.replace(c, li); li.append(c); changed = True
                    if el.text and el.text.strip():
                        li = etree.Element("li"); li.text = el.text; el.text = None; el.insert(0, li); changed = True
                    for c in list(el):
                        if c.tail and c.tail.strip():
                            li = etree.Element("li"); li.text = c.tail; c.tail = None; el.insert(el.index(c) + 1, li); changed = True
                    if not len(el):
                        li = etree.Element("li"); li.text = ""; el.append(li)
                if t == "li" and tag(el.getparent()) not in LISTS:
                    el.tag = "div"; changed = True
                if t == "dl":
                    for c in list(el):
                        if isinstance(c.tag, str) and tag(c) not in ("dt", "dd", "div"):
                            dd = etree.Element("dd"); el.replace(c, dd); dd.append(c); changed = True
                    if el.text and el.text.strip():
                        dd = etree.Element("dd"); dd.text = el.text; el.text = None; el.insert(0, dd); changed = True
                    for c in list(el):
                        if c.tail and c.tail.strip():
                            dd = etree.Element("dd"); dd.text = c.tail; c.tail = None; el.insert(el.index(c) + 1, dd); changed = True
                    tags_ = [tag(c) for c in el if isinstance(c.tag, str)]
                    if not tags_ or tags_[0] == "dd" or tags_[-1] == "dt" or not ("dt" in tags_ and "dd" in tags_):
                        el.tag = "div"
                        for c in el:
                            if isinstance(c.tag, str) and tag(c) in ("dt", "dd"):
                                c.tag = "div"
                        changed = True
                if t in ("dt", "dd") and tag(el.getparent()) != "dl":
                    el.tag = "div"; changed = True
                # tables
                if t == "table":
                    if fix_table(el):
                        changed = True
                if t in ("thead", "tbody", "tfoot"):
                    for c in list(el):
                        if isinstance(c.tag, str) and tag(c) != "tr":
                            tr = etree.Element("tr"); td = etree.SubElement(tr, "td"); el.replace(c, tr); td.append(c); changed = True
                    if wrap_loose_text(el, "tr"):
                        changed = True
                    if not len(el):
                        el.getparent().remove(el); changed = True
                if t == "tr":
                    for c in list(el):
                        if isinstance(c.tag, str) and tag(c) not in ("td", "th"):
                            td = etree.Element("td"); el.replace(c, td); td.append(c); changed = True
                    if el.text and el.text.strip():
                        td = etree.Element("td"); td.text = el.text; el.text = None; el.insert(0, td); changed = True
                    if not any(tag(c) in ("td", "th") for c in el if isinstance(c.tag, str)):
                        etree.SubElement(el, "td"); changed = True
                    if tag(el.getparent()) not in ("table", "thead", "tbody", "tfoot"):
                        el.tag = "div"
                        for c in el:
                            if tag(c) in ("td", "th"):
                                c.tag = "div"
                        changed = True
                if t in ("td", "th") and tag(el.getparent()) != "tr":
                    el.tag = "div"; changed = True
                if t in ("caption", "colgroup", "col", "thead", "tbody", "tfoot") and tag(el.getparent()) not in ("table", "colgroup"):
                    el.tag = "div"; changed = True
                if t == "blockquote":
                    # HTML5 allows flow content; nothing to do
                    pass
                if t == "hr" and (len(el) or (el.text and el.text.strip())):
                    el.tag = "div"; changed = True


    for p, d in docs.items():
        fix_structure(d["body"])

    for p, d in docs.items():
        for el in d["body"].iter():
            if isinstance(el.tag, str) and "value" in el.attrib and (tag(el) != "li" or tag(el.getparent()) != "ol"):
                del el.attrib["value"]

    # ---------- final id inventory; strip fragments that point nowhere
    docids, idorder = {}, {}
    for p, d in docs.items():
        order = [e.get("id") for e in d["body"].iter() if isinstance(e.tag, str) and e.get("id")]
        docids[p] = set(order); idorder[p] = {v: i for i, v in enumerate(order)}
    back = {renames[p]: p for p in docs}
    for p, d in docs.items():
        ndir = posixpath.dirname(renames[p])
        for a in d["body"].iter("a"):
            h = a.get("href")
            if not h or re.match(r"^\w+:", h):
                continue
            path, _, frag = h.partition("#")
            tgt = back.get(posixpath.normpath(posixpath.join(ndir, path))) if path else p
            if tgt is None:  # pragma: no cover - internal links were all rewritten to spine documents above
                del a.attrib["href"]; continue
            if frag and frag not in docids[tgt]:
                a.set("href", path or posixpath.basename(renames[p]))

    # ---------- write
    out = zipfile.ZipFile(DST, "w")
    out.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
    Z = zipfile.ZIP_DEFLATED
    out.writestr("META-INF/container.xml", '<?xml version="1.0" encoding="UTF-8"?>\n<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>', Z)
    lang = META.get("language") or "en"
    items, spine_ids = [], []

    # TOC from original nav / ncx
    toc = []
    ncx_id = re.search(r'<(?:\w+:)?spine\b[^>]*toc="([^"]+)"', opf)
    nav_item = next((v for v in manifest.values() if "nav" in v[2].split()), None)
    try:
        if nav_item and nav_item[0] in data:
            nd = html5lib.parse(data[nav_item[0]].decode("utf-8", "ignore"), treebuilder="lxml", namespaceHTMLElements=False)
            navs = [n for n in nd.iter("nav") if any("toc" in v for k, v in n.attrib.items() if k.endswith("type"))] or list(nd.iter("nav"))
            if navs:
                for a in navs[0].iter("a"):
                    tp, frag = resolve(posixpath.dirname(nav_item[0]), a.get("href", ""))
                    lbl = re.sub(r"\s+", " ", "".join(a.itertext())).strip()
                    if tp in docs and lbl:
                        depth = sum(1 for x in a.iterancestors() if tag(x) == "ol") - 1
                        toc.append((max(0, depth), lbl, tp, frag))
        if not toc:
            ncxp = manifest.get(ncx_id.group(1))[0] if ncx_id and ncx_id.group(1) in manifest else next((n for n in names if n.endswith(".ncx")), None)
            if ncxp and ncxp in data:
                nx = etree.fromstring(data[ncxp], etree.XMLParser(recover=True))
                def walk(node, depth):
                    for np_ in node:
                        if not isinstance(np_.tag, str) or not np_.tag.endswith("navPoint"):
                            continue
                        lbl = " ".join("".join(t.itertext()) for t in np_ if isinstance(t.tag, str) and t.tag.endswith("navLabel")).strip()
                        src = next((c.get("src") for c in np_ if isinstance(c.tag, str) and c.tag.endswith("content")), None)
                        if src:
                            tp, frag = resolve(posixpath.dirname(ncxp), src)
                            if tp in docs and lbl:
                                toc.append((depth, re.sub(r"\s+", " ", lbl), tp, frag))
                        walk(np_, depth + 1)
                navmap = next((c for c in nx.iter() if isinstance(c.tag, str) and c.tag.endswith("navMap")), None)
                if navmap is not None:
                    walk(navmap, 0)
    except Exception:
        toc = []
    if not toc:
        for p in spine:
            t = docs[p]["title"] or ""
            h = next((re.sub(r"\s+", " ", "".join(e.itertext())).strip() for e in docs[p]["body"].iter() if tag(e) in ("h1", "h2", "h3")), "")
            if h or t:
                toc.append((0, (h or t)[:120], p, ""))
    if not toc:
        toc = [(0, META["title"], spine[0], "")]

    # stylesheets
    for p, d in docs.items():
        for c in d["css"]:
            if c:
                take_css(c)

    cover_new = None
    if META.get("cover") and os.path.exists(META["cover"]):
        cover_raw = open(META["cover"], "rb").read()
        try:
            im = Image.open(io.BytesIO(cover_raw)); im.load()
            if cover_raw[:3] != b"\xff\xd8\xff":
                buf = io.BytesIO(); im.convert("RGB").save(buf, "JPEG", quality=90); cover_raw = buf.getvalue()
            cover_new = "images/cover.jpg"
        except Exception:
            cover_new = None

    for i, p in enumerate(spine):
        d = docs[p]
        nn = renames[p]
        ndir = posixpath.dirname(nn)
        head = ['<meta charset="utf-8"/>', f"<title>{html.escape(d['title'] or META['title'])}</title>"]
        for c in d["css"]:
            if c in css_out:
                head.append(f'<link rel="stylesheet" type="text/css" href="{posixpath.relpath(css_out[c][0], ndir)}"/>')
        if d["inline_css"].strip():
            st = clean_css(d["inline_css"], posixpath.dirname(p), ndir)
            if st.strip():
                head.append(f'<style>{html.escape(st, quote=False)}</style>')
        body = d["body"]
        body.tag = "body"  # attributes were already sanitised like any element's
        bx = etree.tostring(body, method="xml", encoding="unicode")
        bx = re.sub(r"[\x00-\x08\x0b\x0c\x0e-\x1f￾￿]", "", bx)
        doc = (f'<?xml version="1.0" encoding="utf-8"?>\n<!DOCTYPE html>\n<html xmlns="{XHTML}" xmlns:epub="{EPUBNS}" lang="{lang}" xml:lang="{lang}">'
               f'<head>{"".join(head)}</head>{bx}</html>')
        # final well-formedness check (re-parse)
        etree.fromstring(doc.encode("utf-8"), etree.XMLParser(huge_tree=True))
        out.writestr("OEBPS/" + nn, doc.encode("utf-8"), Z)
        items.append(f'<item id="x{i:04d}" href="{nn}" media-type="application/xhtml+xml"/>')
        spine_ids.append(f"x{i:04d}")

    for k, (old, (nn, css)) in enumerate(css_out.items()):
        out.writestr("OEBPS/" + nn, css or "/* empty */", Z)
        items.append(f'<item id="c{k:04d}" href="{nn}" media-type="text/css"/>')
    for k, (old, (nn, mt, raw)) in enumerate(images.items()):
        out.writestr("OEBPS/" + nn, raw, Z)
        items.append(f'<item id="i{k:04d}" href="{nn}" media-type="{mt}"/>')
    for k, (old, (nn, mt, raw)) in enumerate(fonts.items()):
        out.writestr("OEBPS/" + nn, raw, Z)
        items.append(f'<item id="f{k:04d}" href="{nn}" media-type="{mt}"/>')
    cover_xhtml = None
    if cover_new:
        out.writestr("OEBPS/" + cover_new, cover_raw, Z)
        items.append(f'<item id="cover-image" href="{cover_new}" media-type="image/jpeg" properties="cover-image"/>')
        cover_xhtml = "text/cover.xhtml"
        out.writestr("OEBPS/" + cover_xhtml, f'<?xml version="1.0" encoding="utf-8"?>\n<!DOCTYPE html>\n<html xmlns="{XHTML}" xmlns:epub="{EPUBNS}" lang="{lang}" xml:lang="{lang}"><head><meta charset="utf-8"/><title>{html.escape(META["title"])}</title><style>body{{margin:0;text-align:center}}img{{max-width:100%;max-height:100%}}</style></head><body><div><img src="../images/cover.jpg" alt="{html.escape(META["title"])}"/></div></body></html>', Z)
        items.append(f'<item id="cover" href="{cover_xhtml}" media-type="application/xhtml+xml"/>')

    # nav + ncx
    def toc_href(tp, frag, fromdir):
        nf = idmap.get((tp, urllib.parse.unquote(frag))) if frag else None
        if nf and nf not in docids.get(tp, ()):
            nf = None
        return posixpath.relpath(renames[tp], fromdir) + (f"#{nf}" if nf else "")


    # reading order of TOC entries must follow the spine
    def tockey(e):
        dpt, lbl, tp, frag = e
        nf = idmap.get((tp, urllib.parse.unquote(frag))) if frag else None
        return (spine.index(tp), idorder.get(tp, {}).get(nf, -1) if nf else -1)
    keys = [tockey(e) for e in toc]
    if keys != sorted(keys):
        toc = [(0, l, t, f) for _, l, t, f in sorted(toc, key=tockey)]
    # drop duplicate consecutive targets with same label
    _seen = set(); _t2 = []
    for e in toc:
        k = (e[1], toc_href(e[2], e[3], ""))
        if k not in _seen:
            _seen.add(k); _t2.append(e)
    toc = _t2

    # nested ol from flat (depth) list
    navhtml = ["<ol>"]
    depth = 0
    first = True
    for dpt, lbl, tp, frag in toc:
        dpt = min(dpt, depth + 1) if not first else 0
        if first:
            navhtml.append("<li>")
        elif dpt > depth:
            navhtml.append("<ol><li>")
        else:
            navhtml.append("</li>")
            for _ in range(depth - dpt):
                navhtml.append("</ol></li>")
            navhtml.append("<li>")
        navhtml.append(f'<a href="{html.escape(toc_href(tp, frag, ""))}">{html.escape(lbl)}</a>')
        depth = dpt; first = False
    navhtml.append("</li>")
    for _ in range(depth):
        navhtml.append("</ol></li>")
    navhtml.append("</ol>")
    nav = (f'<?xml version="1.0" encoding="utf-8"?>\n<!DOCTYPE html>\n<html xmlns="{XHTML}" xmlns:epub="{EPUBNS}" lang="{lang}" xml:lang="{lang}"><head><meta charset="utf-8"/><title>{html.escape(META["title"])}</title></head>'
           f'<body><nav epub:type="toc" id="toc"><h1>{html.escape(META["title"])}</h1>{"".join(navhtml)}</nav></body></html>')
    etree.fromstring(nav.encode("utf-8"))
    out.writestr("OEBPS/nav.xhtml", nav, Z)
    items.append('<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>')

    uid = "urn:uuid:" + (META.get("uuid") or str(uuid.uuid5(uuid.NAMESPACE_URL, SRC)))
    nps = []
    po = {}
    for k, (dpt, lbl, tp, frag) in enumerate(toc, 1):
        tgt = toc_href(tp, frag, "")
        if tgt not in po:
            po[tgt] = len(po) + 1
        nps.append(f'<navPoint id="np{k}" playOrder="{po[tgt]}"><navLabel><text>{html.escape(lbl)}</text></navLabel><content src="{html.escape(toc_href(tp, frag, ""))}"/></navPoint>')
    ncx = (f'<?xml version="1.0" encoding="utf-8"?>\n<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><head><meta name="dtb:uid" content="{uid}"/>'
           f'<meta name="dtb:depth" content="1"/><meta name="dtb:totalPageCount" content="0"/><meta name="dtb:maxPageNumber" content="0"/></head>'
           f'<docTitle><text>{html.escape(META["title"])}</text></docTitle><navMap>{"".join(nps)}</navMap></ncx>')
    out.writestr("OEBPS/toc.ncx", ncx, Z)
    items.append('<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>')

    now = datetime.datetime.now(datetime.UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
    creators = "".join(f'<dc:creator id="cr{k}">{html.escape(a)}</dc:creator>' for k, a in enumerate(META.get("authors") or ["Unknown"]))
    opf_out = (f'<?xml version="1.0" encoding="utf-8"?>\n<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid" xml:lang="{lang}">'
               f'<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">{uid}</dc:identifier>'
               f'<dc:title>{html.escape(META["title"])}</dc:title>{creators}<dc:language>{lang}</dc:language>'
               f'<meta property="dcterms:modified">{now}</meta>' + ('<meta name="cover" content="cover-image"/>' if cover_new else "") +
               f'</metadata><manifest>{"".join(items)}</manifest><spine toc="ncx">' +
               ('<itemref idref="cover" linear="yes"/>' if cover_xhtml else "") +
               "".join(f'<itemref idref="{i}"/>' for i in spine_ids) + "</spine></package>")
    out.writestr("OEBPS/content.opf", opf_out, Z)
    out.close()
    return {"docs": len(spine), "images": len(images), "css": len(css_out), "fonts": len(fonts), "toc": len(toc)}



def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit rebuild", description="Rebuild an EPUB into strict EPUB 3 (text unchanged).")
    ap.add_argument("src"); ap.add_argument("dst"); ap.add_argument("meta", nargs="?")
    a = ap.parse_args(argv)
    print(json.dumps(rebuild(a.src, a.dst, json.load(open(a.meta)) if a.meta else None)))
