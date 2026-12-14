// A QSO run by the driver on the clock: the decodes arrive at the decode point, the transmissions are asked for on
// my slots, a late decode changes the rest of one, Halt cuts one, the log is asked for at the end.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { FtDecode } from './decoders/ft';

// (No DOM here: a minimal window and localStorage.)
const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage ??= {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
};
(globalThis as { window?: unknown }).window ??= globalThis;

interface Started {
  id: number;
  a: { slotMs?: number; text: string; audioHz: number; encoder: string };
  on: (s: { id: number; state: number; sent?: string; reason?: string }) => void;
}
const started: Started[] = [];
const updates: { id: number; text?: string; audioHz?: number }[] = [];
const cancels: { id: number; now: boolean }[] = [];

vi.mock('./datatx', () => ({
  DataState: { QUEUED: 0, ARMED: 1, ON_AIR: 2, DONE: 3, CANCELLED: 4, REFUSED: 5, FAILED: 6 },
  ready: () => true,
  onChange: () => () => {},
  check: async (_e: string, text: string) => ({ id: 0, ok: true, sent: text, kind: /^TNX/.test(text) ? 'free text' : 'standard', error: '' }),
  start: (a: Started['a'], on: Started['on']) => {
    const id = started.length + 1;
    started.push({ id, a, on });
    return id;
  },
  update: (id: number, c: { text?: string; audioHz?: number }) => void updates.push({ id, ...c }),
  cancel: (id: number, now: boolean) => void cancels.push({ id, now }),
}));

let heard: ((d: FtDecode[], p: number) => void) | null = null;
vi.mock('./decoders/host', () => ({
  instance: () => ({ onDecodes: (f: (d: FtDecode[], p: number) => void) => ((heard = f), () => {}) }),
  onChange: () => () => {},
}));

const T0 = Date.UTC(2026, 11, 10, 12, 0, 0);
let nid = 0;
const dec = (periodMs: number, message: string, snr = -9, freq = 1234): FtDecode => ({
  id: ++nid,
  periodMs,
  mode: 'ft8',
  snr,
  dt: 0.1,
  freq,
  dialHz: 14_074_000,
  message,
  lowConfidence: false,
  ap: 0,
});

async function at(ms: number) {
  await vi.advanceTimersByTimeAsync(T0 + ms - Date.now());
}

