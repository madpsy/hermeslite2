#!/usr/bin/env python3
"""The cases js8_oracle.cpp is asked (cases.txt): messages of every kind to and from calls of every kind at each speed's
packing, frames of random bits read, checksums, calls. The same every time."""
import random

R = random.Random(8)
calls = ["K1ABC", "M0ABC", "2E0XYZ", "G4A", "3DA0AB", "3XY1A", "W1AW/P", "KN4CRD", "F/G4ABC", "VE3/LB9YHX", "K1ABC/QRP", "9A1AA", "E51WL",
         "EA8/DL1ABC/P", "VK9XX/MM", "R1ANT", "B7/BA7AA", "TM100ARC", "4U1UN", "A1A"]
groups = ["@ALLCALL", "@HB", "@JS8NET", "@DX/EU", "@SOTA", "@QRP", "@MYCLUB", "@A", "@RACES", "@GROUP/7", "@GHOSTNET"]
grids = ["IO91", "FN42", "EM73", "QF22", "AA00", "RR99", "JN58", "BL11", "IO91WM", "PF95"]
commands = ["SNR?", "?", "DIT DIT", "HEARING?", "GRID?", ">", "STATUS?", "STATUS", "HEARING", "MSG", "MSG TO:", "QUERY", "QUERY MSGS",
            "QUERY MSGS?", "QUERY CALL", "GRID", "INFO?", "INFO", "FB", "HW CPY?", "SK", "RR", "QSL?", "QSL", "CMD", "SNR", "NO", "YES", "73",
            "NACK", "ACK", "HEARTBEAT SNR", "AGN?", "HEARTBEAT", "CQ", "HB"]
