"""Oracle check: the Rust XML tree must parse/serialise every XHTML member exactly like lxml.
usage: compare_xml.py EPUB..."""
import subprocess, sys, zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from lxml import etree

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")

def fnv(b):
    h = 0xcbf29ce484222325
    for x in b:
        h = ((h ^ x) * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"

def one(p):
    z = zipfile.ZipFile(p); py = {}
    for n in z.namelist():
        if not n.lower().endswith((".xhtml", ".html", ".htm")):
            continue
        try:
            b = etree.tostring(etree.fromstring(z.read(n), etree.XMLParser(huge_tree=True, resolve_entities=False)), xml_declaration=True, encoding="utf-8")
            py[n] = f"{len(b)}\t{fnv(b)}"
        except etree.XMLSyntaxError:
            py[n] = "ERR"
    rs = dict(l.split("\t", 1) for l in subprocess.run([BIN, "xml-roundtrip", p], capture_output=True, text=True).stdout.splitlines())
    bad = [(n, py[n], rs.get(n)) for n in py if py[n] != rs.get(n)]
    return p, len(py), bad

if __name__ == "__main__":
    files = members = 0; badf = []
    with ProcessPoolExecutor(6) as ex:
        for p, n, bad in ex.map(one, sys.argv[1:]):
            files += 1; members += n
            if bad:
                badf.append(p); print(Path(p).name, len(bad), "differ, e.g.", bad[:2])
    print(f"{files - len(badf)}/{files} books identical ({members} XHTML files)")
