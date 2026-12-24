#!/usr/bin/env python3
"""Packs the ionospheric and noise coefficients into maps.bin (see NOTICE.txt for where they come from).

    pack.py ITSHFBC/coeffs "P1239-3 Decile Factors.txt" maps.bin

maps.bin, little-endian, nothing between the parts:
  f32 [12 months][R12 0, 100][76][13]   foF2 (CCIR, Oslo 1966): a value for each geographic function and time harmonic
  f32 [12 months][R12 0, 100][49][9]    M(3000)F2, the same way
  then for each quarter (December-February, March-May, June-August, September-November), Recommendation P.372's noise:
  f32 [6 time blocks][16][29]           1 MHz atmospheric noise's Fourier coefficients (FAKP)
  f32 [6][2]                            and its linear part (FAKABP)
  f32 [5][12][5]                        the deciles and their deviations against frequency (DUD)
  f32 [12][14]                          the noise against frequency (FAM)
  u8  [lower, upper][winter, equinox, summer][R12 < 50, 50-100, > 100][19 latitudes, 0 to 90][24 local hours]
                                        P.1239's Tables 2 and 3 (foF2's decile factors), in hundredths
"""
import re
import struct
import sys


def numbers(line):
    # (the columns are of fixed width, with nothing between them when a number is negative)
    return [float(x) for x in re.findall(r"-?\d*\.\d+E[+-]\d\d|\d+", line)]


def sections(path):
    out, name = {}, None
    for line in open(path, errors="replace").read().replace("\x1a", "").splitlines():
        m = re.match(r"^([A-Z][A-Z0-9]*)\(([\d,]+)\)", line)
        if m or re.match(r"^[A-Z]", line):
            name = m and m.group(1)
            out[name] = []
        elif name:
            out[name] += numbers(line)
    return out


def main(coeffs, deciles, target):
    fof2, month = [], None
    for line in open(f"{coeffs}/fof2CCIR.asc").read().splitlines()[1:]:
        if line.startswith("month="):
            fof2.append([])
        else:
            fof2[-1] += numbers(line)
    months = [sections(f"{coeffs}/coeff{m:02}.asc") for m in range(1, 13)]
    assert len(fof2) == 12 and all(len(f) == 2 * 76 * 13 for f in fof2)
    assert all(m["IKIM"][30:50] == [11, 35, 53, 63, 67, 69, 71, 73, 75, 6, 6, 22, 34, 40, 44, 46, 48, 48, 48, 4] for m in months)
    out = b""
    for f in fof2:
        out += struct.pack("<1976f", *f)
    for m in months:
        assert len(m["XFM3CF"]) == 2 * 49 * 9
        out += struct.pack("<882f", *m["XFM3CF"])
    noise = []
    for m in months:
        n = m["FAKP"] + m["FAKABP"] + m["DUD"] + m["FAM"]
        assert (len(m["FAKP"]), len(m["FAKABP"]), len(m["DUD"]), len(m["FAM"])) == (2784, 12, 300, 168)
        noise.append(struct.pack("<3264f", *n))
    for q in range(4):
        # (the noise is the same through a quarter)
        assert noise[(3 * q + 11) % 12] == noise[3 * q] == noise[3 * q + 1]
        out += noise[3 * q]
    rows = []
    for line in open(deciles, encoding="latin1").read().splitlines():
        m = re.match(r"^\s*(\d+)\D?((?:\s+\d\.\d+){24})\s*$", line)
        if m:
            rows.append((int(m.group(1)), [round(float(x) * 100) for x in m.group(2).split()]))
    assert len(rows) == 2 * 3 * 3 * 19, len(rows)
    for t in range(18):
        table = rows[19 * t : 19 * t + 19]
        assert [r[0] for r in table] == list(range(90, -1, -5))
        for r in reversed(table):
            out += bytes(r[1])
    open(target, "wb").write(out)


main(*sys.argv[1:])