texts = ["HELLO WORLD", "NAME IS JOHN QTH LONDON", "", " ", "  TWO SPACES", "73", "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789",
         "TNX FER CALL UR 599 5NN IN IO91", "RIG IS HL2 5W ANT DIPOLE UP 10M", "QTH ÅRHUS ÑANDÚ ¿QUÉ TAL?", "LINE ONE\nLINE TWO",
         "K1ABC W9XYZ RR73", "WX CLOUDY 12C, WIND NW 15KT; HUMIDITY 80%", "HTTP://EXAMPLE.COM/A?B=C&D=E", "XQZJK ZZZZ QQQQ WXYZ",
         "I CAN HEAR YOU FINE -12 DB HERE", "A", "E", "+05", "-31", "35", " SNR -10", "TEST!!! \"QUOTED\" (PARENS) [BRACKETS] {BRACES} <ANGLES>",
         "THIS IS A MUCH LONGER MESSAGE THAT TAKES MANY FRAMES TO SEND, SO THAT THE LAST AND FIRST ARE FAR APART. " * 3,
         "1234567890 " * 6, "\\ BACKSLASH ~ TILDE ^ CARET _ UNDERSCORE ` TICK", "@ALLCALL ANY COPY", "M0ABC>K1ABC HELLO", "MSG TO:K1ABC HI",
         "QRT CU AGN SOON DR OM ES GL", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖØÙÚÛÜÝÞ¡¿"]
hails = ["CQ CQ CQ", "CQ CQ CQ IO91", "CQ DX FN42", "CQ QRP", "CQ CONTEST EM73", "CQ FIELD", "CQ FD QF22", "CQ CQ JN58", "CQ", "CQ IO91", "HB", "HB IO91",
         "HEARTBEAT", "HEARTBEAT FN42", "@HB HEARTBEAT FN42", "@ALLCALL CQ CQ CQ IO91", "@ALLCALL HB", "HEARTBEAT SNR +05", "CQX", "CQ TEST DE K1ABC", "HBX",
         "CQ CQ CQX", "CQ IO91WM", " CQ DX", "CQ CQ CQ IO91 MORE TEXT", "@HB HELLO"]


def esc(s):
    return s.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t")


out = []
submodes = [0, 1, 2, 4, 8]


def b(call, grid, to, ident, sub, text):
    out.append("\t".join(["B", call, grid, to, str(ident), "0", str(sub), esc(text)]))


for h in hails:
    for c in ["M0ABC", "F/G4ABC", "W1AW/P"]:
        for to in ["", "K1ABC"]:
            b(c, "IO91", to, 1, 0, h)
for cmd in commands:
    for to in ["K1ABC", "W1AW/P", "VE3/LB9YHX", "@ALLCALL", "@MYCLUB", "@SOTA"]:
        for me in ["M0ABC", "F/G4ABC"]:
            for tail in ["", " ", " HELLO THERE", " +05", " -7", " 31 X", "99", "\nX"]:
                sp = "" if cmd in "?>" else " "
                b(me, "JN58", "", 1, R.choice(submodes), to + sp + cmd + tail)
for t in texts:
    for to in ["", "K1ABC", "@ALLCALL", "F/G4ABC"]:
        for ident in [0, 1]:
            b("M0ABC", "IO91", to, ident, 0, t)
            b("M0ABC", "IO91", to, ident, R.choice(submodes[1:]), t)
    b("K1ABC/QRP", "FN42", "", 1, 0, t)
    b("K1ABC/QRP", "FN42", "G4A", 1, 1, t)
for me in calls:
    # (longer than JS8 has room for: refused before it gets here)
    if me == "EA8/DL1ABC/P":
        continue
    for to in calls + groups:
        g = R.choice(grids)
        b(me, g, "", 1, R.choice(submodes), f"{to} {R.choice(commands)} {R.choice(texts)}")
        b(me, g, to, 1, R.choice(submodes), R.choice(texts))
        b(me, g, "", 1, 0, f"{me}: {to} {R.choice(commands)}")
        b(me, g, "", 1, 0, f"`{to} {g}")
        b(me, g, "", 1, 0, f"`{to} {R.choice(commands)} {R.randint(-40, 40)}")
words = [w.strip() for w in open(__file__.rsplit("/", 2)[0] + "/data/words.txt", encoding="utf-8")]
words = [w for w in words if w and "\\" not in w and w != "ROSIDS" and all(ord(c) >= 32 for c in w)]
for _ in range(500):
    n = R.randint(1, 14)
    # (common words more than rare ones, and made-up ones)
    pick = lambda: words[int(len(words) * R.random() ** 4)] if R.random() < 0.9 else "".join(R.choice("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.,?!-+/") for _ in range(R.randint(1, 9)))
    b("M0ABC", "IO91", R.choice(["", "", "K1ABC"]), 0, R.choice(submodes), " ".join(pick() for _ in range(n)))
A = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-+"
for i in range(4000):
    s = "".join(R.choice(A) for _ in range(12))
    # (each kind as often: the first three bits)
    v = A.index(s[0]) & 7 | (i % 8) << 3
    out.append(f"D\t{A[v]}{s[1:]}\t{R.choice([0, 1, 2, 3, 0, 4, 7])}")
for s in ["+" * 12, "0" * 12, "V" + "+" * 11, "W" + "+" * 11, "U" + "+" * 11, "l" + "+" * 11]:
    out += [f"D\t{s}\t0", f"D\t{s}\t4"]
for t in texts + ["HELLO", "ÅÄÖ"]:
    out.append("K\t" + esc(t))
pieces = ["K", "1", "9", "A", "/", "P", "@", "2E0", "3DA0", "3X", "Q", "7Z", "ABC", "00"]
for c in calls + groups + ["", "RR73", "HELLO", "599", "IO91", "73", "AB/CD", "@ALLCALL/P", "@X/1", "@@", "1234567890", "ABC123DEF456", "A/B/C", "//", "/K1ABC", "K1ABC/", "K1ABC/PM"]:
    out.append("C\t" + c)
for _ in range(1500):
    c = "".join(R.choice(pieces) for _ in range(R.randint(1, 5)))
    # (varicode.cpp looks past the end of this one)
    if c.removesuffix("/P") != "3X":
        out.append("C\t" + c)
print("\n".join(out))
