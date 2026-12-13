"""Shared regular expressions and constants for PDF conversion."""
import re

LIGS = str.maketrans({"ﬁ": "fi", "ﬂ": "fl", "ﬀ": "ff", "ﬃ": "ffi", "ﬄ": "ffl", "ﬅ": "st", "ﬆ": "st"})
TERMINAL = tuple('.!?:;»"”’)…')
CTRL = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\ufffd\ufeff\ufffe\uffff\ud800-\udfff]")
SYMFONT = re.compile(r"Dingbat|Symbol|Wingding|Webding|ZapfD", re.I)
CAPTION = re.compile(r"^(FIGURE|Figure|Fig\.|TABLE|Table|EXHIBIT|Exhibit|CHART|Chart|Abbildung|Abb\.|Tableau)\s+[\w.\-–]+")
GLOSS = re.compile(r"^[^,.;:!?]{1,40}, \S")  # vocabulary gloss "word, explanation"
LISTSTART = re.compile(r"^(•|\d{1,2}[.)]\s|[a-z][.)]\s|[A-Z]\)\s|[-–—]\s)")
