"""Oracle check for the tinycss2 port: rules, preludes, declarations and serialisations of every stylesheet.
usage: compare_css.py EPUB..."""
import subprocess, sys, zipfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
import tinycss2

BIN = str(Path(__file__).resolve().parents[1] / "target/release/ebook-toolkit")


def dump(css):
    out = []
    for r in tinycss2.parse_stylesheet(css, skip_comments=True, skip_whitespace=True):
        if r.type == "error":
            out.append("ERROR\n")
        elif r.type == "at-rule":
            c = None if r.content is None else tinycss2.serialize(r.content)
            out.append(f"AT\t{r.lower_at_keyword}\t{tinycss2.serialize(r.prelude)}\t{'None' if c is None else 'Some(' + rs_debug(c) + ')'}\n")
        else:
            out.append(f"QR\t{tinycss2.serialize(r.prelude)}\n")
            for d in tinycss2.parse_declaration_list(r.content, skip_comments=True, skip_whitespace=True):
                if d.type != "declaration":
                    out.append("\tOTHER\n")
                else:
                    out.append(f"\tD\t{d.name}\t{d.lower_name}\t{'true' if d.important else 'false'}\t{tinycss2.serialize(d.value)}\n")
    return "".join(out)


def rs_debug(s):
    """Rust's {:?} of a String"""
    r = ['"']
    for c in s:
        if c == '"': r.append('\\"')
        elif c == "\\": r.append("\\\\")
        elif c == "\n": r.append("\\n")
        elif c == "\r": r.append("\\r")
        elif c == "\t": r.append("\\t")
        elif c == "\0": r.append("\\0")
        elif ord(c) < 0x20 or c == "\x7f": r.append("\\u{%x}" % ord(c))
        else: r.append(c)
    r.append('"')
    return "".join(r)


def one(p):
    z = zipfile.ZipFile(p); bad = []
    for n in z.namelist():
        if n.lower().endswith(".css"):
            raw = z.read(n)
            py = dump(raw.decode("utf-8", "ignore"))
            rs = subprocess.run([BIN, "css-dump"], input=raw, capture_output=True).stdout.decode("utf-8", "replace")
            if py != rs:
                a, b = py.split("\n"), rs.split("\n")
                k = next((k for k, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                bad.append(f"{n} line {k}: py={a[k:k+1]!r} rs={b[k:k+1]!r}")
    return p, bad


if __name__ == "__main__":
    ps = sys.argv[1:]; nb = 0; nf = 0
    with ProcessPoolExecutor(6) as ex:
        for p, bad in ex.map(one, ps):
            if bad:
                nb += 1; nf += len(bad); print(p.rsplit("/", 1)[-1][:40], bad[0][:500], flush=True)
    print(f"{len(ps) - nb}/{len(ps)} books identical ({nf} stylesheets differ)")
