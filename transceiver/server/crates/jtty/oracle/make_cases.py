#!/usr/bin/env python3
"""Writes cases.txt, the inputs jtty_oracle answers (see jtty_oracle.cpp for the line formats).

The texts: every string literal in WSJT-X 3.3.0-beta13's JTTY unit tests (strings.txt, extracted from
tests/unit/jtty/), the examples of lib/jtty/jtty_source_encoding.txt and jtty_design.md, the edge cases below, and
seeded random ones. Each text is encoded under all three exchange profiles, final and not. Waveforms: seeded random
tone sequences of one to three frames at 12 and 48 kHz. Macros: WSJT-X's built-in templates and the placeholders,
under each profile. The width-keeping planner (H): every text with no '%' (which it would expand) under each profile,
final and not, to a fresh message and to ones already open; and chains of requests as live typing makes them, each
continuing the message the last left open.

  python3 make_cases.py > cases.txt
"""
import os
import random

here = os.path.dirname(os.path.abspath(__file__))
rng = random.Random(20261218)

ALPHABET = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ +-./?!\"#$%,&*()_'=[]{}<>|:;"

SPEC = [
    "CQ K1ABC CQ", "K1ABC", "TU K1ABC CQ", "K1ABC TU", "K1ABC AGN?", "TU NOW K1ABC", "599 123", "HELLO",
    "CQ KA1ABC CQ", "WB9XYZ", "JA6DEF", "WB9XYZ 599 101", "599 057", "TU NOW JA6DEF 599 102", "JA6DEF AGN?",
    "599 292", "TU KA1ABC CQ", "599 05 NWT", "599 156 1749", "1D EMA", "WB9XYZ TU CQ KA1ABC CQ", "WB9XYZ 599 123",
    "599 MA", "599 FN42", "599 001", "599 05", "599 BRUCE", "K1ABC 599 001", "599 0123", "599 CA", "AGN?", "FN42",
    "STATE?", "QSL TU", "QSO B4", "NIL?", "OK?", "WAIT", "TU", "QRZ?", "AGN CALL", "AGN NR", "EXCH?", "RPRT?",
    "GRID?", "ZONE?", "SECTION?", "NR?", "CALL?", "<<<<<",
]

EDGE = [
    "", " ", "  leading and  trailing  ", "a", "abcde", "abcdef", "ABCDEFGHIJ", "x" * 79, "x" * 80, "x" * 81,
    "word " * 16, "word " * 17, "Y" * 200, "lower case k1abc 599 ma", "tilde~here", "nul\x00inside", "é ü ß 日本",
    "line one\nline two", "a\r\nb", "\n", "two  spaces", "CQ DE M9PSY M9PSY K", "M9PSY: HELLO", "VP2/KF2GHI",
    "K1ABC/P 599 001", "<K1ABC> 599", "599 131071", "599 131072", "0", "00", "007", "131071", "131072",
    "599 AA00", "599 RR99", "599 SS00", "AA00", "JJ00AA", "1A EMA", "32F EMA", "33F EMA", "1G EMA", "2D WMA",
    "599 05 NWT 599 05 NWT", "TU NOW K1ABC 599 MA", "K1ABC K2DEF K3GHI K4JKL", "CQ CQ CQ DE K1ABC K1ABC K",
    "BTU W9XYZ DE K1ABC K", "W9XYZ DE K1ABC SK", "CQ K1ABC FN42", "599 0", "599 00", "599 000123",
    "599 1234567", "599 DX", "599 #", "DX", "#", "?!\"#$%,&*()_'=[]{}<>|:;", "....", "5NN 001", "TEST TEST",
]


def random_text():
    kind = rng.random()
    if kind < 0.4:
        n = rng.randint(1, 85)
        return "".join(rng.choice(ALPHABET + "abcxyz") for _ in range(n))
    words = []
    for _ in range(rng.randint(1, 10)):
        w = rng.random()
        if w < 0.25:
            words.append(rng.choice(["K1ABC", "W9XYZ", "M9PSY", "JA6DEF", "VE3ABC", "G4XYZ", "DL1ABC/P", "9A1A"]))
        elif w < 0.4:
            words.append(str(rng.choice([rng.randint(0, 999), rng.randint(0, 200000), rng.randint(0, 99)])))
        elif w < 0.5:
            words.append("599")
        elif w < 0.6:
            words.append(rng.choice(["MA", "CA", "ONT", "NWT", "EMA", "WMA", "DX", "ZZ", "1D", "2A", "3F"]))
        elif w < 0.7:
            words.append(rng.choice(["FN42", "IO91", "JN40", "RR99", "AA00", "KO34"]))
        elif w < 0.8:
            words.append(rng.choice(["CQ", "TU", "NOW", "AGN?", "DE", "K", "SK", "QSL", "NR?", "BK"]))
        else:
            words.append("".join(rng.choice(ALPHABET.strip()) for _ in range(rng.randint(1, 7))))
    return " ".join(words)


