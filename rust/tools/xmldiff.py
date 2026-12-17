"""First difference between lxml and the Rust tree for one member. usage: xmldiff.py EPUB MEMBER"""
import subprocess, sys, zipfile
from pathlib import Path
from lxml import etree
BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")
p, n = sys.argv[1:3]
raw = zipfile.ZipFile(p).read(n)
try:
    py = etree.tostring(etree.fromstring(raw, etree.XMLParser(huge_tree=True, resolve_entities=False)), xml_declaration=True, encoding="utf-8")
except etree.XMLSyntaxError as e:
    py = f"ERR {e}".encode()
r = subprocess.run([BIN, "xml-dump", p, n], capture_output=True)
rs = r.stdout or r.stderr
i = next((k for k in range(min(len(py), len(rs))) if py[k] != rs[k]), min(len(py), len(rs)))
print("py:", py[max(0, i - 80):i + 80]); print("rs:", rs[max(0, i - 80):i + 80])
