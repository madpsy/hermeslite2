#!/usr/bin/env python3
"""Decode the gateware's stream-FIFO words (as dumped by sim/tb_radio.v) and check them.

DDC mode: kiwi-offload groups (16 words): markers, SYNCs and data groups, decoded the way kiwi-offload's client
does (field 2k = Q, 2k+1 = I, value = mantissa << e). Prints each DDC's marker, rate and strongest tones.
Wideband mode (--wb): blocks of 2 descriptor words + B-bit sample pairs (real ADC samples).
"""
import sys, numpy as np

MB = {0: 12, 1: 10, 2: 8, 3: 14, 4: 16}
GS = {0: 21, 1: 25, 2: 31, 3: 18, 4: 15}

def bits_of(words):
    return ''.join(f'{w:032b}' for w in words)

def sext(v, b):
    return v - (1 << b) if v & (1 << (b - 1)) else v

def decode_ddc(words):
    ddc = {}
    for g0 in range(0, len(words) - 15, 16):
        g = words[g0:g0 + 16]
        tag, e = g[0] >> 28, (g[0] >> 24) & 15
        d = ddc.setdefault(tag, {'iq': [], 'cfg': None, 'markers': 0, 'syncs': [], 'groups': 0})
        if e == 15:
            cfg = ((g[0] & 0xffff) << 8) | (g[1] >> 24) | (((g[1] >> 16) & 1) << 24)
            d['cfg'] = cfg; d['markers'] += 1; d['tick'] = ((g[1] & 0xffff) << 32) | g[2]
            d['epoch'] = (g[0] >> 16) & 0xff
            continue
        if e == 14:
            d['syncs'].append((g[0] & 0xffff, d['groups']))
            continue
        mc = (d['cfg'] >> 19) & 7 if d['cfg'] is not None else 0
        m, s = MB[mc], GS[mc]
        b = bits_of(g)[8:]
        for k in range(s):
            q = sext(int(b[2*k*m:(2*k+1)*m], 2), m) << e
            i = sext(int(b[(2*k+1)*m:(2*k+2)*m], 2), m) << e
            d['iq'].append(complex(i, q))
        d['groups'] += 1
    return ddc

def tones(x, fs, n=3):
    x = np.asarray(x); x = x[len(x)//4:]          # skip the start-up transient
    w = np.hanning(len(x)); X = np.fft.fftshift(np.fft.fft(x * w)) / w.sum()
    f = np.fft.fftshift(np.fft.fftfreq(len(x), 1 / fs))
    p = 20 * np.log10(np.abs(X) + 1e-12)
    idx = np.argsort(p)[::-1]
    out = []
    for j in idx:
        if all(abs(f[j] - f0) > fs / len(x) * 4 for f0, _ in out): out.append((f[j], p[j]))
        if len(out) == n: break
    return out, len(x)

def main():
    lines = [l.strip() for l in open(sys.argv[1]) if l.strip()]
    bad = [(k, l) for k, l in enumerate(lines) if 'x' in l or 'z' in l]
    if bad: print(f'{len(bad)} words with X/Z (taken as 0), first: {bad[:4]}')
    words = [int(l.replace('x', '0').replace('z', '0'), 16) for l in lines]
    if '--wb' in sys.argv:
        k, blocks, iq = 0, 0, []
        ticks = []
        def nwords(k):
            bits = (words[k+1] >> 16) & 0xff
            if bits not in (8, 10, 11, 12) or (words[k+1] >> 26): return None
            return (448 if bits == 12 else 512) * 2 * bits // 32
        # skip whatever came before the first block (DDC groups from before the mode switch): a descriptor whose
        # successor is one too
        while k + 2 < len(words):
            nw = nwords(k)
            if nw and k + 2 + nw + 2 <= len(words) and nwords(k + 2 + nw): break
            k += 1
        if k: print(f'skipped {k} words before the first block')
        while k + 2 <= len(words):
            t = words[k] | ((words[k+1] & 0xffff) << 32); bits = (words[k+1] >> 16) & 0xff
            real = bool((words[k+1] >> 25) & 1)
            nsamp = 448 if bits == 12 else 512; nw = nsamp * 2 * bits // 32
            if bits not in (8, 10, 11, 12): print('bad descriptor at', k); break
            if k + 2 + nw > len(words): break
            b = bits_of(words[k+2:k+2+nw])
            for s in range(nsamp):
                i = sext(int(b[2*s*bits:(2*s+1)*bits], 2), bits); q = sext(int(b[(2*s+1)*bits:(2*s+2)*bits], 2), bits)
                if real: iq += [i, q]
                else: iq.append(complex(i, q))
            ticks.append(t); k += 2 + nw; blocks += 1
        dt = np.diff(ticks)
        print(f'wideband ({"real" if real else "complex"}): {blocks} blocks, {len(iq)} samples, {bits} bits, '
              f'tick steps {set(dt.tolist())}')
        tl, n = tones(np.array(iq, dtype=complex), 76.8e6 if real else 38.4e6, 4)
        for f, p in tl: print(f'  tone {f/1e6:+.4f} MHz  {p:6.1f} dB(FS={20*np.log10(2**(bits-1)):.1f})')
        return
    for tag, d in sorted(decode_ddc(words).items()):
        cfg = d['cfg']
        if cfg is None: print(f'DDC {tag}: no marker'); continue
        R = (cfg & 0x1ff) | (((cfg >> 24) & 1) << 9)
        if R == 0 or not d['groups']:
            print(f'DDC {tag}: markers {d["markers"]}, cfg {cfg:#09x}, no data'); continue
        fs = 76.8e6 / (2 * R)
        print(f'DDC {tag}: markers {d["markers"]} epoch {d.get("epoch")} cfg {cfg:#09x} R {R} fs {fs/1e3:.1f} kHz '
              f'bits {MB[(cfg>>19)&7]} groups {d["groups"]} samples {len(d["iq"])} syncs {d["syncs"][:3]}')
        if len(d['iq']) > 256:
            tl, n = tones(d['iq'], fs)
            for f, p in tl: print(f'    tone {f/1e3:+9.3f} kHz  {p:6.1f} dB (16-bit FS = 90.3)')
if __name__ == '__main__':
    main()