def texts():
    seen = []
    with open(os.path.join(here, "strings.txt"), encoding="utf-8") as f:
        wsjtx = [l.rstrip("\n") for l in f]
    for t in SPEC + EDGE + wsjtx + [random_text() for _ in range(400)]:
        if t not in seen:
            seen.append(t)
    return seen


MACROS = [
    "%[CQ %M CQ%]", "%[%H %E%]", "%[%H TU CQ %M CQ%L%]", "%[%M%]", "%[%H%]", "%[TU NOW %Q %E%L%]", "%[%H AGN?%]",
    "%[%E%]", "%[TU %M%L%]", "%[AGN?%]", "%[CQ CQ CQ DE %M %M K%]", "%[%H DE %M ", "BTU %H DE %M K%]",
    "%H DE %M SK%]", "%[CQ %M %G%]", "%H %M %R", "%H %M R%R", "%N %N", "%M%M", "%%MM", "599 %N", "%G", "%E %E",
]
CONTEXTS = [
    ("K1ABC", "W9XYZ", 107, "FN42", -7, 0, ""),
    ("K1ABC", "W9XYZ", 1, "fn42ab", 5, 0, ""),
    ("K1ABC", "W9XYZ", 1234, "FN42", -15, 1, "1A EMA"),
    ("K1ABC", "W9XYZ", 5, "FN42", 0, 1, " 2d   wma "),
    ("K1ABC", "W9XYZ", 42, "FN42", 12, 2, "MA"),
    ("K1ABC", "W9XYZ", 42, "FN42", -30, 2, "DX"),
    ("K1ABC", "W9XYZ", 42, "FN42", -9, 2, "#"),
    ("M9PSY", "", 0, "", -10, 0, ""),
]


def esc(t):
    """As jtty_oracle reads it: backslash, newline, return, tab and NUL escaped."""
    return t.replace("\\", "\\\\").replace("\n", "\\n").replace("\r", "\\r").replace("\t", "\\t").replace("\x00", "\\0")


def main():
    out = []
    for t in texts():
        t = esc(t)
        out.append("P\t" + t)
        for profile in (0, 1, 2):
            for final in (0, 1):
                out.append(f"T\t{profile}\t{final}\t{t}")
    for nframes, rate, f0 in [(1, 12000, 1500.0), (1, 48000, 1500.0), (2, 48000, 1234.5), (3, 48000, 2700.0),
                              (1, 48000, 200.0)]:
        tones = "".join(rng.choice("0123") for _ in range(59 * nframes))
        out.append(f"W\t{tones}\t{f0}\t{rate}\t997")
    for m in MACROS:
        for c in CONTEXTS:
            out.append("M\t" + "\t".join([esc(m)] + [esc(str(x)) for x in c[:6]] + [esc(c[6])]))
    plain = [esc(t) for t in texts() if "%" not in t]
    for t in plain:
        for profile in (0, 1, 2):
            for final in (0, 1):
                out.append(f"H\t{profile}\t{final}\t0,0\t{t}")
    for t in plain[::3]:
        for open_ in ("40,0", "59,1", "61,0", "75,1", "80,0"):
            out.append(f"H\t{rng.choice((0, 2))}\t{rng.randint(0, 1)}\t{open_}\t{t}")
    for chain in range(300):
        words = []
        while sum(len(w) + 1 for w in words) < rng.choice((40, 120, 300)):
            words.append(random_text().split(" ")[0] or "X")
        text = " ".join(words) + " "
        # slices: whole words (live typing's commits), sometimes a half word (a pause), sometimes a line break
        slices, i = [], 0
        while i < len(text):
            j = text.find(" ", i) + 1 or len(text)
            if rng.random() < 0.3:
                j = text.find(" ", j) + 1 or len(text)
            if rng.random() < 0.1 and j - i > 2:
                j = i + rng.randint(1, j - i - 1)
            slices.append(text[i:j])
            i = j
        if chain % 10 == 0:
            slices.insert(len(slices) // 2, "\n")
        profile = rng.choice((0, 0, 1, 2))
        out.append(f"H\t{profile}\t0\t0,0\t{esc(slices[0])}")
        for k, sl in enumerate(slices[1:]):
            last = k == len(slices) - 2
            out.append(f"H\t{profile}\t{1 if last else 0}\tc\t{esc(sl.replace(chr(37), ''))}")
    print("\n".join(out))


main()
