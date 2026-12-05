#!/usr/bin/env python3
"""kotest: test client for the HL2 kiwi-offload receive gateware (this repo's gateware/).

Talks to the radio directly over UDP: discovery, configuration (commands to port 1025), start/stop, and the data
stream (KOD1 datagrams carrying KOW2 DDC frames or HLW1 wideband blocks). It is a test and measurement tool, not the
kiwi-offload relay.

  kotest.py [--ip IP] info
  kotest.py [--ip IP] ddc [--lna dB] [--secs S] CH...
        CH = n:freq_MHz[:r2[:bits]], e.g. 0:7.074:20:16. Output rate 768 kHz / r2 (r2 = 1..20), bits 8/10/12/14/16.
        Prints each DDC's rate, drops, level and strongest tones.
  kotest.py [--ip IP] ft8 [--lna dB] [--slots N] [--out DIR] FREQ_MHz...
        One DDC per FT8 dial frequency (38.4 kS/s, 16 bits), N whole 15 s slots, written as 12 kHz WAV files
        (USB audio, as a receiver tuned to the dial frequency would give) for an FT8 decoder such as jt9 -8.
  kotest.py [--ip IP] wb [--lna dB] [--bits B] [--wbgain G] [--secs S] [--ft8 FREQ_MHz --out DIR]
        Wideband mode: the ADC's 76.8 MS/s real samples. Prints the data rate, losses, ADC level and the spectrum's
        strongest peaks; with --ft8, also extracts one 15 s FT8 slot at that dial frequency from the capture.

Copyright (c) 2026 madpsy. GPL v3 or later.
"""
import argparse, math, os, socket, struct, sys, time, wave
import numpy as np

FS = 76.8e6
MBITS = {0: 12, 1: 10, 2: 8, 3: 14, 4: 16}
GSIZE = {0: 21, 1: 25, 2: 31, 3: 18, 4: 15}
MCODE = {v: k for k, v in MBITS.items()}
WBCODE = {11: 0, 10: 1, 8: 2, 12: 3}


class Radio:
    def __init__(self, ip):
        self.ip = ip
        self.s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        for sz in (8 << 20, 7 << 20, 4 << 20, 2 << 20):
            try:
                self.s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, sz); break
            except OSError:
                pass
        self.s.bind(('0.0.0.0', 0))

    def discover(self, timeout=1.0):
        self.s.sendto(b'\xef\xfe\x02' + bytes(60), (self.ip, 1024))
        self.s.settimeout(timeout)
        end = time.time() + timeout
        while time.time() < end:
            try:
                d, a = self.s.recvfrom(2048)
            except socket.timeout:
                break
            if a[0] == self.ip and d[:2] == b'\xef\xfe' and d[2] in (2, 3):
                return d
        return None

    def cmd(self, addr, data):
        pkt = bytes([0xef, 0xfe, 0x05, 0x7f, (addr & 0x3f) << 1]) + (data & 0xffffffff).to_bytes(4, 'big')
        self.s.sendto(pkt + bytes(60 - len(pkt)), (self.ip, 1025))
        time.sleep(0.002)

    def run(self, on):
        # bit 0: run; bit 7: watchdog off (no keepalive packets needed)
        self.s.sendto(b'\xef\xfe\x04' + bytes([0x81 if on else 0x00]) + bytes(60), (self.ip, 1024))
        time.sleep(0.01)

    def lna(self, db):
        g = max(-12, min(48, int(round(db)))) + 12
        self.cmd(0x0a, 0x40 | g)

    def ddc(self, n, f, r2=20, bits=16, enable=True):
        self.cmd(0x20 + n, int(round(f / FS * 2 ** 32)) & 0xffffffff)
        shift = math.ceil(4 * math.log2(r2)) if r2 > 1 else 0
        self.cmd(0x31, (n << 28) | (shift << 8) | r2)
        R = 50 * r2
        cfg = (R & 0x1ff) | (((R >> 9) & 1) << 24) | ((1 << 22) if enable else 0) | (MCODE[bits] << 19)
        self.cmd(0x30, (n << 28) | cfg)

    def wideband(self, on, bits=11, gain=0):
        self.cmd(0x32, (1 if on else 0) | (WBCODE[bits] << 1) | ((gain & 7) << 4))


