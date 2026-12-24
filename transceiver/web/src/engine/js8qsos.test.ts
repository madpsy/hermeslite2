import { describe, expect, it } from 'vitest';
import { asFt, ftShape, SpotPeriods } from './js8qsos';
import { track } from './ftqsos';
import type { Msg } from './js8';

const T0 = 1_791_417_600_000;
let id = 0;
const msg = (p: Partial<Msg>): Msg => ({ id: ++id, speed: 'normal', freq: 900, dialHz: 7.078e6, atMs: T0, snr: -10, from: 'K1ABC', to: 'G4XYZ', cmd: '', num: '', text: '', grid: '', toMe: false, sum: true, unsure: false, relay: '', missed: 0, cut: false, ...p });

describe('a JS8 message in FT’s words', () => {
  it.each([
    [{ to: '@ALLCALL', cmd: 'CQ', text: 'CQ CQ', grid: 'FN42' }, 'CQ K1ABC FN42'],
    [{ to: '@HB', cmd: 'HEARTBEAT', grid: 'FN42AB' }, 'CQ K1ABC FN42'],
    [{ to: '@SOTA', cmd: 'MSG', text: 'HELLO' }, 'CQ K1ABC'],
    [{ cmd: 'SNR', num: '+05' }, 'G4XYZ K1ABC +05'],
    [{ cmd: 'SNR', num: '-7' }, 'G4XYZ K1ABC -07'],
    [{ cmd: 'SNR?' }, 'G4XYZ K1ABC'],
    [{ cmd: 'GRID', grid: 'FN42' }, 'G4XYZ K1ABC FN42'],
    [{ text: 'NAME IS BOB IN BOSTON' }, 'G4XYZ K1ABC'],
    [{ text: 'TNX QSO 73' }, 'G4XYZ K1ABC 73'],
    [{ cmd: '73' }, 'G4XYZ K1ABC 73'],
    [{ cmd: 'RR' }, 'G4XYZ K1ABC RRR'],
    // (an automatic answer to a heartbeat: heard, but no QSO)
    [{ cmd: 'HEARTBEAT SNR', num: '-15' }, 'CQ K1ABC'],
    [{ from: 'F/G4ABC', cmd: 'SNR', num: '-02' }, 'G4XYZ F/G4ABC -02'],
    [{ from: '<....>' }, null],
    [{ from: '@HB' }, null],
  ] as [Partial<Msg>, string | null][])('%j', (p, want) => expect(ftShape(msg(p))).toBe(want));
});

it('a QSO between two, its own words shown; ours left out', () => {
  const l = asFt([
    msg({ to: '@ALLCALL', cmd: 'CQ', grid: 'FN42' }),
    msg({ from: 'G4XYZ', to: 'K1ABC', cmd: 'SNR', num: '-12', atMs: T0 + 15_000 }),
    msg({ cmd: '73', atMs: T0 + 60_000 }),
    msg({ from: 'M0AAA', to: '@HB', cmd: 'HEARTBEAT', grid: 'IO91', atMs: T0 + 60_000 }),
    msg({ from: 'M0AAA', tx: { sent: 1, frames: 1, auto: false, state: 'done', why: '' } }),
  ]);
  const { qsos, heard } = track(l, T0 + 70_000, 300_000);
  expect(qsos.map((q) => [q.a, q.b, q.stage, q.last, q.count])).toEqual([['G4XYZ', 'K1ABC', 'done', 'K1ABC: G4XYZ 73', 2]]);
  // (a heartbeat isn't a CQ to whoever looks for those)
  expect(heard.map((h) => [h.call, h.grid, h.last]).sort()).toEqual([
    ['G4XYZ', '', 'G4XYZ: K1ABC SNR -12'],
    ['K1ABC', 'FN42', 'K1ABC: G4XYZ 73'],
    ['M0AAA', 'IO91', 'M0AAA: @HB HEARTBEAT'],
  ]);
});

it('a period’s spots, decoded in several lots, never twice under one time', () => {
  const p = new SpotPeriods();
  const s = (call: string, utc: number, grid = '') => ({ call, utc, submode: 0, snr: -5, freq: 1000, grid });
  expect(p.cycles([s('K1ABC', T0, 'FN42'), s('G4XYZ', T0 + 15_000), s('M0AAA', T0)], [], true).map((c) => [c.periodMs - T0, c.ft.map((f) => f.message)])).toEqual([[0, ['K1ABC: FN42', 'M0AAA:']], [15_000, ['G4XYZ:']]]);
  expect(p.cycles([s('W9XYZ', T0)], [], true).map((c) => c.periodMs - T0)).toEqual([1]);
  expect(p.cycles([], [], true)).toEqual([]);
});

it('for the server: who’s heard, if spots are wanted, and what was said, whole, not to PSK Reporter; ours not', () => {
  const p = new SpotPeriods();
  const spots = [{ call: 'K1ABC', utc: T0, submode: 0, snr: -5, freq: 1000, grid: 'FN42' }];
  const msgs = [msg({ cmd: 'SNR', num: '+05', snr: -5.4 }), msg({ from: 'G4XYZ', to: 'K1ABC', text: 'TNX', atMs: T0 + 15_000, unsure: true }), msg({ tx: { state: 'done', part: 1 } } as unknown as Partial<Msg>)];
  const seen = (l: ReturnType<SpotPeriods['cycles']>) => l.map((c) => [c.periodMs - T0, c.psk, c.ft.map((f) => [f.message, f.snr, f.lowConfidence])]);
  expect(seen(p.cycles(spots, msgs, true))).toEqual([
    [0, true, [['K1ABC: FN42', -5, false]]],
    [1, false, [['K1ABC: G4XYZ SNR +05', -5, false]]],
    [15_000, false, [['G4XYZ: K1ABC TNX', -10, true]]],
  ]);
  expect(new SpotPeriods().cycles(spots, [], false)).toEqual([]);
});
