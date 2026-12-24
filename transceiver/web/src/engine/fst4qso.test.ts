// A QSO in FST4 through the sequencer FT8 and FT4 use (ftqso.ts), on FST4's own times; and what its decoder is told.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { FtDecode } from './decoders/ft';
import { Fst4Instance, type Aim } from './decoders/fst4';

const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
(globalThis as { window?: unknown }).window ??= globalThis;

interface Started {
  id: number;
  a: { slotMs: number; text: string; audioHz: number; encoder: string };
  on: (s: { id: number; state: number; sent?: string }) => void;
}
const started: Started[] = [];
const updates: { id: number; text?: string }[] = [];
vi.mock('./datatx', () => ({
  DataState: { QUEUED: 0, ARMED: 1, ON_AIR: 2, DONE: 3, CANCELLED: 4, REFUSED: 5, FAILED: 6 },
  ready: () => true,
  onChange: () => () => {},
  check: async (_e: string, text: string) => ({ id: 0, ok: true, sent: text, kind: 'standard', error: '' }),
  start: (a: Started['a'], on: Started['on']) => (started.push({ id: started.length + 1, a, on }), started.length),
  update: (id: number, c: { text?: string }) => void updates.push({ id, ...c }),
  cancel: () => {},
}));
let heard: ((d: FtDecode[], p: number) => void) | null = null;
const aims: Aim[] = [];
const inst = Object.assign(Object.create(Fst4Instance.prototype) as object, {
  onDecodes: (f: typeof heard) => ((heard = f), () => {}),
  aim: (a: Aim) => void aims.push(a),
});
vi.mock('./decoders/host', () => ({ instance: () => inst, onChange: () => () => {}, setNoSpots: () => {} }));

const T0 = Date.UTC(2026, 11, 10, 12);
let id = 0;
const dec = (periodMs: number, message: string, snr = -20, freq = 850): FtDecode => ({ id: ++id, periodMs, mode: 'fst4-60', snr, dt: 0.1, freq, dialHz: 474_200, message, lowConfidence: false, ap: 0 });
const at = (s: number) => vi.advanceTimersByTimeAsync(T0 + s * 1000 - Date.now());
const text = (i: number) => updates.filter((u) => u.id === started[i]!.id && u.text).at(-1)?.text ?? started[i]!.a.text;

describe('a QSO in FST4', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(T0);
    mem.clear();
    mem.set('hl2trx.station', JSON.stringify({ call: 'W9XYZ', locator: 'EN37ab' }));
    started.length = updates.length = aims.length = 0;
  });
  afterEach(() => vi.useRealTimers());
  const make = async (mode: 'fst4-60' | 'fst4-300' = 'fst4-60') => {
    const F = await import('./ftqso');
    F.drop(1);
    return { F, q: F.of(1, mode, { dialHz: () => 474_200, source: () => 'FST4 on A' }) };
  };

  it('answers a CQ, a minute an over, and logs it as MFSK, FST4, on 630 m', async () => {
    const { F, q } = await make();
    q.act((s) => (s.s.contestingOnly = true));
    q.act((s) => (s.s.skip73 = false));
    await at(54);
    const cq = dec(T0, 'CQ K1ABC FN42');
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    // (its decoder is told where to look, how far on the QSO is, and with whom: the calls tried a priori)
    expect(aims.at(-1)).toEqual({ rxHz: 850, progress: 1, dxCall: 'K1ABC' });
    await at(59);
    expect(started).toHaveLength(1);
    expect(started[0]!.a).toMatchObject({ encoder: 'fst4-60', slotMs: T0 + 60_000, text: 'K1ABC W9XYZ EN37' });
    started[0]!.on({ id: 1, state: 2, sent: 'K1ABC W9XYZ EN37' });
    await at(113);
    started[0]!.on({ id: 1, state: 3 });
    await at(174);
    heard!([dec(T0 + 120_000, 'W9XYZ K1ABC -22', -19)], T0 + 120_000);
    await at(179);
    expect(started[1]!.a.slotMs).toBe(T0 + 180_000);
    expect(text(1)).toBe('K1ABC W9XYZ R-19');
    started[1]!.on({ id: 2, state: 2 });
    await at(233);
    started[1]!.on({ id: 2, state: 3 });
    await at(294);
    heard!([dec(T0 + 240_000, 'W9XYZ K1ABC RR73')], T0 + 240_000);
    await at(299);
    expect(text(2)).toBe('K1ABC W9XYZ 73');
    const L = await import('./qsolog');
    expect(L.fields(q.logAsk!)).toMatchObject({ CALL: 'K1ABC', MODE: 'MFSK', SUBMODE: 'FST4', BAND: '630m', FREQ: '0.475050', RST_SENT: '-19', RST_RCVD: '-22' });
    F.drop(1);
  });

  it('starts part way into its slot up to a sixth of it, no later', async () => {
    const { F, q } = await make();
    await at(9);
    q.act((s) => (s.txFirst = true));
    q.enableTx(true);
    await at(9.5);
    expect(started.map((x) => x.a.slotMs)).toEqual([T0]);
    F.drop(1);
    started.length = 0;
    const b = (await make()).q;
    await at(12);
    b.act((s) => (s.txFirst = true));
    b.enableTx(true);
    await at(20);
    expect(started).toHaveLength(0);
    F.drop(1);
  });

  it('keeps its own Tx and Rx frequencies, and doesn’t save its mode or period with the sequencer’s settings', async () => {
    const { F, q } = await make();
    expect([q.seq.txFreq, q.seq.rxFreq]).toEqual([1000, 1000]);
    q.act((s) => ((s.txFreq = 1100), (s.rxFreq = 900)));
    F.drop(1);
    const s = F.loadSettings();
    expect([s.txFreq, s.rxFreq, s.fst4Tx, s.fst4Rx]).toEqual([1500, 1500, 1100, 900]);
    expect(s.seq).not.toHaveProperty('trS');
    expect(s.seq).not.toHaveProperty('mode');
    const f = F.of(1, 'ft8', { dialHz: () => 474_200, source: () => '' });
    expect(f.seq.txFreq).toBe(1500);
    F.drop(1);
  });

  it('is given at least four of its overs by the watchdog; FT8 what’s set', async () => {
    const { F, q } = await make('fst4-300');
    expect([q.seq.TR, q.seq.s.watchdogMin, q.seq.watchdog]).toEqual([300, 6, 40]);
    q.act((s) => (s.s.watchdogMin = 0));
    expect(q.seq.watchdog).toBe(0);
    F.drop(1);
    const f = F.of(1, 'ft8', { dialHz: () => 474_200, source: () => '' });
    f.act((s) => (s.s.watchdogMin = 6));
    expect(f.seq.watchdog).toBe(6);
    F.drop(1);
  });
});
