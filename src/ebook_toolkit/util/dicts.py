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