describe('a QSO on the clock', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(T0);
    mem.clear();
    mem.set('hl2trx.station', JSON.stringify({ call: 'W9XYZ', locator: 'EN37ab' }));
    started.length = 0;
    updates.length = 0;
    cancels.length = 0;
  });
  afterEach(() => vi.useRealTimers());

  it('answers a CQ, sequences each period, logs at the end', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    // :00's decodes at 14.4 s; nothing transmitted on its own
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7);
    heard!([cq], T0);
    await at(16_000);
    expect(started).toHaveLength(0);
    // a double-click at 16 s: Tx1, my slot the odd one, started part way into it (as WSJT-X)
    await q.doubleClick(cq, []);
    await at(16_200);
    expect(q.seq.auto).toBe(true);
    expect(q.seq.txFirst).toBe(false);
    expect(started).toHaveLength(1);
    expect(started[0]!.a).toMatchObject({ slotMs: T0 + 15_000, text: 'K1ABC W9XYZ EN37', audioHz: 1234, encoder: 'ft8' });
    started[0]!.on({ id: 1, state: 2, sent: 'K1ABC W9XYZ EN37' });
    await at(28_000);
    started[0]!.on({ id: 1, state: 3 });
    expect(q.txLines.map((t) => t.message)).toEqual(['K1ABC W9XYZ EN37']);

    // his report in :30, at its decode point: R + his SNR for :45, asked for before that slot starts
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC -12', -11), dec(T0 + 30_000, 'CQ G4XYZ IO91', 3, 800)], T0 + 30_000);
    await at(44_700);
    expect(started).toHaveLength(2);
    expect(started[1]!.a).toMatchObject({ slotMs: T0 + 45_000, text: 'K1ABC W9XYZ R-11' });
    started[1]!.on({ id: 2, state: 2 });
    await at(58_000);
    started[1]!.on({ id: 2, state: 3 });

    // RR73: 73, Enable Tx off as it goes, the log asked for
    await at(74_450);
    heard!([dec(T0 + 60_000, 'W9XYZ K1ABC RR73', -10)], T0 + 60_000);
    await at(74_700);
    expect(started).toHaveLength(3);
    expect(started[2]!.a).toMatchObject({ slotMs: T0 + 75_000, text: 'K1ABC W9XYZ 73' });
    expect(q.seq.auto).toBe(false);
    expect(q.logAsk).toMatchObject({ call: 'K1ABC', grid: 'FN42', rptSent: '-11', rptRcvd: '-12', mode: 'FT8', freqHz: 14_075_234, myCall: 'W9XYZ' });
    const LB = await import('./logbook');
    const logged: Record<string, string>[] = [];
    const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f), true));
    q.logAnswer(q.logAsk);
    expect(logged.map((x) => [x.CALL, x.MODE, x.FREQ, x.RST_SENT])).toEqual([['K1ABC', 'FT8', '14.075234', '-11']]);
    spy.mockRestore();
    started[2]!.on({ id: 3, state: 3 });
    // nothing more: Tx is off
    await at(120_000);
    expect(started).toHaveLength(3);
    F.drop(1);
  });

  it('a decode after the slot was asked for changes the rest of it; my own periods are not decoded; Halt cuts', async () => {
    const F = await import('./ftqso');
    const q = F.of(2, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on B' });
    // calling CQ in the even periods
    q.act((s) => (s.txFirst = true));
    q.enableTx(true);
    await at(200);
    expect(started.at(-1)!.a).toMatchObject({ slotMs: T0, text: 'CQ W9XYZ EN37' });
    const first = started.at(-1)!;
    first.on({ id: first.id, state: 2 });
    // my own CQ, heard in my own period: not a decode to act on
    heard!([dec(T0, 'CQ W9XYZ EN37', 20)], T0);
    await at(13_000);
    first.on({ id: first.id, state: 3 });
    // :15 decodes nothing (still told): CQ again for :30, asked for at the decode point
    await at(29_450);
    heard!([], T0 + 15_000);
    await at(29_600);
    const cq2 = started.at(-1)!;
    expect(cq2.a).toMatchObject({ slotMs: T0 + 30_000, text: 'CQ W9XYZ EN37' });
    cq2.on({ id: cq2.id, state: 0 });
    // a caller found late (after the slot was asked for): double-clicked, the rest of the transmission is the report
    await at(30_400);
    await q.doubleClick(dec(T0 + 15_000, 'W9XYZ K1ABC FN42', -5), []);
    expect(updates.at(-1)).toMatchObject({ id: cq2.id, text: 'K1ABC W9XYZ -05' });
    // Halt: cut now
    q.act((s) => s.haltTx());
    expect(cancels.at(-1)).toEqual({ id: cq2.id, now: true });
    expect(q.seq.auto).toBe(false);
    F.drop(2);
  });

  it('waits for the other period’s decodes, then goes without them', async () => {
    const F = await import('./ftqso');
    const q = F.of(3, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on C' });
    q.act((s) => (s.txFirst = false));
    // (the decoder is running: the period before was decoded)
    heard!([], T0 - 15_000);
    await at(10_000);
    q.enableTx(true);
    // my slot is :15; the :00 period's decodes don't come
    await at(15_800);
    expect(started).toHaveLength(0);
    await at(16_400);
    expect(started.at(-1)!.a).toMatchObject({ slotMs: T0 + 15_000, text: 'CQ W9XYZ EN37' });
    F.drop(3);
  });
  it('Clear Tx for CQ: tracks my cycle while idle, moves only off a busy frequency with room to go, never while answering', async () => {
    const F = await import('./ftqso');
    const q = F.of(4, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on D' });
    q.setClearTx(true);
    q.setTxFreq(1500);
    q.act((s) => (s.txFirst = false));
    expect(q.seq.ntx).toBe(6);
    // the even cycle (not mine) busy on 1500: no move, not transmitting
    heard!([dec(T0, 'CQ DL1ABC JO62', -2, 1490)], T0);
    await at(15_000);
    expect(q.seq.txFreq).toBe(1500);
    // my cycle (odd) busy on 1480 and 1530: moved (not transmitting), to the widest gap, 300–1470
    heard!([dec(T0 + 15_000, 'CQ K1ABC FN42', -5, 1480), dec(T0 + 15_000, 'G4XYZ W1AW -10', -8, 1530)], T0 + 15_000);
    await at(30_000);
    expect(started).toHaveLength(0);
    expect(q.seq.txFreq).toBe(Math.round((300 + 1470) / 2 - 25));
    expect(q.note).toMatch(/clear in my cycle/);
    const f = q.seq.txFreq;
    // my cycle again, clear where I am now (others elsewhere): stays
    heard!([dec(T0 + 45_000, 'CQ OK1AB JN79', -1, 2200)], T0 + 45_000);
    await at(60_000);
    expect(q.seq.txFreq).toBe(f);
    // Tx even/1st turned over: the even periods are mine now; one busy on f moves it
    q.act((s) => (s.txFirst = true));
    heard!([dec(T0 + 60_000, 'CQ SP9XYZ KO00', -4, f + 10)], T0 + 60_000);
    await at(75_000);
    expect(q.seq.txFreq).not.toBe(f);
    // the whole band busy in my cycle: no move
    const g = q.seq.txFreq;
    heard!(Array.from({ length: 40 }, (_, i) => dec(T0 + 90_000, `CQ W${i}AA FN20`, -5, 300 + i * 60)).concat([dec(T0 + 90_000, 'CQ W9AB EN50', -3, g)]), T0 + 90_000);
    await at(105_000);
    expect(q.seq.txFreq).toBe(g);
    // answering (Tx1 selected, Tx to the station's frequency, WSJT-X's rule): my cycle busy there doesn't move it
    await q.doubleClick(dec(T0 + 105_000, 'CQ K1ABC FN42', -7, 1490), ['alt']);
    expect(q.seq.txFreq).toBe(1490);
    expect(q.seq.ntx).not.toBe(6);
    heard!([dec(T0 + 120_000, 'CQ DL2XX JO31', -6, 1500)], T0 + 120_000);
    await at(135_000);
    expect(q.seq.txFreq).toBe(1490);
    // Hold Tx Freq: no move either
    q.act((s) => s.genStdMsgs(String(s.rpt)));
    q.act((s) => ((s.ntx = 6), (s.s.holdTxFreq = true)));
    heard!([dec(T0 + 150_000, 'CQ DL3XX JO31', -6, 1480)], T0 + 150_000);
    await at(165_000);
    expect(q.seq.txFreq).toBe(1490);
    q.act((s) => (s.s.holdTxFreq = false));
    q.setClearTx(false);
    F.drop(4);
  });
});

describe('several decoders, one transmitter', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(T0);
    mem.clear();
    mem.set('hl2trx.station', JSON.stringify({ call: 'W9XYZ', locator: 'EN37ab' }));
    started.length = 0;
    cancels.length = 0;
  });
  afterEach(async () => {
    const F = await import('./ftqso');
    for (const rx of [11, 12]) F.drop(rx);
    vi.useRealTimers();
  });
  const env = (n: string) => ({ dialHz: () => 14_074_000, source: () => `FT8 on ${n}` });

  it('lets both transmit on their own slots (one even, one odd)', async () => {
    const F = await import('./ftqso');
    const a = F.of(11, 'ft8', env('A'));
    const b = F.of(12, 'ft8', env('B'));
    a.act((s) => (s.txFirst = true));
    b.act((s) => (s.txFirst = false));
    await at(1_000);
    a.enableTx(true);
    b.enableTx(true);
    await at(2_000);
    // (A even: the slot it's in, part way; B odd: the next)
    expect(started.map((s) => s.a.slotMs).sort()).toEqual([T0, T0 + 15_000]);
    expect(a.seq.auto && b.seq.auto).toBe(true);
  });

  it('gives a shared slot to the one turned to last; the other keeps Enable Tx and waits', async () => {
    const F = await import('./ftqso');
    const a = F.of(11, 'ft8', env('A'));
    const b = F.of(12, 'ft8', env('B'));
    for (const q of [a, b]) q.act((s) => (s.txFirst = true));
    await at(16_000); // (even slots: :00, :30)
    a.enableTx(true);
    await at(16_500);
    expect(started.length).toBe(1);
    expect(started[0]!.a.slotMs).toBe(T0 + 30_000);
    // B turned to later, while A's is only queued: B's replaces it
    b.enableTx(true);
    await at(17_000);
    expect(started.length).toBe(2);
    const sb = started[1]!;
    expect(sb.a.slotMs).toBe(T0 + 30_000);
    expect((sb.a as { replace?: number }).replace).toBe(started[0]!.id);
    sb.on({ id: sb.id, state: 0 }); // (the server took it)
    expect(a.cur).toBeNull();
    expect(a.seq.auto).toBe(true);
    expect(a.note).toMatch(/^Holding: FT8 on B/);
    // B on the air: A doesn't ask for that slot again
    sb.on({ id: sb.id, state: 2 });
    await at(20_000);
    expect(started.length).toBe(2);
  });

  it('never takes over one that has started', async () => {
    const F = await import('./ftqso');
    const a = F.of(11, 'ft8', env('A'));
    const b = F.of(12, 'ft8', env('B'));
    for (const q of [a, b]) q.act((s) => (s.txFirst = true));
    await at(29_000);
    a.enableTx(true);
    await at(29_500);
    started[0]!.on({ id: started[0]!.id, state: 1 }); // armed
    b.enableTx(true);
    await at(31_000);
    expect(started.length).toBe(1);
    expect(b.note).toMatch(/^Holding: FT8 on A/);
    expect(b.seq.auto).toBe(true);
  });
});
