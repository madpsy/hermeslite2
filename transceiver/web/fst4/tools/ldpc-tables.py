#!/usr/bin/env python3
"""src/fst4_ldpc_tables.inc from WSJT-X's (240,101) tables (lib/fst4/ldpc_240_101_parity.f90: Mn, Nm, nrw, ncw;
ldpc_240_101_generator.f90: g), its layout fst4w_ldpc_tables.inc's.

    tools/ldpc-tables.py WSJTX_DIR > src/fst4_ldpc_tables.inc
"""
import re
import sys

N, K, W = 240, 101, 6
M = N - K


def data(text, name):
    return [int(x) for x in re.findall(r"-?\d+", re.search(r"data\s+%s\s*/(.*?)/" % name, text, re.S).group(1))]


def table(kind, name, rows, across):
    print("static const %s = {" % kind.replace("NAME", name))
    for i in range(0, len(rows), across):
        print("    %s," % ", ".join(rows[i:i + across]))
    print("};")


lib = sys.argv[1] + "/lib/fst4/"
par, gen = (open(lib + "ldpc_240_101_%s.f90" % f).read() for f in ("parity", "generator"))
mn, nm, nrw = data(par, "Mn"), data(par, "Nm"), data(par, "nrw")
g = re.findall(r'"([0-9a-fA-F]{26})"', gen)
assert len(mn) == 3 * N and len(nm) == W * M and len(nrw) == M and len(g) == M
assert re.search(r"ncw\s*=\s*3\b", par)
print("// Made by tools/ldpc-tables.py from WSJT-X 567ad29ce's lib/fst4/ldpc_240_101_parity.f90 and")
print("// ldpc_240_101_generator.f90. Fortran's layout: Mn(3,240) and Nm(6,139) column by column, bits and checks counted")
print("// from 1 (0 past a check's nrw).")
print("static const int kNcw = 3;")
columns = lambda v, w: ["{%s}" % ", ".join(map(str, v[i:i + w])) for i in range(0, len(v), w)]
table("short NAME[%d][3]" % N, "kMn", columns(mn, 3), 6)
table("short NAME[%d][%d]" % (M, W), "kNm", columns(nm, W), 4)
table("unsigned char NAME[%d]" % M, "kNrw", list(map(str, nrw)), 30)
table("char* const NAME[%d]" % M, "kGen", ['"%s"' % s for s in g], 4)
