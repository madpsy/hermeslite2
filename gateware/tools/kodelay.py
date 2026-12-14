#!/usr/bin/env python3
"""The DDC filter delay from the impulse simulation (sim/run.sh 2): for every DDC, sample k after its reset release
(marker tick t_rel) is the ADC signal at tick t_rel + 2 R k + C(R). Prints C for each R and the fit C = c0 + c1 R,
in the simulation's ticks (the DUT's input; the hardware's ADC pipeline and input registers come on top)."""
import sys
import numpy as np
from kodecode import MB, GS, bits_of, sext

IMP, IMP0 = 12061, 60000            # as sim/tb_radio.v mode 2


def decode(words):
    ddc = {}
    for g0 in range(0, len(words) - 15, 16):
        g = words[g0:g0 + 16]
        tag, e = g[0] >> 28, (g[0] >> 24) & 15
        d = ddc.setdefault(tag, {'iq': [], 'cfg': None})
        if e == 15:
            d['cfg'] = ((g[0] & 0xffff) << 8) | (g[1] >> 24) | (((g[1] >> 16) & 1) << 24)
            d['tick'] = ((g[1] & 0xffff) << 32) | g[2]
            d['iq'] = []                    # k counts from the last release
            continue
        if e == 14 or d['cfg'] is None:
            continue
        mc = (d['cfg'] >> 19) & 7
        m, s = MB[mc], GS[mc]
        b = bits_of(g)[8:]
        for k in range(s):
            q = sext(int(b[2*k*m:(2*k+1)*m], 2), m) << e
            i = sext(int(b[(2*k+1)*m:(2*k+2)*m], 2), m) << e
            d['iq'].append(complex(i, q))
    return ddc


def main():
    global IMP
    args = sys.argv[1:]
    if '--imp' in args:
        i = args.index('--imp'); IMP = int(args[i + 1]); del args[i:i + 2]
    words = [int(l, 16) for l in open(args[0] if args else 'words.txt') if l.strip() and 'x' not in l]
    rs, cs = [], []
    for tag, d in sorted(decode(words).items()):
        if d['cfg'] is None or not d['iq']:
            continue
        cfg = d['cfg']
        R = (cfg & 0x1ff) | (((cfg >> 24) & 1) << 9)
        y = np.array(d['iq'])
        y = y * np.exp(-1j * np.angle(y[np.argmax(abs(y))]))       # (the mixer's constant phase)
        y = y.real
        k = np.arange(len(y))
        t_k = d['tick'] + 2 * R * k                                   # + C
        half = (24 * R + 300) // (2 * R) + 1                          # half the impulse response, in samples
        est = []
        for n in range(IMP0, int(t_k[-1]), IMP):
            tau = n + 1                                               # the DUT's tick of the impulse
            # its response: the largest sample between this impulse and the next (delayed by ~20 R ticks)
            near = np.nonzero((t_k >= tau) & (t_k < tau + IMP))[0]
            if len(near) == 0:
                continue
            kp = near[np.argmax(abs(y[near]))]
            if kp - half < 0 or kp + half >= len(y) or abs(y[kp]) < 20:
                continue
            sel = slice(kp - half, kp + half + 1)
            est.append((t_k[sel] - tau, y[sel]))                      # the response at these offsets from the impulse
        if not est:
            continue
        # every impulse falls at another phase of the 2R sample grid: together they sample the response densely. It is
        # symmetric about its centre x0 (CIC and FIR are linear phase), so sample k is the signal at T_k - x0: C = -x0
        x = np.concatenate([e[0] for e in est]).astype(float)
        v = np.concatenate([e[1] for e in est])
        o = np.argsort(x); x, v = x[o], v[o]
        def asym(c):
            m = (2 * c - x >= x[0]) & (2 * c - x <= x[-1])
            return ((v[m] - np.interp(2 * c - x[m], x, v)) ** 2).sum() / max(m.sum(), 1)
        c0 = x[np.argmax(v)]
        grid = np.arange(c0 - 2 * R, c0 + 2 * R, 0.25)
        c = grid[np.argmin([asym(g) for g in grid])]
        print(f'DDC {tag}: R {R}: C = {-c:.2f} ticks ({len(est)} impulses, {len(x)} points)')
        rs.append(R); cs.append(-c)
    if len(rs) >= 2:
        c1, c0 = np.polyfit(rs, cs, 1)
        res = np.array(cs) - (c0 + c1 * np.array(rs))
        print(f'C(R) = {c0:.2f} + {c1:.3f} R   (residuals {np.round(res, 2).tolist()})')


if __name__ == '__main__':
    main()
