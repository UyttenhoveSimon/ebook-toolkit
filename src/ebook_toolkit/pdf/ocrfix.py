"""Word-frequency dictionaries and OCR confusion table."""
import os
import unicodedata

from ..util.dicts import dict_dir

_DICT = {}


def load_dict(lang):
    """Word -> frequency for a language (lists from scripts/get_dicts.sh); empty when not installed."""
    directory = dict_dir()
    key = (directory, lang)
    if key not in _DICT:
        d = {}
        f = os.path.join(directory, f"{lang}.txt")
        if os.path.exists(f):
            for line in open(f, encoding="utf-8", errors="ignore"):
                w, _, c = line.rstrip().rpartition(" ")
                if c.isdigit() and int(c) >= 5:
                    d[unicodedata.normalize("NFC", w.lower())] = int(c)
        _DICT[key] = d
    return _DICT[key]


CONF = [("c", "e"), ("e", "c"), ("l", "t"), ("t", "l"), ("l", "i"), ("i", "l"), ("rn", "m"), ("m", "rn"), ("h", "b"),
        ("b", "h"), ("ii", "n"), ("li", "h"), ("cl", "d"), ("vv", "w"), ("u", "n"), ("n", "u"), ("0", "o"), ("1", "l"),
        ("ln", "in"), ("tl", "d"), ("l", "f"), ("f", "t"), ("t", "f"), ("a", "o"), ("o", "a"), ("j", "i")]
