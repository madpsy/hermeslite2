#!/usr/bin/env python3
"""Checks sim/tb_us.v's datagrams: KOD1/KOW2 headers, lengths, consecutive words, consistent ADC status fields."""
import struct, sys
dgs, cur = [], []
for l in open(sys.argv[1] if len(sys.argv) > 1 else 'us_bytes.txt'):
    l = l.strip()
    if l == '--':
        dgs.append(bytes(cur)); cur = []
    elif l:
        cur.append(int(l, 16))
ok = True; nxt = None
for i, d in enumerate(dgs):
    mg, seq, first, plen = struct.unpack_from('<4sIHH', d, 0)
    m2, fseq, win, st, idx, nw = struct.unpack_from('<4sIIIII', d, 12)
    words = struct.unpack_from(f'<{nw}I', d, 36)
    good = (mg == b'KOD1' and m2 == b'KOW2' and first == 0 and plen == len(d) - 12 == 24 + 4 * nw and
            all(words[k] == words[0] + k for k in range(nw)) and (nxt is None or words[0] == nxt) and
            ((st, win) == (0, 0) or ((st >> 16) - (st & 0xffff) == 0x3 - 0x123 and win - 77 == (st & 0xffff) - 0x123)))
    nxt = words[-1] + 1
    ok &= good
    print(f'dg {seq}: {len(d)} bytes, fseq {fseq} idx {idx} nw {nw} words {words[0]:#x}.. win {win} stat {st:#010x} '
          f'{"ok" if good else "BAD"}')
print('PASS' if ok else 'FAIL')
