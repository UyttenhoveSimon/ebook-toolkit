"""Structural EPUB repair without touching the prose.

usage: fixepub.py in.epub out.epub
- mimetype first, stored, exact content
- XHTML that is not well-formed: named entities -> numeric, then HTML-parse and re-serialise as XHTML
- images whose bytes do not match their name/media-type: renamed + media-type corrected, references updated
- manifest items whose file is missing: removed
Prints a one-line summary of what changed.
"""
import html.entities
import posixpath
import re
import urllib.parse
import zipfile

from lxml import etree
from lxml import html as lhtml


def fix(src, dst):
    """Minimal structural repair of SRC into DST; returns the list of changes."""
    zin = zipfile.ZipFile(src)
    files = {n: zin.read(n) for n in zin.namelist() if not n.endswith("/")}
    changes = []

    container = files.get("META-INF/container.xml", b"").decode("utf-8", "ignore")
    m = re.search(r'full-path="([^"]+)"', container)
    opf_path = m.group(1) if m else next(n for n in files if n.endswith(".opf"))
    base = posixpath.dirname(opf_path)
    opf = files[opf_path].decode("utf-8", "ignore")


    def full(href):
        return posixpath.normpath(posixpath.join(base, urllib.parse.unquote(href.split("#")[0])))


    MAGIC = [(b"\xff\xd8\xff", "image/jpeg", ".jpg"), (b"\x89PNG", "image/png", ".png"), (b"GIF8", "image/gif", ".gif"),
             (b"RIFF", "image/webp", ".webp")]

    # --- manifest items
    items = re.findall(r"<item\b[^>]*>", opf)
    for it in items:
        href = re.search(r'href="([^"]+)"', it)
        mt = re.search(r'media-type="([^"]+)"', it)
        if not href:
            continue
        p = full(href.group(1))
        if p not in files:
            opf = opf.replace(it, "")
            changes.append(f"drop-missing:{p}")
            continue
        if mt and mt.group(1).startswith("image/") and "svg" not in mt.group(1):
            data = files[p]
            real = next(((t, e) for sig, t, e in MAGIC if data.startswith(sig)), None)
            if real and (real[0] != mt.group(1) or not p.lower().endswith(real[1].replace("jpg", "jp"))):
                newp = re.sub(r"\.[A-Za-z0-9_]{1,40}$", "", p) if re.search(r"\.(png|jpe?g|gif|webp)$", p, re.I) else p
                newp = re.sub(r"[^\w/.-]", "_", newp) + real[1]
                newhref = posixpath.relpath(newp, base) if base else newp
                files[newp] = files.pop(p)
                new_it = it.replace(href.group(1), newhref).replace(mt.group(1), real[0])
                opf = opf.replace(it, new_it)
                oldname = posixpath.basename(p)
                for n in list(files):
                    if re.search(r"\.(x?html?|ncx|css|xml)$", n) and n != opf_path:
                        t = files[n]
                        for variant in {oldname, urllib.parse.quote(oldname)}:
                            t = t.replace(variant.encode(), posixpath.basename(newp).encode())
                        files[n] = t
                changes.append(f"image:{oldname}->{posixpath.basename(newp)}")

    # --- XHTML well-formedness
    ENT = {k: v for k, v in html.entities.name2codepoint.items()}


    def entities_to_numeric(t):
        return re.sub(r"&([A-Za-z][A-Za-z0-9]*);",
                      lambda m: m.group(0) if m.group(1) in ("amp", "lt", "gt", "quot", "apos") or m.group(1) not in ENT
                      else f"&#{ENT[m.group(1)]};", t)


    for it in re.findall(r"<item\b[^>]*>", opf):
        href = re.search(r'href="([^"]+)"', it)
        mt = re.search(r'media-type="([^"]+)"', it)
        if not href or not mt or mt.group(1) != "application/xhtml+xml":
            continue
        p = full(href.group(1))
        raw = files.get(p)
        if raw is None:
            continue
        try:
            etree.fromstring(raw)
            continue
        except etree.XMLSyntaxError:
            pass
        t = raw.decode("utf-8", "ignore")
        t2 = entities_to_numeric(t)
        t2 = re.sub(r"&(?![A-Za-z][A-Za-z0-9]*;|#\d+;|#x[0-9A-Fa-f]+;)", "&amp;", t2)
        try:
            etree.fromstring(t2.encode("utf-8"))
            files[p] = t2.encode("utf-8")
            changes.append(f"entities:{posixpath.basename(p)}")
            continue
        except etree.XMLSyntaxError:
            pass
        # full HTML re-parse
        t3 = re.sub(r"</?[a-z]+:[a-z]+\b[^>]*>", " ", re.sub(r"<\?xml[^>]*\?>", "", t2))
        doc = lhtml.document_fromstring(t3)
        for el in doc.iter():
            if isinstance(el.tag, str):
                el.tag = el.tag.lower()
        out = etree.tostring(doc, method="xml", encoding="unicode")
        out = re.sub(r"^<html\b[^>]*>", '<html xmlns="http://www.w3.org/1999/xhtml">', out)
        out = '<?xml version="1.0" encoding="utf-8"?>\n' + out
        etree.fromstring(out.encode("utf-8"))  # must now be well-formed
        files[p] = out.encode("utf-8")
        changes.append(f"reparse:{posixpath.basename(p)}")

    files[opf_path] = opf.encode("utf-8")
    if zin.namelist()[0] != "mimetype" or files.get("mimetype") != b"application/epub+zip":
        changes.append("mimetype")
    files.pop("mimetype", None)
    zout = zipfile.ZipFile(dst, "w")
    zout.writestr(zipfile.ZipInfo("mimetype"), "application/epub+zip", compress_type=zipfile.ZIP_STORED)
    for n, d in files.items():
        zout.writestr(n, d, compress_type=zipfile.ZIP_DEFLATED)
    zout.close()
    return changes



def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit fix", description="Minimal structural EPUB repair.")
    ap.add_argument("src"); ap.add_argument("dst")
    a = ap.parse_args(argv)
    ch = fix(a.src, a.dst)
    print(len(ch), ch[:8])
