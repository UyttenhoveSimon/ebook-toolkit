"""ebook-toolkit command line: one entry point, one sub-command per tool."""
import importlib
import sys

COMMANDS = {
    "convert": ("ebook_toolkit.pdf.converter", "PDF -> reflowable EPUB 3"),
    "batch": ("ebook_toolkit.library.batch", "OCR + convert + verify + validate many PDFs from a CSV"),
    "verify": ("ebook_toolkit.qa.verify", "page-by-page check of a PDF -> EPUB conversion"),
    "rebuild": ("ebook_toolkit.epub.rebuild", "rebuild any EPUB into strict EPUB 3 (text unchanged)"),
    "check": ("ebook_toolkit.epub.check", "rebuild + EPUBCheck + word-by-word proof that nothing was lost"),
    "repair": ("ebook_toolkit.epub.repair", "repair text damaged by bad PDF conversions (split sentences, headers, ligatures)"),
    "polish": ("ebook_toolkit.epub.polish", "conservative fixes of text artifacts (page markers, spaced apostrophes, broken hyphens)"),
    "correct": ("ebook_toolkit.epub.correct", "apply hand-made text corrections (JSON), each verified to apply exactly"),
    "fix": ("ebook_toolkit.epub.fix", "minimal structural EPUB repair"),
    "calibre": ("ebook_toolkit.library.calibre", "clean a whole Calibre library (dry run by default)"),
    "analyze": ("ebook_toolkit.qa.analyze", "text-quality report for a whole library"),
    "epubcheck": ("ebook_toolkit.qa.epubcheck", "run EPUBCheck on every EPUB of a folder tree"),
    "fetch": ("ebook_toolkit.library.fetch", "download public-domain books (Gutenberg, Wikisource)"),
    "preview": ("ebook_toolkit.util.render", "render sample pages of an EPUB to a PNG"),
    "diff": ("ebook_toolkit.util.textdiff", "word-level differences between two EPUBs"),
}


def usage():
    from . import __version__
    lines = [f"ebook-toolkit {__version__}", "", "usage: ebook-toolkit <command> [options]", "", "commands:"]
    lines += [f"  {k:<10} {v[1]}" for k, v in COMMANDS.items()]
    lines += ["", "Run 'ebook-toolkit <command> -h' for the options of a command."]
    return "\n".join(lines)


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    if not argv or argv[0] in ("-h", "--help", "help"):
        print(usage())
        return 0
    if argv[0] in ("-V", "--version"):
        from . import __version__
        print(__version__)
        return 0
    if argv[0] not in COMMANDS:
        print(f"unknown command {argv[0]!r}\n\n{usage()}", file=sys.stderr)
        return 2
    mod = importlib.import_module(COMMANDS[argv[0]][0])
    return mod.main(argv[1:]) or 0


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main())