def disc_info(d):
    mac = ':'.join(f'{b:02x}' for b in d[3:9])
    return (f'status {"running" if d[2] == 3 else "idle"}, MAC {mac}, gateware {d[9]}.{d[21]}, board {d[10]}, '
            f'receivers {d[19]}')


# ------------------------------------------------------------------------------------------------ DDC stream
class DDCStream:
    """Decodes KOW2 frames into per-DDC sample arrays, checking continuity."""

    def __init__(self):
        self.mc = {}            # DDC -> mantissa code (from its marker)
        self.cfg = {}
        self.markers = {}
        self.x = {}             # DDC -> list of complex arrays
        self.n = {}             # DDC -> samples so far
        self.groups = {}        # DDC -> data groups since its marker
        self.sync_bad = {}      # DDC -> SYNCs whose group number disagreed (groups dropped in the radio)
        self.times = {}         # DDC -> list of (arrival time, samples so far)
        self.dg = 0; self.dg_lost = 0; self.last_seq = None; self.next_idx = None; self.words_lost = 0
        self.adc = AdcStat()
        self.bad_groups = 0

    def datagram(self, d, t):
        if len(d) < 36 or d[:4] != b'KOD1' or d[12:16] != b'KOW2':
            return
        seq, = struct.unpack_from('<I', d, 4)
        st, idx, nw = struct.unpack_from('<III', d, 24)
        self.adc.add(st)
        if self.last_seq is not None and seq != (self.last_seq + 1) & 0xffffffff:
            self.dg_lost += (seq - self.last_seq - 1) & 0xffffffff
        if self.next_idx is not None and idx != self.next_idx:
            self.words_lost += (idx - self.next_idx) & 0xffffffff
        self.last_seq, self.next_idx = seq, (idx + nw) & 0xffffffff
        self.dg += 1
        w = np.frombuffer(d, '<u4', nw, 36)
        g = w.reshape(-1, 16)
        tag = g[:, 0] >> 28
        e = (g[:, 0] >> 24) & 15
        touched = set()
        # in order: runs of data groups, each followed by a marker or SYNC
        sp = list(np.nonzero(e >= 14)[0]) + [len(g)]
        k0 = 0
        for k in sp:
            if k > k0:
                self._data(g[k0:k], tag[k0:k], e[k0:k], touched)
            if k < len(g):
                self._special(g[k], int(tag[k]), int(e[k]))
            k0 = k + 1
        for ddc in touched:
            self.times.setdefault(ddc, []).append((t, self.n[ddc]))

    def _special(self, gk, ddc, e):
        w0 = int(gk[0])
        if e == 15:
            w1 = int(gk[1])
            cfg = ((w0 & 0xffff) << 8) | (w1 >> 24) | (((w1 >> 16) & 1) << 24)
            if (cfg >> 19) & 7 not in MBITS or any(int(x) for x in gk[3:]):
                self.bad_groups += 1                    # not a marker: the stream is out of step
                return
            self.cfg[ddc] = cfg; self.mc[ddc] = (cfg >> 19) & 7
            self.markers[ddc] = self.markers.get(ddc, 0) + 1; self.groups[ddc] = 0
        elif self.groups.get(ddc) is not None:
            if (w0 & 0xffff) != self.groups[ddc] & 0xffff:
                self.sync_bad[ddc] = self.sync_bad.get(ddc, 0) + 1
            self.groups[ddc] = w0 & 0xffff

    def _data(self, g, tag, e, touched):
        for ddc in np.unique(tag):
            ddc = int(ddc)
            if ddc not in self.mc:
                continue
            sel = tag == ddc
            m, S = MBITS[self.mc[ddc]], GSIZE[self.mc[ddc]]
            gg = np.ascontiguousarray(g[sel])
            b = np.unpackbits(gg.astype('>u4').view(np.uint8), axis=1)[:, 8:8 + 2 * S * m]
            v = b.reshape(len(gg), 2 * S, m).astype(np.int64) @ (1 << np.arange(m - 1, -1, -1))
            v = np.where(v >= 1 << (m - 1), v - (1 << m), v) << e[sel].astype(np.int64)[:, None]
            x = (v[:, 1::2] + 1j * v[:, 0::2]).astype(np.complex64).ravel()
            self.x.setdefault(ddc, []).append(x)
            self.n[ddc] = self.n.get(ddc, 0) + len(x)
            self.groups[ddc] = self.groups.get(ddc, 0) + len(gg)
            touched.add(ddc)

    def samples(self, ddc):
        return np.concatenate(self.x[ddc]) if self.x.get(ddc) else np.zeros(0, np.complex64)

    def rate(self, ddc):
        R = (self.cfg[ddc] & 0x1ff) | (((self.cfg[ddc] >> 24) & 1) << 9)
        return FS / (2 * R)

    def t0(self, ddc):
        """Arrival-time estimate of the DDC's sample 0: the least-delayed datagram."""
        fs = self.rate(ddc)
        return min(t - n / fs for t, n in self.times[ddc])


