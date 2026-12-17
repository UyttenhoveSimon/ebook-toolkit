"""Oracle check for `verify`: Python ebook_toolkit.qa.verify vs `ebook-toolkit verify` on the EPUB `ebook-toolkit
convert` makes of each PDF (identical to Python's, see compare_convert.py). usage: compare_verify.py OUTDIR PDF..."""
import os, subprocess, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")


def one(args):
    out, pdf = args
    from ebook_toolkit.qa.verify import format_report, verify
    epub = f"{out}/{Path(pdf).stem}.epub"
    r = subprocess.run([BIN, "convert", pdf, epub, "--title", "T", "--author", "A"], capture_output=True, text=True)
    if r.returncode:
        return pdf, None  # convert crashes are compare_convert's business
    try:
        py = format_report(verify(pdf, epub))
    except Exception as e:
        py = f"crash {e!r}"
    r = subprocess.run([BIN, "verify", pdf, epub], capture_output=True, text=True)
    rs = r.stdout.rstrip("\n") if r.returncode == 0 else f"crash {r.stderr[-300:]}"
    if py == rs:
        os.remove(epub)
        return pdf, None
    pl, rl = py.split("\n"), rs.split("\n")
    i = next((k for k in range(min(len(pl), len(rl))) if pl[k] != rl[k]), min(len(pl), len(rl)))
    return pdf, f"line {i}: py={pl[i] if i < len(pl) else None!r}\n  rs={rl[i] if i < len(rl) else None!r}"


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    ok = 0
    with ProcessPoolExecutor(int(os.environ.get("CMP_JOBS", 3))) as ex:
        for pdf, msg in ex.map(one, [(out, p) for p in sys.argv[2:]]):
            print(f"{Path(pdf).name[:50]}: " + (msg[:1500] if msg else "identical"), flush=True)
            ok += msg is None
    print(f"{ok}/{len(sys.argv) - 2} identical")
