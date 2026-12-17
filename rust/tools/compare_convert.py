"""Oracle check for `convert`: Python ebook_toolkit.pdf.convert vs `ebook-toolkit convert`, member by member
(the OPF's random uuid masked). usage: compare_convert.py OUTDIR PDF..."""
import io, os, re, subprocess, sys, zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")
UUID = re.compile(rb"urn:uuid:[0-9a-f-]{36}")


def one(args):
    out, pdf = args
    from ebook_toolkit.pdf import convert
    stem = Path(pdf).stem
    a, b = f"{out}/{stem}.py.epub", f"{out}/{stem}.rs.epub"
    try:
        st = convert(pdf, a, "T", "A", "en")
        pst = "ok " + " ".join(f"{k}={v}" for k, v in st.items())
    except Exception as e:
        pst = f"py crash {e!r}"
    # same EBOOK_TOOLKIT_JOBS for both: figures rendered in-process leave decoded image tiles in MuPDF's store that
    # later renders reuse, so pixels depend on how rendering was split
    r = subprocess.run([BIN, "convert", pdf, b, "--title", "T", "--author", "A"], capture_output=True, text=True)
    rst = r.stdout.strip() or f"rs crash {r.stderr[-300:]}"
    if pst != rst:
        return pdf, f"stats py={pst} rs={rst}"
    if pst.startswith("py crash"):
        return pdf, None
    za, zb = zipfile.ZipFile(a), zipfile.ZipFile(b)
    na, nb = za.namelist(), zb.namelist()
    if na != nb:
        return pdf, f"members differ: {sorted(set(na) ^ set(nb))[:5]}"
    bad = [n for n in na if UUID.sub(b"", za.read(n)) != UUID.sub(b"", zb.read(n))]
    if bad:
        x, y = za.read(bad[0]), zb.read(bad[0])
        i = next((k for k in range(min(len(x), len(y))) if x[k] != y[k]), min(len(x), len(y)))
        return pdf, f"{len(bad)} members differ, first {bad[0]} @{i}: py={x[max(0, i - 150):i + 150]!r} rs={y[max(0, i - 150):i + 150]!r}"
    os.remove(a); os.remove(b)
    return pdf, None


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    ok = 0
    with ProcessPoolExecutor(int(os.environ.get("CMP_JOBS", 6))) as ex:
        for pdf, msg in ex.map(one, [(out, p) for p in sys.argv[2:]]):
            print(f"{Path(pdf).name[:50]}: " + (msg[:1500] if msg else "identical"), flush=True)
            ok += msg is None
    print(f"{ok}/{len(sys.argv) - 2} identical")