class AdcStat:
    """The radio's ADC status words: clipped samples (a wrapping 16-bit count) and the last 0.85 ms window's peak."""

    def __init__(self):
        self.last = None; self.clips = 0; self.peak = 0; self.n = 0

    def add(self, st):
        tot, pk = st >> 16, st & 0x7ff
        if self.last is not None:
            self.clips += (tot - self.last) & 0xffff
        self.last = tot; self.peak = max(self.peak, pk); self.n += 1

    def __str__(self):
        if not self.n:
            return 'ADC status: none'
        return (f'ADC status: peak {self.peak / 2047 * 100:.1f} % of full scale '
                f'({20 * math.log10(max(self.peak, 1) / 2047):.1f} dBFS), {self.clips} clipped samples')


def receive(r, secs, handler):
    """Capture for `secs` (a tight loop, so the socket never overflows), then hand each datagram to `handler`."""
    r.s.settimeout(0.5)
    end = time.time() + secs
    got = []
    while True:
        try:
            d, a = r.s.recvfrom(2048)
        except socket.timeout:
            if time.time() > end: break
            continue
        t = time.time()
        if a[0] == r.ip and a[1] == 1024:
            got.append((d, t))
        if t > end:
            break
    el = (got[-1][1] - got[0][1]) if len(got) > 1 else 0.0
    for d, t in got:
        handler(d, t)
    return el


def tones(x, fs, n=4, real=False):
    x = np.asarray(x)
    w = np.blackman(len(x))
    if real:
        X = np.fft.rfft(x * w) / w.sum(); f = np.fft.rfftfreq(len(x), 1 / fs)
    else:
        X = np.fft.fftshift(np.fft.fft(x * w)) / w.sum(); f = np.fft.fftshift(np.fft.fftfreq(len(x), 1 / fs))
    p = 20 * np.log10(np.abs(X) + 1e-12)
    out = []
    for j in np.argsort(p)[::-1]:
        if all(abs(f[j] - f0) > fs / len(x) * 8 for f0, _ in out):
            out.append((f[j], p[j]))
        if len(out) == n:
            break
    return out, float(np.median(p))


def setup(r, a):
    d = r.discover()
    if d is None:
        sys.exit(f'no discovery reply from {a.ip} (is another program streaming from it?)')
    print(disc_info(d))
    r.run(False)
    r.wideband(False)
    for n in range(15):
        r.ddc(n, 0.0, 20, 16, enable=False)
    r.lna(a.lna)


