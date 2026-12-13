"""Location of the word-frequency lists (see scripts/get_dicts.sh)."""
import os


def dict_dir():
    """$EBOOK_TOOLKIT_DICT, else ./dict in the current directory, else the repository's dict/ folder."""
    env = os.environ.get("EBOOK_TOOLKIT_DICT")
    if env:
        return env
    if os.path.isdir("dict"):
        return os.path.abspath("dict")
    return os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "dict")


def system_words():
    """Path of the system English word list (``EBOOK_TOOLKIT_SYSTEM_WORDS``, empty to disable), or None."""
    p = os.environ.get("EBOOK_TOOLKIT_SYSTEM_WORDS", "/usr/share/dict/words")
    return p if p and os.path.exists(p) else None
