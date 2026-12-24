#!/usr/bin/env python3
"""The FST4 and FST4W decoders against WSJT-X's jt9, on the same files: every decode in its order, with WSJT-X's own
figures for it (jt9 writes them to fst4_decodes.dat).

    tools/compare.py f|w PERIOD [options] FILE.wav...

FILE: 12 kHz, 16 bits, mono, a period each, named as jt9 wants them (241224_1200.wav, or 120015.wav under a minute);
WSJT-X's fst4sim makes them. --jt9: an unmodified jt9. --native and --wasm: tools/decode.cpp built as it says, natively
and for Node. One decoder has all the files, one after another, as one jt9 has. Exits 1 at any difference.

License: GNU GPL v3.
"""
import argparse, os, subprocess, sys, tempfile

a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
a.add_argument('mode', choices=['f', 'w'])
a.add_argument('period', type=int)
a.add_argument('files', nargs='+')
a.add_argument('--jt9', default='jt9')
a.add_argument('--native', default='./decode')
a.add_argument('--wasm', help='the Node program (decode.cjs)')
a.add_argument('--depth', type=int, default=3)
a.add_argument('--low', type=int, default=300)
a.add_argument('--high', type=int, default=2700)
a.add_argument('--rx', type=int, default=1500)
a.add_argument('--tol', type=int, default=100)
a.add_argument('--progress', type=int, default=0, help='0 to 5: Tx6, Tx1 .. Tx5')
a.add_argument('--mine', default='K1ABC')
a.add_argument('--theirs', default='W9XYZ')
o = a.parse_args()
files = [os.path.abspath(f) for f in o.files]
if '/' in o.jt9:  # it runs in a folder of its own
    o.jt9 = os.path.abspath(o.jt9)


def key(path):
    k = os.path.basename(path)[:-4].split('_')[-1]
    return k if len(k) == 6 else '00' + k


def as_jt9(line):
    """A line of decode's as jt9 writes it to fst4_decodes.dat, without the spread (measured only on request)."""
    file, _, dt, freq, ap, message, figures = line.split('|')
    f = figures.split()
    i = [int(f[k]) for k in (0, 1, 2, 3, 4, 5, 6, 8)]
    return (key(file) + '%4d%3d%3d%3d%3d%3d%3d%4d%4d%4d' % (i[0], i[1], 8, int(ap), i[2], 0, i[3], i[4], i[5], i[6])
            + '%6.1f%4d%6.1f%9.2f%6.1f' % (float(f[7]), i[7], float(f[9]), float(f[10]), float(f[11]))
            + '%6.2f%7.1f' % (float(dt), float(freq)), message)


def ours(program):
    args = [o.mode, o.period, o.depth, o.low, o.high, o.rx, o.tol, o.progress, f'{o.mine} {o.theirs}']
    r = subprocess.run(program + [str(x) for x in args] + files, capture_output=True, text=True, check=True)
    return [as_jt9(x) for x in r.stdout.splitlines()]


with tempfile.TemporaryDirectory() as d:
    open(d + '/decdata', 'w').close()
    cmd = [o.jt9, '-p', o.period, '-W' if o.mode == 'w' else '-7', '-X', 768, '-d', o.depth, '-f', o.rx, '-F', o.tol,
           '-L', o.low, '-H', o.high, '-Q', o.progress, '-c', o.mine, '-x', o.theirs, '-a', d, '-t', d]
    subprocess.run([str(x) for x in cmd] + files, cwd=d, capture_output=True, check=True)
    dat = d + '/fst4_decodes.dat'
    lines = [x.rstrip('\n') for x in open(dat)] if os.path.exists(dat) else []
N = 6 + 65 + 13  # the file's time, the figures, dt and frequency; then 8 characters of spread, and the message
jt9 = [(x[:N], x[N + 8:].strip()) for x in lines]

bad = 0
for name, program in (('native', [o.native]), ('wasm', ['node', o.wasm] if o.wasm else None)):
    if not program:
        continue
    got = ours(program)
    same = got == jt9
    bad |= not same
    print(f'{name}: {len(got)} decodes, jt9 {len(jt9)}: ' + ('all the same' if same else 'NOT the same'))
    for x in [x for x in jt9 if x not in got][:10]:
        print('  jt9 only:', *x)
    for x in [x for x in got if x not in jt9][:10]:
        print(f'  {name} only:', *x)
sys.exit(bad)