def cmd_ddc(r, a):
    setup(r, a)
    chans = []
    for c in a.ch:
        p = c.split(':')
        n, f = int(p[0]), float(p[1]) * 1e6
        r2 = int(p[2]) if len(p) > 2 else 20
        bits = int(p[3]) if len(p) > 3 else 16
        r.ddc(n, f, r2, bits); chans.append((n, f, r2, bits))
    st = DDCStream()
    r.run(True)
    try:
        el = receive(r, a.secs, st.datagram)
    finally:
        r.run(False)
    print(f'{st.dg} datagrams in {el:.1f} s, {st.dg_lost} lost, {st.words_lost} words missing')
    print(st.adc)
    for n, f, r2, bits in chans:
        x = st.samples(n)
        if n not in st.cfg or len(x) == 0:
            print(f'DDC {n}: no data'); continue
        fs = st.rate(n)
        lvl = 20 * np.log10(np.sqrt(np.mean(np.abs(x[len(x) // 10:]) ** 2)) / 32768 + 1e-12)
        print(f'DDC {n:2d} {f/1e6:9.4f} MHz  {fs/1e3:6.1f} kS/s {bits:2d} bits: {len(x)} samples '
              f'({len(x)/el/fs*100:.1f} % of {fs*el:.0f}), markers {st.markers.get(n, 0)}, '
              f'SYNC mismatches {st.sync_bad.get(n, 0)}, rms {lvl:.1f} dBFS')
        if len(x) > 4096:
            tl, med = tones(x[len(x) // 10:], fs)
            print('        peaks: ' + ', '.join(f'{f0/1e3:+.2f} kHz {p - 20*np.log10(32768):.1f} dBFS'
                                            for f0, p in tl) + f'  (median bin {med - 20*np.log10(32768):.1f} dBFS)')


def usb_wav(x, fs, path, secs=15.0, rate=12000):
    """USB audio of complex baseband x (dial at 0 Hz): keep 0..rate/2, real output at `rate`."""
    N = int(round(secs * fs)); M = int(round(secs * rate))
    X = np.fft.fft(x[:N].astype(np.complex128))
    Y = X[:M // 2 + 1] * (M / (2.0 * N))
    Y[:int(100 * secs)] = 0                  # below 100 Hz
    y = np.fft.irfft(Y, M)
    y *= 0.1 * 32767 / (np.sqrt(np.mean(y ** 2)) + 1e-12)
    pcm = np.clip(np.round(y), -32767, 32767).astype('<i2')
    with wave.open(path, 'wb') as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate); w.writeframes(pcm.tobytes())


def cmd_ft8(r, a):
    setup(r, a)
    freqs = [float(f) * 1e6 for f in a.freq]
    for n, f in enumerate(freqs):
        r.ddc(n, f, 20, 16)
    os.makedirs(a.out, exist_ok=True)
    now = time.time()
    first = (math.floor(now / 15) + 1) * 15
    if first - now < 1.0:
        first += 15
    end = first + 15 * a.slots + 1.0
    print(f'capturing {a.slots} slot(s) from {time.strftime("%H:%M:%S", time.gmtime(first))} UTC '
          f'on {", ".join(f"{f/1e6:.3f}" for f in freqs)} MHz')
    st = DDCStream()
    r.run(True)
    try:
        receive(r, end - time.time(), st.datagram)
    finally:
        r.run(False)
    print(f'{st.dg} datagrams, {st.dg_lost} lost, {st.words_lost} words missing')
    for n, f in enumerate(freqs):
        x = st.samples(n); fs = st.rate(n); t0 = st.t0(n)
        for k in range(a.slots):
            ts = first + 15 * k
            i0 = int(round((ts - t0) * fs))
            if i0 < 0 or i0 + 15 * fs > len(x):
                print(f'DDC {n}: slot {k} not fully captured'); continue
            name = os.path.join(a.out, time.strftime('%y%m%d_%H%M%S', time.gmtime(ts)) + f'_{f/1e3:.0f}k.wav')
            usb_wav(x[i0:], fs, name)
            print('wrote', name)


# ------------------------------------------------------------------------------------------------ wideband
def cmd_wb(r, a):
    setup(r, a)
    r.wideband(True, a.bits, a.wbgain)
    S = 448 if a.bits == 12 else 512
    nw = S * 2 * a.bits // 32
    dlen = 12 + 24 + 4 * nw
    if a.ft8:
        now = time.time(); first = (math.floor(now / 15) + 1) * 15
        if first - now < 1.0: first += 15
        secs = first + 15.5 - now
    else:
        first, secs = None, a.secs
    cap = int(secs * FS / (2 * S) * 1.02) + 100
    buf = bytearray(cap * dlen)
    mv = memoryview(buf)
    tarr = np.zeros(cap)
    r.s.settimeout(0.5)
    k = 0; other = 0
    r.run(True)
    t_start = time.time(); end = t_start + secs
    try:
        while k < cap:
            try:
                n = r.s.recv_into(mv[k * dlen:(k + 1) * dlen])
            except socket.timeout:
                if time.time() > end: break
                continue
            if n != dlen:
                other += 1; continue
            if (k & 1023) == 0:
                tarr[k] = time.time()
                if tarr[k] > end: break
            k += 1
    finally:
        r.run(False); r.wideband(False)
    el = time.time() - t_start
    a8 = np.frombuffer(buf, np.uint8, k * dlen).reshape(k, dlen)
    hdr = a8[:, :36]
    seq = hdr[:, 4:8].copy().view('<u4').ravel()
    flags = hdr[:, 27]
    tick = (hdr[:, 20:28].copy().view('<u8').ravel()) & ((1 << 48) - 1)
    adc = AdcStat()
    for v in hdr[:, 16:20].copy().view('<u4').ravel()[::64]:
        adc.add(int(v))
    wseq = hdr[:, 28:32].copy().view('<u4').ravel()
    ok = (hdr[:, 12:16] == np.frombuffer(b'HLW1', np.uint8)).all(axis=1)
    lost = int(np.sum((np.diff(seq.astype(np.int64)) - 1) % (1 << 32))) if k > 1 else 0
    step = 2 * S
    tgap = np.diff(tick.astype(np.int64))
    print(f'{k} blocks in {el:.2f} s ({k * dlen * 8 / el / 1e6:.0f} Mbit/s of UDP payload), {other} other datagrams, '
          f'{np.sum(~ok)} bad headers')
    print(f'datagrams lost in the network/host: {lost};  blocks dropped in the radio (FIFO full): '
          f'{int(np.sum(flags & 1))} flagged, tick gaps {int(np.sum(tgap != step))} '
          f'(samples missing {int(np.sum(tgap[tgap != step] - step))})')
    print(f'sample rate from ticks: {(tick[-1] - tick[0] + step) / el / 1e6:.2f} MS/s of 76.8 (over the capture)')
    print(adc)

    def samples(b0, b1):
        w = a8[b0:b1, 36:].copy().view('<u4').astype('>u4')
        bits = np.unpackbits(w.view(np.uint8), axis=1)[:, :2 * S * a.bits]
        v = bits.reshape(-1, a.bits).astype(np.int32) @ (1 << np.arange(a.bits - 1, -1, -1)).astype(np.int32)
        return np.where(v >= 1 << (a.bits - 1), v - (1 << a.bits), v).astype(np.int16)

    # level and spectrum from a contiguous stretch
    nb = min(k, 2048)
    j0 = 0
    for j in range(max(0, k - nb)):
        if np.all(tgap[j:j + nb - 1] == step): j0 = j; break
    x = samples(j0, j0 + nb).astype(np.float64)
    fsb = 2 ** (a.bits - 1)
    print(f'ADC: peak {np.max(np.abs(x))/fsb*100:.1f} % of full scale, rms {20*np.log10(np.std(x)/fsb):.1f} dBFS '
          f'({np.std(x):.2f} LSB at {a.bits} bits)')
    L = 1 << 18
    segs = [x[i:i + L] for i in range(0, len(x) - L + 1, L)]
    w = np.blackman(L)
    P = np.mean([np.abs(np.fft.rfft(s * w)) ** 2 for s in segs], axis=0) / (w.sum() ** 2)
    f = np.fft.rfftfreq(L, 1 / FS)
    pd = 10 * np.log10(P / (fsb ** 2) + 1e-30)
    print(f'spectrum ({len(segs)} x {L} points, {FS/L:.0f} Hz bins), noise floor (median) {np.median(pd):.1f} dBFS/bin')
    for lo, hi in ((0.1e6, 2e6), (2e6, 10e6), (10e6, 20e6), (20e6, 30e6), (30e6, 38.4e6)):
        s = (f >= lo) & (f < hi)
        print(f'  {lo/1e6:4.1f}-{hi/1e6:4.1f} MHz: median {np.median(pd[s]):6.1f}, max {np.max(pd[s]):6.1f} dBFS/bin '
              f'at {f[s][np.argmax(pd[s])]/1e6:.4f} MHz')
    order = np.argsort(pd)[::-1]; pk = []
    for j in order:
        if f[j] < 0.1e6: continue
        if all(abs(f[j] - q) > 20e3 for q, _ in pk): pk.append((f[j], pd[j]))
        if len(pk) == 12: break
    print('  strongest: ' + ', '.join(f'{q/1e6:.3f} MHz {p:.0f}' for q, p in sorted(pk)))

    if a.ft8:
        fd = a.ft8 * 1e6
        # tick of the block containing the slot start, from the arrival times sampled every 1024 blocks
        tk = np.nonzero(tarr[:k])[0]
        off = np.min(tarr[tk] - (tick[tk] - tick[0]) / FS)            # arrival time of tick[0] (least delayed)
        t_tick0 = off
        need0 = tick[0] + int(round((first - t_tick0) * FS))
        j = int(np.searchsorted(tick, need0, 'right')) - 1
        if j < 0 or j >= k or tick[-1] + step - need0 < 15 * FS:
            print('FT8 slot not fully captured'); return
        D = 50
        out = []
        CH = 4096
        for b0 in range(j, k, CH):
            b1 = min(k, b0 + CH)
            xs = samples(b0, b1).astype(np.float32)
            n0 = tick[b0] - tick[0]
            nn = n0 + np.arange(len(xs), dtype=np.float64)
            lo = np.exp(-2j * np.pi * np.mod(fd / FS * nn, 1.0)).astype(np.complex64)
            y = (xs * lo)
            y = y[:len(y) // D * D].reshape(-1, D).mean(axis=1)
            out.append(y)
            if tick[b1 - 1] - need0 > 15.2 * FS: break
        z = np.concatenate(out)
        os.makedirs(a.out, exist_ok=True)
        name = os.path.join(a.out, time.strftime('%y%m%d_%H%M%S', time.gmtime(first)) + f'_{fd/1e3:.0f}k_wb.wav')
        i0 = int(round((need0 - tick[j]) / D))
        usb_wav(z[i0:], FS / D, name)
        print('wrote', name, f'(tick gaps inside the slot: {int(np.sum(tgap[j:] != step))})')


def main():
    p = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    p.add_argument('--ip', default='192.168.9.67')
    sub = p.add_subparsers(dest='cmd', required=True)
    sub.add_parser('info')
    d = sub.add_parser('ddc'); d.add_argument('--lna', type=float, default=20); d.add_argument('--secs', type=float, default=3)
    d.add_argument('ch', nargs='+')
    f = sub.add_parser('ft8'); f.add_argument('--lna', type=float, default=20); f.add_argument('--slots', type=int, default=1)
    f.add_argument('--out', default='ft8'); f.add_argument('freq', nargs='+')
    w = sub.add_parser('wb'); w.add_argument('--lna', type=float, default=20); w.add_argument('--bits', type=int, default=11,
                                                                                      choices=(8, 10, 11, 12))
    w.add_argument('--wbgain', type=int, default=0); w.add_argument('--secs', type=float, default=1)
    w.add_argument('--ft8', type=float); w.add_argument('--out', default='ft8')
    a = p.parse_args()
    r = Radio(a.ip)
    if a.cmd == 'info':
        d = r.discover()
        print(disc_info(d) if d else 'no reply')
    elif a.cmd == 'ddc':
        cmd_ddc(r, a)
    elif a.cmd == 'ft8':
        cmd_ft8(r, a)
    else:
        cmd_wb(r, a)


if __name__ == '__main__':
    main()
