"""Oracle check: the Rust reader must give exactly the Python spine_text() blocks and check.words().
usage: compare_reader.py EPUB... (run with the toolkit's Python)"""
import json, subprocess, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from ebook_toolkit.epub.reader import spine_text
from ebook_toolkit.epub.check import words

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")

def one(p):
    py = [list(b) for b in spine_text(p)]
    rs = [json.loads(l) for l in subprocess.run([BIN, "spine-text", p], capture_output=True, text=True).stdout.splitlines()]
    if py != rs:
        i = next((k for k, (a, b) in enumerate(zip(py, rs)) if a != b), min(len(py), len(rs)))
        return p, f"blocks differ at {i}: py={py[i] if i < len(py) else None!r:.200} rs={rs[i] if i < len(rs) else None!r:.200}"
    pw = words(p)
    rw = subprocess.run([BIN, "words", p], capture_output=True, text=True).stdout.split("\n")[:-1]
    if pw != rw:
        i = next((k for k, (a, b) in enumerate(zip(pw, rw)) if a != b), min(len(pw), len(rw)))
        return p, f"words differ at {i}: py={pw[i:i+3]} rs={rw[i:i+3]}"
    return p, None

if __name__ == "__main__":
    bad = 0
    with ProcessPoolExecutor(6) as ex:
        for p, err in ex.map(one, sys.argv[1:]):
            if err:
                bad += 1; print(Path(p).name, err)
    print(f"{len(sys.argv) - 1 - bad}/{len(sys.argv) - 1} identical")
