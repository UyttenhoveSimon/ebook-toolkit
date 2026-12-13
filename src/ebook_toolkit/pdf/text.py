"""Small text helpers shared by layout analysis and paragraph building."""
import re


def wordy(t):
    """True for real prose/heading text, False for chart labels / OCR noise."""
    chars = [c for c in t if not c.isspace()]
    if not chars:
        return False
    alpha = sum(c.isalpha() for c in chars) / len(chars)
    words = [w for w in re.findall(r"[^\W\d_]{3,}", t) if re.search(r"[aeiouyàâéèêëîïôöûüAEIOUYÉ]", w)
             and (w.islower() or w.isupper() or (w[0].isupper() and w[1:].islower()))]
    return alpha >= 0.6 and (len(words) >= 2 or (len(words) == 1 and len(t) <= 30))
