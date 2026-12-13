"""Download public-domain books from Project Gutenberg and French Wikisource, and validate them.

Manifest lines:  SOURCE|title|author|lang   with SOURCE = G:<gutenberg id>  or  W:<wikisource page title>
A book is accepted when the EPUB opens and holds more than 15 000 characters of text
(Wikisource sometimes exports only a table of contents for multi-page works).
"""
import json
import os
import re
import subprocess
import time
import urllib.parse
import zipfile

UA = "ebook-toolkit/0.1"


def text_size(path):
    z = zipfile.ZipFile(path)
    return sum(len(re.sub(rb"<[^>]+>", b"", z.read(i))) for i in z.infolist() if re.search(r"\.x?html?$", i.filename))


def source_url(src, lang="fr"):
    if src.startswith("G:"):
        return f"https://www.gutenberg.org/ebooks/{src[2:]}.epub3.images"
    if src.startswith("W:"):
        return "https://ws-export.wmcloud.org/?" + urllib.parse.urlencode({"format": "epub-3", "lang": lang, "page": src[2:], "fonts": ""})
    raise ValueError(f"unknown source {src!r}")


def fetch(manifest, outdir, sleep=True, retries=3):
    items = [l.rstrip("\n").split("|") for l in open(manifest, encoding="utf-8") if l.strip() and not l.startswith("#")]
    os.makedirs(outdir, exist_ok=True)
    stp = os.path.join(outdir, "status.json")
    status = json.load(open(stp)) if os.path.exists(stp) else {}
    for i, (src, title, author, lang) in enumerate(items):
        key = f"{i:03d}"
        if status.get(key, {}).get("ok"):
            continue
        d = os.path.join(outdir, key); os.makedirs(d, exist_ok=True); p = os.path.join(d, "book.epub")
        err = None
        for attempt in range(retries):
            r = subprocess.run(["curl", "-sSL", "-f", "-m", "900", "-A", UA, "-o", p, source_url(src, lang)], capture_output=True, text=True)
            err = r.stderr.strip()[:200] if r.returncode else None
            if not err:
                try:
                    zipfile.ZipFile(p).testzip()
                    break
                except Exception as e:
                    err = f"bad zip {e}"[:200]
            if sleep:
                time.sleep(60 * (attempt + 1))
        ts = text_size(p) if not err else None
        ok = err is None and bool(ts) and ts > 15000
        status[key] = {"src": src, "title": title, "author": author, "lang": lang, "ok": ok, "err": err, "text": ts, "path": p}
        print(key, "OK " if ok else "BAD", ts, title, err or "", flush=True)
        json.dump(status, open(stp, "w"), ensure_ascii=False, indent=1)
        if sleep:
            time.sleep(15 if src.startswith("W:") else 2)
    return status


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(prog="ebook-toolkit fetch", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("manifest"); ap.add_argument("outdir")
    a = ap.parse_args(argv)
    st = fetch(a.manifest, a.outdir)
    return 0 if all(v["ok"] for v in st.values()) else 1
