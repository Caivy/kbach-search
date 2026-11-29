"""Text normalization shared by indexing and querying.

Display text is never altered. `norm()` produces the match representation:
NFC, case-folded, with optional zero-width characters (ZWSP, BOM, word-joiner)
removed so that "ផែនការ<ZWSP>សុខភាព" and "ផែនការសុខភាព" compare equal.
Khmer digits are NOT folded to ASCII digits (kept distinct on purpose).
"""
import re
import unicodedata

ZERO_WIDTH = dict.fromkeys(map(ord, "​﻿⁠"), None)
# identifier-like: letters/digits joined by - _ / .  (INV-2025-0042, EMP-0017, A12345)
ID_RE = re.compile(r"[A-Za-z0-9]+(?:[-_/.][A-Za-z0-9]+)+|[A-Za-z]+[0-9]+[A-Za-z0-9]*")


# PDF extractors (and users) often put spaces inside/between Khmer words ("ស្អា ត"); Khmer has no
# inter-word spaces, so whitespace between two Khmer characters is dropped for matching only.
KHMER_GAP = re.compile("(?<=[\u1780-\u17ff])\\s+(?=[\u1780-\u17ff])")


def norm(text: str) -> str:
    t = unicodedata.normalize("NFC", text).translate(ZERO_WIDTH).casefold()
    return KHMER_GAP.sub("", t)


def identifiers(text: str) -> set[str]:
    return {m.group(0).casefold().rstrip(".") for m in ID_RE.finditer(unicodedata.normalize("NFC", text))
            if any(c.isdigit() for c in m.group(0))}


def is_identifier_query(q: str) -> bool:
    q = q.strip()
    m = ID_RE.fullmatch(q)
    return bool(m) and any(c.isdigit() for c in q)


def clip(text: str, n: int = 140) -> str:
    text = " ".join(text.split())
    return text if len(text) <= n else text[: n - 1] + "…"
