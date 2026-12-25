// A QSO run by the driver on the clock: the decodes arrive at the decode point, the transmissions are asked for on
// my slots, a late decode changes the rest of one, Halt cuts one, the log is asked for at the end.

import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import type { FtDecode } from './decoders/ft';
import { HARD_CAP } from './ftrun';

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
const quiet = new Set<number>();
vi.mock('./decoders/host', () => ({
  instance: () => ({ onDecodes: (f: (d: FtDecode[], p: number) => void) => ((heard = f), () => {}) }),
  setNoSpots: (rx: number, on: boolean) => void (on ? quiet.add(rx) : quiet.delete(rx)),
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

/** What slot i's transmission finally sends: as asked for, then as changed (the period before's decodes come in after
 * it's asked for, ASK_MS ahead). */
function final(i: number): Started['a'] {
  const x = started[i]!;
  const u = updates.filter((u) => u.id === x.id);
  const text = u.filter((u) => u.text).at(-1)?.text ?? x.a.text;
  const audioHz = u.filter((u) => u.audioHz).at(-1)?.audioHz ?? x.a.audioHz;
  return { ...x.a, text, audioHz };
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
    // (the log dialog, not logging by itself)
    q.act((s) => (s.s.contestingOnly = true));
    q.act((s) => (s.s.skip73 = false));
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
    expect(final(0)).toMatchObject({ slotMs: T0 + 15_000, text: 'K1ABC W9XYZ EN37', audioHz: 1234, encoder: 'ft8' });
    started[0]!.on({ id: 1, state: 2, sent: 'K1ABC W9XYZ EN37' });
    await at(28_000);
    started[0]!.on({ id: 1, state: 3 });
    expect(q.txLines.map((t) => t.message)).toEqual(['K1ABC W9XYZ EN37']);

    // his report in :30, at its decode point: R + his SNR for :45, asked for before that slot starts
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC -12', -11), dec(T0 + 30_000, 'CQ G4XYZ IO91', 3, 800)], T0 + 30_000);
    await at(44_700);
    expect(started).toHaveLength(2);
    expect(final(1)).toMatchObject({ slotMs: T0 + 45_000, text: 'K1ABC W9XYZ R-11' });
    started[1]!.on({ id: 2, state: 2 });
    await at(58_000);
    started[1]!.on({ id: 2, state: 3 });

    // RR73: 73, the log asked for, Enable Tx kept on for CQ after it
    await at(74_450);
    heard!([dec(T0 + 60_000, 'W9XYZ K1ABC RR73', -10)], T0 + 60_000);
    await at(74_700);
    expect(started).toHaveLength(3);
    expect(final(2)).toMatchObject({ slotMs: T0 + 75_000, text: 'K1ABC W9XYZ 73' });
    expect([q.seq.auto, q.seq.ntx]).toEqual([true, 6]);
    expect(q.logAsk).toMatchObject({ call: 'K1ABC', grid: 'FN42', rptSent: '-11', rptRcvd: '-12', mode: 'FT8', freqHz: 14_075_234, myCall: 'W9XYZ' });
    const LB = await import('./logbook');
    const logged: Record<string, string>[] = [];
    const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f), true));
    q.logAnswer(q.logAsk);
    expect(logged.map((x) => [x.CALL, x.MODE, x.FREQ, x.RST_SENT])).toEqual([['K1ABC', 'FT8', '14.075234', '-11']]);
    spy.mockRestore();
    await at(76_200);
    started[2]!.on({ id: 3, state: 2 });
    await at(88_000);
    started[2]!.on({ id: 3, state: 3 });
    // then CQ in my next slot
    await at(120_000);
    expect(started.map((x, i) => [(x.a.slotMs ?? 0) - T0, final(i).text]).slice(3)).toEqual([[105_000, 'CQ W9XYZ EN37']]);
    F.drop(1);
  });

  it('their RR73: logged at once and on to CQ, no 73 of mine; their RR73 again: not logged twice', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    const LB = await import('./logbook');
    const logged: string[] = [];
    const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f.CALL!), true));
    await at(14_500);
    q.act((s) => (s.s.skip73 = true));
    const cq = dec(T0, 'CQ K1ABC FN42', -7);
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    const over = async (k: number, slot: number) => {
      await at(slot + 1_200);
      started[k]!.on({ id: started[k]!.id, state: 2 });
      await at(slot + 13_000);
      started[k]!.on({ id: started[k]!.id, state: 3 });
    };
    await over(0, 15_000);
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC -12', -11)], T0 + 30_000);
    await over(1, 45_000);
    await at(74_450);
    heard!([dec(T0 + 60_000, 'W9XYZ K1ABC RR73', -10)], T0 + 60_000);
    await at(76_000);
    started[2]!.on({ id: started[2]!.id, state: 2 });
    expect([final(1).text, final(2).text]).toEqual(['K1ABC W9XYZ R-11', 'CQ W9XYZ EN37']);
    await vi.advanceTimersByTimeAsync(0);
    expect(logged).toEqual(['K1ABC']);
    expect(q.seq.auto).toBe(true);
    await at(88_000);
    started[2]!.on({ id: started[2]!.id, state: 3 });
    await at(104_450);
    heard!([dec(T0 + 90_000, 'W9XYZ K1ABC RR73', -10)], T0 + 90_000);
    await at(120_000);
    await vi.advanceTimersByTimeAsync(0);
    expect(logged).toEqual(['K1ABC']);
    spy.mockRestore();
    F.drop(1);
  });

  it('goes on with the next QSO while the log dialog waits', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    // (the log dialog, not logging by itself)
    q.act((s) => (s.s.contestingOnly = true));
    q.act((s) => (s.s.clearDXcall = true));
    // a QSO run to its end: the dialog asks, nobody answers it
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7);
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    await at(16_200);
    started[0]!.on({ id: 1, state: 2 });
    await at(28_000);
    started[0]!.on({ id: 1, state: 3 });
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC -12', -11)], T0 + 30_000);
    await at(58_000);
    started[1]!.on({ id: 2, state: 3 });
    await at(74_450);
    heard!([dec(T0 + 60_000, 'W9XYZ K1ABC RR73', -10)], T0 + 60_000);
    await at(88_000);
    started[2]!.on({ id: 3, state: 3 });
    const asked = q.logAsk;
    expect(asked).toMatchObject({ call: 'K1ABC' });
    // another CQ double-clicked with it still open: Enable Tx on, and transmitted in my next slot
    await at(104_450);
    const cq2 = dec(T0 + 90_000, 'CQ G4XYZ IO91', -3, 800);
    heard!([cq2], T0 + 90_000);
    await q.doubleClick(cq2, []);
    await at(106_000);
    expect(q.seq.auto).toBe(true);
    expect(started.map((x, i) => [(x.a.slotMs ?? 0) - T0, final(i).text])).toContainEqual([105_000, 'G4XYZ W9XYZ EN37']);
    expect(q.logAsk).toBe(asked);
    // the old dialog answered now: logged, the new QSO left as it is
    const LB = await import('./logbook');
    const spy = vi.spyOn(LB, 'logQso').mockImplementation(async () => true);
    q.logAnswer(asked);
    spy.mockRestore();
    expect(q.seq.dxCall).toBe('G4XYZ');
    expect(q.seq.auto).toBe(true);
    F.drop(1);
  });

  for (const [after, sixth] of [
    ['stop', null],
    ['cq', 'CQ W9XYZ EN37'],
  ] as const) {
    it(`gives up after 5 unanswered calls, then ${after === 'stop' ? 'stops' : 'calls CQ'}`, async () => {
      const F = await import('./ftqso');
      const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
      q.act((s) => (s.s.afterMaxCalls = after));
      expect(q.seq.s.maxCalls).toBe(3);
      q.act((s) => (s.s.maxCalls = 5));
      await at(14_500);
      const cq = dec(T0, 'CQ K1ABC FN42', -7);
      heard!([cq], T0);
      await q.doubleClick(cq, []);
      // my odd slots, nothing heard back: Tx1 five times
      for (let i = 0; i < 6; i++) {
        await at(15_000 + 30_000 * i + 3_000);
        const st = started[i];
        if (!st) break;
        st.on({ id: st.id, state: 2, sent: st.a.text });
        await at(15_000 + 30_000 * i + 14_000);
        st.on({ id: st.id, state: 3 });
      }
      const texts = started.map((_, i) => final(i).text);
      expect(texts.slice(0, 5)).toEqual(Array(5).fill('K1ABC W9XYZ EN37'));
      if (sixth === null) {
        expect(texts).toHaveLength(5);
        expect(q.seq.auto).toBe(false);
        expect(q.note).toBe('No answer from K1ABC after 5 calls: Enable Tx is off');
      } else {
        expect(texts[5]).toBe(sixth);
        expect(q.seq.auto).toBe(true);
        expect(q.seq.dxCall).toBe('');
        expect(q.note).toBe('No answer from K1ABC after 5 calls: calling CQ');
      }
      F.drop(1);
    });
  }

  it('a CQ enabled late in my slot waits for the next, then calls every slot of mine', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    // Enable Tx (CQ, my odd slots) 9.8 s into one: asked for the next of mine, not this one
    await at(15_000 + 9_800);
    q.act((s) => s.backToCq());
    await at(15_000 + 10_500);
    expect(started).toHaveLength(0);
    // asked for 1.5 s before it (by the server's clock)
    await at(45_000 - 1_400);
    expect(started.map((x) => (x.a.slotMs ?? 0) - T0)).toEqual([45_000]);
    // then each of my slots, whole, nobody answering, Enable Tx staying on
    for (let i = 0; i < 4; i++) {
      await at(45_000 + 30_000 * i + 3_000);
      const st = started[i]!;
      expect(st.a).toMatchObject({ slotMs: T0 + 45_000 + 30_000 * i, text: 'CQ W9XYZ EN37' });
      st.on({ id: st.id, state: 2, sent: st.a.text });
      await at(45_000 + 30_000 * i + 14_000);
      st.on({ id: st.id, state: 3 });
      expect(q.seq.auto).toBe(true);
    }
    F.drop(1);
  });

  for (const [what, alsoDx, off, expectNext] of [
    ['answers another caller when the DX goes quiet before its roger', false, false, 'G4ABC W9XYZ -05'],
    ['keeps to the DX while it still calls me', true, false, 'K1ABC W9XYZ RR73'],
    ['keeps to the DX with the setting off', false, true, 'K1ABC W9XYZ -07'],
  ] as const) {
    it(what, async () => {
      const F = await import('./ftqso');
      const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
      q.act((s) => (s.s.respondCQ = 'CQ: First'));
      if (off) q.act((s) => (s.s.answerOthers = false));
      // (what a slot's transmission ended up as: started, then changed while it was starting)
      const sent = (i: number) => updates.filter((u) => u.id === started[i]!.id && u.text).at(-1)?.text ?? started[i]!.a.text;
      await at(14_500);
      q.act((s) => s.backToCq());
      await at(16_200);
      started[0]!.on({ id: started[0]!.id, state: 2 });
      await at(28_000);
      started[0]!.on({ id: started[0]!.id, state: 3 });
      // K1ABC answers my CQ: my report to it
      await at(44_450);
      heard!([dec(T0 + 30_000, 'W9XYZ K1ABC FN42', -7)], T0 + 30_000);
      await at(46_000);
      expect(sent(1)).toBe('K1ABC W9XYZ -07');
      started[1]!.on({ id: started[1]!.id, state: 2 });
      await at(58_000);
      started[1]!.on({ id: started[1]!.id, state: 3 });
      // its next period: G4ABC calls me (and K1ABC, or nothing from it)
      await at(74_450);
      const ds = [dec(T0 + 60_000, 'W9XYZ G4ABC IO91', -5, 900)];
      if (alsoDx) ds.push(dec(T0 + 60_000, 'W9XYZ K1ABC R-08', -8));
      heard!(ds, T0 + 60_000);
      await at(76_000);
      expect(sent(2)).toBe(expectNext);
      F.drop(1);
    });
  }

  for (const [mode, P, heardAt, endAt] of [
    ['ft8', 15_000, 14_450, 13_000],
    ['ft4', 7_500, 6_100, 5_600],
  ] as const) {
    it(`runs (${mode}): from one QSO straight to the next caller, CQ only when nobody is calling`, async () => {
      const F = await import('./ftqso');
      const q = F.of(1, mode, { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
      const sent = (i: number) => (started[i] ? (updates.filter((u) => u.id === started[i]!.id && u.text).at(-1)?.text ?? started[i]!.a.text) : undefined);
      // (my slots the odd periods, theirs the even ones: period k starts at k × P)
      const over = async (i: number, k: number) => {
        await at(k * P + 1_200);
        started[i]!.on({ id: started[i]!.id, state: 2 });
        await at(k * P + endAt);
        started[i]!.on({ id: started[i]!.id, state: 3 });
      };
      const hear = async (k: number, ...ds: [string, number, number?][]) => {
        await at(k * P + heardAt);
        heard!(ds.map(([m, snr, f]) => dec(T0 + k * P, m, snr, f)), T0 + k * P);
      };
      await at(P - 500);
      q.act((s) => s.backToCq());
      await over(0, 1);
      expect(sent(0)).toBe('CQ W9XYZ EN37');
      const LB = await import('./logbook');
      const logged: string[] = [];
      const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f.CALL!), true));
      await hear(2, ['W9XYZ K1ABC FN42', -7]);
      await over(1, 3);
      expect(sent(1)).toBe('K1ABC W9XYZ -07');
      await hear(4, ['W9XYZ K1ABC R-10', -8], ['W9XYZ G4ABC IO91', -5, 900]);
      await over(2, 5);
      expect(sent(2)).toBe('K1ABC W9XYZ RR73');
      expect(q.seq.auto).toBe(true);
      // K1ABC's 73 and G4ABC still calling: G4ABC's report, no CQ between
      await hear(6, ['W9XYZ K1ABC 73', -8], ['W9XYZ G4ABC IO91', -6, 900]);
      await over(3, 7);
      expect(sent(3)).toBe('G4ABC W9XYZ -06');
      await hear(8, ['W9XYZ G4ABC R-09', -6, 900]);
      await over(4, 9);
      expect(sent(4)).toBe('G4ABC W9XYZ RR73');
      // that one done, nobody else calling: CQ again
      await hear(10, ['W9XYZ G4ABC 73', -6, 900]);
      await over(5, 11);
      expect(sent(5)).toBe('CQ W9XYZ EN37');
      expect(q.seq.auto).toBe(true);
      // both logged as they ended, nothing asked
      await vi.advanceTimersByTimeAsync(0);
      expect([logged, q.logAsk]).toEqual([['K1ABC', 'G4ABC'], null]);
      spy.mockRestore();
      F.drop(1);
    });

    it(`${mode}: another station double-clicked mid-over changes the over at once, its Tx line too`, async () => {
      const F = await import('./ftqso');
      const q = F.of(1, mode, { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
      await at(P - 500);
      q.act((s) => s.backToCq());
      await at(P + 1_200);
      started[0]!.on({ id: started[0]!.id, state: 2, sent: 'CQ W9XYZ EN37' });
      expect(q.txLines.at(-1)!.message).toBe('CQ W9XYZ EN37');
      // well into my CQ: a station double-clicked
      await at(P + 4_000);
      const cq = dec(T0, 'CQ K1ABC FN42', -7);
      heard!([cq], T0);
      await q.doubleClick(cq, []);
      expect(updates.at(-1)).toMatchObject({ id: started[0]!.id, text: 'K1ABC W9XYZ EN37' });
      expect(q.txLines.at(-1)!.message).toBe('K1ABC W9XYZ EN37');
      expect(q.cur!.sent).toBe('K1ABC W9XYZ EN37');
      F.drop(1);
    });
  }

  it('the watchdog: Enable Tx off with a note, the note gone once Enable Tx is back on by a double-click', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    q.act((s) => (s.s.watchdogMin = 1));
    q.act((s) => s.backToCq());
    expect(q.seq.auto).toBe(true);
    // (two minute boundaries with nothing from the operator)
    await at(121_000);
    expect(q.seq.auto).toBe(false);
    expect(q.note).toMatch(/^Tx watchdog: .*Enable Tx is off$/);
    const cq = dec(T0 + 120_000, 'CQ K1ABC FN42', -7);
    await q.doubleClick(cq, []);
    expect(q.seq.auto).toBe(true);
    expect(q.note).toBe('');
    F.drop(1);
  });

  it('in hand: the station called or worked; calling CQ none, the last call kept or not', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7);
    heard!([cq], T0);
    expect(q.inHand).toBeNull();
    await q.doubleClick(cq, []);
    expect(q.inHand?.call).toBe('K1ABC');
    q.act((s) => s.txButton(6));
    expect(q.seq.dxCall).toBe('K1ABC');
    expect(q.inHand).toBeNull();
    q.act((s) => s.txButton(2));
    expect(q.inHand?.call).toBe('K1ABC');
    F.drop(1);
  });

  it('a station coming into hand is looked up (the lookup window): answered by me, or answering my CQ; once each time', async () => {
    const F = await import('./ftqso');
    const looked: string[] = [];
    F.setLookUp((c) => looked.push(c));
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    q.act((s) => (s.s.respondCQ = 'CQ: First'));
    await at(14_500);
    // calling CQ: nobody in hand
    q.act((s) => s.backToCq());
    expect(looked).toEqual([]);
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    // K1ABC answers my CQ, no click anywhere: looked up
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC FN42', -7)], T0 + 30_000);
    await at(46_000);
    expect(looked).toEqual(['K1ABC']);
    // (the QSO going on: not again)
    q.act((s) => s.txButton(3));
    expect(looked).toEqual(['K1ABC']);
    // back to CQ, then a double-click on another CQ
    q.act((s) => s.txButton(6));
    const cq = dec(T0 + 60_000, 'CQ G4ABC IO91', -5, 900);
    heard!([cq], T0 + 60_000);
    await q.doubleClick(cq, []);
    expect(looked).toEqual(['K1ABC', 'G4ABC']);
    F.setLookUp(() => {});
    F.drop(1);
  });

  it('goes back to calling CQ with one click', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7);
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    q.act((s) => s.haltTx());
    expect(q.seq.auto).toBe(false);
    q.act((s) => s.backToCq());
    expect([q.seq.auto, q.seq.dxCall, q.seq.ntx, q.seq.tx[6]]).toEqual([true, '', 6, 'CQ W9XYZ EN37']);
    F.drop(1);
  });

  it('CQ pressed: callers from before it are not answered, those answering it are', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    q.act((s) => (s.s.respondCQ = 'CQ: First'));
    const sent = (i: number) => (started[i] ? (updates.filter((u) => u.id === started[i]!.id && u.text).at(-1)?.text ?? started[i]!.a.text) : undefined);
    // DL3MIB calling me already; CQ pressed in their period
    await at(5_000);
    q.act((s) => s.backToCq());
    await at(14_450);
    heard!([dec(T0, 'W9XYZ DL3MIB JN57', 5)], T0);
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2, sent: 'CQ W9XYZ EN37' });
    // its next call, decoded as my CQ ends (the period before it): still not answered
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    expect(sent(0)).toBe('CQ W9XYZ EN37');
    expect(q.seq.dxCall).toBe('');
    // the period after my CQ: SP6SR answering it, DL3MIB too: the first of them answered
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ SP6SR JO81', 0), dec(T0 + 30_000, 'W9XYZ DL3MIB JN57', 5)], T0 + 30_000);
    await at(46_000);
    expect(sent(1)).toBe('SP6SR W9XYZ +00');
    F.drop(1);
  });

  it('CQ pressed: a reply to it decoded only once the next CQ is on the air is still answered', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    q.act((s) => (s.s.respondCQ = 'CQ: First'));
    const sent = (i: number) => (started[i] ? (updates.filter((u) => u.id === started[i]!.id && u.text).at(-1)?.text ?? started[i]!.a.text) : undefined);
    await at(5_000);
    q.act((s) => s.backToCq());
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2, sent: 'CQ W9XYZ EN37' });
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    // the next CQ on the air before the :30 period's decodes are in
    await at(45_300);
    started[1]!.on({ id: started[1]!.id, state: 2, sent: 'CQ W9XYZ EN37' });
    heard!([dec(T0 + 30_000, 'W9XYZ 9A4ZM JN86', 5, 917)], T0 + 30_000);
    await at(45_500);
    expect(sent(1)).toBe('9A4ZM W9XYZ +05');
    F.drop(1);
  });

  it('never answers my own call heard back', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    q.act((s) => (s.s.respondCQ = 'CQ: First'));
    await at(5_000);
    q.act((s) => s.backToCq());
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2, sent: 'CQ W9XYZ EN37' });
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ W9XYZ EN37', 9), dec(T0 + 30_000, 'W9XYZ W9XYZ/P EN37', 9)], T0 + 30_000);
    await at(46_000);
    expect([final(1).text, q.seq.dxCall]).toEqual(['CQ W9XYZ EN37', '']);
    F.drop(1);
  });

  for (const [what, extra, want] of [
    ['nobody calling: answers the best CQ, a pile-up counting against it', [] as string[], 'G4ABC W9XYZ EN37'],
    ['someone calling me: the caller, not a CQ', ['W9XYZ SP6SR JO81'], 'SP6SR W9XYZ +00'],
  ] as const) {
    it(what, async () => {
      const F = await import('./ftqso');
      const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
      await at(5_000);
      q.act((s) => s.backToCq());
      await at(16_200);
      started[0]!.on({ id: started[0]!.id, state: 2, sent: 'CQ W9XYZ EN37' });
      await at(28_000);
      started[0]!.on({ id: started[0]!.id, state: 3 });
      // :30: two CQs, the stronger with three others calling it; a CQ to NA; a POTA CQ
      await at(44_450);
      const ds = [
        dec(T0 + 30_000, 'CQ G4ABC IO91', -5, 600),
        dec(T0 + 30_000, 'CQ F5XYZ JN18', 3, 900),
        dec(T0 + 30_000, 'F5XYZ K1AAA FN42', -10, 950),
        dec(T0 + 30_000, 'F5XYZ DL1BBB JO50', -10, 960),
        dec(T0 + 30_000, 'F5XYZ OH2CCC KP20', -10, 970),
        dec(T0 + 30_000, 'CQ NA EA1DDD IN73', 9, 1100),
        dec(T0 + 30_000, 'CQ POTA K4EEE EM73', 9, 1200),
        ...extra.map((m) => dec(T0 + 30_000, m, 0, 1300)),
      ];
      heard!(ds, T0 + 30_000);
      await at(46_000);
      expect(final(1).text).toBe(want);
      // (answering a CQ: from my own clean spot, not on the DX's frequency)
      if (!extra.length) expect(final(1).audioHz).toBe(final(0).audioHz);
      F.drop(1);
    });
  }

  it('a station that called while I was busy and stopped: answered at the end, before any CQ', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    await at(5_000);
    q.act((s) => s.backToCq());
    const over = async (k: number, slot: number) => {
      await at(slot + 1_200);
      started[k]!.on({ id: started[k]!.id, state: 2 });
      await at(slot + 13_000);
      started[k]!.on({ id: started[k]!.id, state: 3 });
    };
    await over(0, 15_000);
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC FN42', -7), dec(T0 + 30_000, 'W9XYZ SP3BLK JO82', -12, 1300)], T0 + 30_000);
    await at(45_000);
    expect(final(1).text).toBe('K1ABC W9XYZ -07');
    await over(1, 45_000);
    await at(74_450);
    heard!([dec(T0 + 60_000, 'W9XYZ K1ABC R-10', -8)], T0 + 60_000);
    await over(2, 75_000);
    expect(final(2).text).toBe('K1ABC W9XYZ RR73');
    await at(104_450);
    heard!([dec(T0 + 90_000, 'W9XYZ K1ABC 73', -8)], T0 + 90_000);
    await at(106_000);
    expect(final(3).text).toBe('SP3BLK W9XYZ -12');
    F.drop(1);
  });

  it('nobody calling: a CQ from my own country passed over', async () => {
    const cty = await import('./cty');
    const ent = (iso2: string, continent: string) => ({ name: iso2, iso2, prefix: '', continent, cq: 0, itu: 0, lat: 0, lon: 0 }) as never;
    const spy = vi.spyOn(cty, 'lookup').mockImplementation((c: string) => (/^[WK]\d/.test(c) ? ent('US', 'NA') : /^F/.test(c) ? ent('FR', 'EU') : null));
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    await at(5_000);
    q.act((s) => s.backToCq());
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    await at(44_450);
    heard!([dec(T0 + 30_000, 'CQ K4ABC EM73', 5, 600), dec(T0 + 30_000, 'CQ F5XYZ JN18', -8, 900)], T0 + 30_000);
    await at(46_000);
    expect(final(1).text).toBe('F5XYZ W9XYZ EN37');
    spy.mockRestore();
    F.drop(1);
  });

  it('2 CQs nobody answered: the Tx moved to the least interference, 100 Hz or more away', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    q.setClearTx(true);
    await at(5_000);
    q.act((s) => s.backToCq());
    const over = async (k: number, slot: number) => {
      await at(slot + 1_200);
      started[k]!.on({ id: started[k]!.id, state: 2 });
      await at(slot + 13_000);
      started[k]!.on({ id: started[k]!.id, state: 3 });
    };
    await over(0, 15_000);
    const f0 = final(0).audioHz;
    // strong stations all over but 2000-2100 (none calling me, no CQ to answer)
    const hz: number[] = [];
    for (let f = 300; f < 2700; f += 60) if (f < 1950 || f > 2100) hz.push(f);
    const busy = (t: number) => hz.map((f) => dec(t, 'K1ABC G4XYZ IO91', 5, f));
    await at(44_450);
    heard!(busy(T0 + 30_000), T0 + 30_000);
    await over(1, 45_000);
    expect(final(1).audioHz).toBe(f0);
    await at(74_450);
    heard!(busy(T0 + 60_000), T0 + 60_000);
    await at(76_000);
    const f2 = final(2).audioHz;
    expect(Math.abs(f2 - f0)).toBeGreaterThanOrEqual(100);
    expect(f2 > 1750 && f2 < 2250).toBe(true);
    F.drop(1);
  });

  it('nobody calling: a CQ from a station in the log on this band and mode (B4) passed over', async () => {
    const LB = await import('./logbook');
    const spy = vi.spyOn(LB, 'markNow').mockImplementation((c: string, band: string, mode: string) => (c === 'F5XYZ' && band === '20m' && mode === 'FT8' ? 'b4' : null));
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    await at(5_000);
    q.act((s) => s.backToCq());
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    await at(44_450);
    heard!([dec(T0 + 30_000, 'CQ F5XYZ JN18', 5, 900), dec(T0 + 30_000, 'CQ G4ABC IO91', -9, 600)], T0 + 30_000);
    await at(46_000);
    expect(final(1).text).toBe('G4ABC W9XYZ EN37');
    spy.mockRestore();
    F.drop(1);
  });

  it('the DX answers someone else on my frequency: dropped, the run goes on (Enable Tx kept)', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7, 1500);
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    q.act((s) => (s.txFreq = 1500));
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    await at(44_450);
    heard!([dec(T0 + 30_000, 'R4HHN K1ABC -05', 2, 1500)], T0 + 30_000);
    await at(46_000);
    expect(q.seq.auto).toBe(true);
    expect(final(1).text).toBe('CQ W9XYZ EN37');
    F.drop(1);
  });

  // (K1ABC answered from its CQ; then each period of its: `them(k)` heard (k from 1); my overs keyed and ended)
  const calling = async (F: typeof import('./ftqso'), them: (k: number) => FtDecode[], overs: number, setup?: (q: import('./ftqso').FtQso) => void) => {
    const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
    setup?.(q);
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7, 1500);
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    for (let k = 0; k < overs; k++) {
      const slot = 15_000 + 30_000 * k;
      await at(slot + 1_200);
      started[k]!.on({ id: started[k]!.id, state: 2 });
      await at(slot + 13_000);
      started[k]!.on({ id: started[k]!.id, state: 3 });
      await at(slot + 29_450);
      heard!(them(k + 1), T0 + 30_000 * (k + 1));
    }
    await at(15_000 + 30_000 * overs + 1_000);
    return q;
  };
  const stillCq = (k: number) => [dec(T0 + 30_000 * k, 'CQ K1ABC FN42', -7, 1500)];
  const busy = (k: number) => [dec(T0 + 30_000 * k, `W${k}AA K1ABC -10`, -7, 2600)];

  it(`never past ${HARD_CAP} overs to one station, even with Give up after: never`, async () => {
    const F = await import('./ftqso');
    const q = await calling(F, stillCq, HARD_CAP, (q) => q.act((s) => (s.s.maxCalls = 0)));
    for (let i = 0; i < HARD_CAP; i++) expect(final(i).text).toBe('K1ABC W9XYZ EN37');
    expect(final(HARD_CAP).text).toBe('CQ W9XYZ EN37');
    expect(q.seq.auto).toBe(true);
    F.drop(1);
  });

  it('the DX still calling CQ (free, not hearing me): up to the DX calls, the Tx moved after 2 unanswered, once', async () => {
    const F = await import('./ftqso');
    await calling(F, stillCq, 5, (q) => {
      q.setClearTx(true);
      q.act((s) => ((s.s.maxCalls = 3), (s.s.dxCalls = 5)));
    });
    expect([0, 1, 2, 3, 4].map((i) => final(i).text)).toEqual(Array(5).fill('K1ABC W9XYZ EN37'));
    expect(final(5).text).toBe('CQ W9XYZ EN37');
    expect(final(1).audioHz).toBe(final(0).audioHz);
    expect(final(2).audioHz).not.toBe(final(1).audioHz);
    expect([3, 4].map((i) => final(i).audioHz)).toEqual([final(2).audioHz, final(2).audioHz]);
    F.drop(1);
  });

  it('2 calls to a busy station unanswered: the third from the quietest spot (Clear Tx), then given up', async () => {
    const F = await import('./ftqso');
    // (someone on my frequency: the quietest spot is elsewhere)
    const crowded = (k: number) => [...busy(k), dec(T0 + 30_000 * k, 'CQ DL1XX JO62', -3, final(0)?.audioHz ?? 1500)];
    await calling(F, crowded, 3, (q) => q.setClearTx(true));
    expect([0, 1, 2].map((i) => final(i).text)).toEqual(Array(3).fill('K1ABC W9XYZ EN37'));
    expect(final(1).audioHz).toBe(final(0).audioHz);
    expect(final(2).audioHz).not.toBe(final(1).audioHz);
    expect(final(3).text).toBe('CQ W9XYZ EN37');
    F.drop(1);
  });

  it('Clear Tx off: the Tx stays where it is however many calls go unanswered', async () => {
    const F = await import('./ftqso');
    await calling(F, busy, 3);
    expect(new Set([0, 1, 2].map((i) => final(i).audioHz)).size).toBe(1);
    F.drop(1);
  });

  it('the DX busy with others (not on my frequency): given up after the usual 3', async () => {
    const F = await import('./ftqso');
    await calling(F, busy, 3);
    expect([0, 1, 2].map((i) => final(i).text)).toEqual(Array(3).fill('K1ABC W9XYZ EN37'));
    expect(final(3).text).toBe('CQ W9XYZ EN37');
    F.drop(1);
  });

  it('given up on, then the page loaded again: its CQ still not answered within the wait', async () => {
    const F = await import('./ftqso');
    await calling(F, busy, 3);
    F.drop(1);
    const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
    const n = started.length;
    q.act((s) => s.backToCq());
    const slot = 15_000 + 30_000 * 4;
    await at(slot + 1_200);
    started[n]!.on({ id: started[n]!.id, state: 2 });
    await at(slot + 13_000);
    started[n]!.on({ id: started[n]!.id, state: 3 });
    await at(slot + 29_450);
    heard!([dec(T0 + 30_000 * 5, 'CQ K1ABC FN42', 5, 1500)], T0 + 30_000 * 5);
    await at(slot + 31_000);
    expect(final(n + 1).text).toBe('CQ W9XYZ EN37');
    F.drop(1);
  });

  it('a station in the log calling me afresh: not answered (no new contact), the next caller instead', async () => {
    const LB = await import('./logbook');
    const spy = vi.spyOn(LB, 'markNow').mockImplementation((c: string) => (c === 'K1ABC' ? 'b4' : null));
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
    await at(5_000);
    q.act((s) => s.backToCq());
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC FN42', -3, 900), dec(T0 + 30_000, 'W9XYZ SP3BLK JO82', -12, 1300)], T0 + 30_000);
    await at(46_000);
    expect(final(1).text).toBe('SP3BLK W9XYZ -12');
    spy.mockRestore();
    F.drop(1);
  });

  it("after a QSO: my own CQ first, another station's CQ answered only once mine went unanswered", async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
    await at(5_000);
    q.act((s) => s.backToCq());
    const over = async (k: number, slot: number) => {
      await at(slot + 1_200);
      started[k]!.on({ id: started[k]!.id, state: 2 });
      await at(slot + 13_000);
      started[k]!.on({ id: started[k]!.id, state: 3 });
    };
    await over(0, 15_000);
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC FN42', -7)], T0 + 30_000);
    await over(1, 45_000);
    await at(74_450);
    heard!([dec(T0 + 60_000, 'W9XYZ K1ABC R-10', -8)], T0 + 60_000);
    await over(2, 75_000);
    expect(final(2).text).toBe('K1ABC W9XYZ RR73');
    await at(104_450);
    heard!([dec(T0 + 90_000, 'W9XYZ K1ABC 73', -8), dec(T0 + 90_000, 'CQ F5XYZ JN18', 3, 900)], T0 + 90_000);
    await over(3, 105_000);
    expect(final(3).text).toBe('CQ W9XYZ EN37');
    await at(134_450);
    heard!([dec(T0 + 120_000, 'CQ F5XYZ JN18', 3, 900)], T0 + 120_000);
    await at(136_000);
    expect(final(4).text).toBe('F5XYZ W9XYZ EN37');
    F.drop(1);
  });

  it('the Tx marker dragged during an over: the over moved at most every 250 ms, ending where it was dropped', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
    await at(10_000);
    q.enableTx(true);
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    const id = started[0]!.id;
    // (a drag: a move every 16 ms for a second)
    for (let i = 0; i <= 60; i++) {
      q.setTxFreq(700 + i * 5);
      await vi.advanceTimersByTimeAsync(16);
    }
    await vi.advanceTimersByTimeAsync(300);
    const u = updates.filter((u) => u.id === id && u.audioHz);
    expect(u.length).toBeGreaterThan(2);
    expect(u.length).toBeLessThanOrEqual(6);
    expect(u.at(-1)!.audioHz).toBe(1000);
    F.drop(1);
  });

  it('a band change: the QSO there dropped (its station not called on the new band), and never while my over is on the air', async () => {
    const F = await import('./ftqso');
    let dial = 7_074_000;
    const q = F.of(1, 'ft8', { dialHz: () => dial, source: () => 'FT8 on A' });
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7, 1500);
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    // (asked for mid-over: waits for it to end, Enable Tx off meanwhile)
    let moved = false;
    q.whenOff(() => ((dial = 3_573_000), (moved = true)));
    expect(moved).toBe(false);
    expect(q.seq.auto).toBe(false);
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    expect(moved).toBe(true);
    await at(29_000);
    expect(q.seq.dxCall).toBe('');
    expect(q.note).toMatch(/Enable Tx off/);
    // (a band change with Enable Tx on and nothing on the air: off at once)
    q.enableTx(true);
    dial = 7_074_000;
    await at(29_400);
    expect(q.seq.auto).toBe(false);
    dial = 3_573_000;
    await at(29_600);
    q.enableTx(true);
    await at(44_000);
    expect(final(1).text).toBe('CQ W9XYZ EN37');
    F.drop(1);
  });

  // (my CQ at 15 s, nobody answering; then `heard` the period after it, at 44.45 s)
  const cqThen = async (F: typeof import('./ftqso'), decs: (t: number) => FtDecode[], setup?: (q: import('./ftqso').FtQso) => void) => {
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    setup?.(q);
    await at(5_000);
    q.act((s) => s.backToCq());
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    await at(44_450);
    heard!(decs(T0 + 30_000), T0 + 30_000);
    await at(46_000);
    return q;
  };

  it('the hunt: the station it chose gets 2 calls (Give up after), then CQ', async () => {
    const F = await import('./ftqso');
    const cq = (t: number) => [dec(t, 'CQ F5XYZ JN18', -8, 900)];
    const q = await cqThen(F, cq);
    expect(q.seq.s.huntCalls).toBe(2);
    expect(final(1).text).toBe('F5XYZ W9XYZ EN37');
    started[1]!.on({ id: started[1]!.id, state: 2 });
    await at(58_000);
    started[1]!.on({ id: started[1]!.id, state: 3 });
    await at(74_450);
    heard!(cq(T0 + 60_000), T0 + 60_000);
    await at(76_200);
    expect(final(2).text).toBe('F5XYZ W9XYZ EN37');
    started[2]!.on({ id: started[2]!.id, state: 2 });
    await at(88_000);
    started[2]!.on({ id: started[2]!.id, state: 3 });
    await at(104_450);
    heard!(cq(T0 + 90_000), T0 + 90_000);
    await at(106_000);
    expect(final(3).text).toBe('CQ W9XYZ EN37');
    expect(q.note).toMatch(/No answer from F5XYZ after 2 calls/);
    F.drop(1);
  });

  it('the hunt: only the countries chosen', async () => {
    const cty = await import('./cty');
    const ent = (name: string, continent: string) => ({ name, iso2: name, prefix: '', continent, cq: 0, itu: 0, lat: 0, lon: 0 }) as never;
    const spy = vi.spyOn(cty, 'lookup').mockImplementation((c: string) => (/^[WK]\d/.test(c) ? ent('United States', 'NA') : /^F/.test(c) ? ent('France', 'EU') : /^JA/.test(c) ? ent('Japan', 'AS') : null));
    const F = await import('./ftqso');
    await cqThen(F, (t) => [dec(t, 'CQ F5XYZ JN18', 5, 900), dec(t, 'CQ JA1ABC PM95', -15, 1200), dec(t, 'CQ K4ABC EM73', 0, 600)], (q) =>
      q.act((s) => ((s.s.huntCountries = 'Japan|United States'), (s.s.huntContinents = 'AS'), (s.s.skipHome = false))),
    );
    expect(final(1).text).toBe('JA1ABC W9XYZ EN37');
    spy.mockRestore();
    F.drop(1);
  });

  it('the hunt, hearing me only: a CQ without a spot of me passed over, one with answered', async () => {
    const H = await import('./hearing');
    const F = await import('./ftqso');
    const spot = { rx: 'F5XYZ', rxGrid: 'JN18', hz: 14_074_500, band: '20m', mode: 'FT8', snr: -14, tMs: T0, gotMs: T0 };
    H.useHearing.setState({ spots: [spot] });
    await cqThen(F, (t) => [dec(t, 'CQ G4ABC IO91', 9, 900), dec(t, 'CQ F5XYZ JN18', -16, 1200)], (q) => q.act((s) => (s.s.huntBy = 'only')));
    expect(final(1).text).toBe('F5XYZ W9XYZ EN37');
    expect(F.existing(1)!.note).toMatch(/hears me -14 dB/);
    F.drop(1);
    H.useHearing.setState({ spots: [] });
  });

  it('the hunt, chasing finishing stations too: one sending its RR73 to another called; by default only CQs', async () => {
    const F = await import('./ftqso');
    await cqThen(F, (t) => [dec(t, 'G4XYZ EA1ZZ RR73', -6, 900)], (q) => q.act((s) => ((s.s.huntWho = 'free'), (s.s.skipHome = false))));
    expect(final(1).text).toBe('EA1ZZ W9XYZ EN37');
    expect(F.existing(1)!.note).toMatch(/calling EA1ZZ, finishing its QSO/);
    F.drop(1);
  });

  it('the hunt by default: a station finishing its QSO not called (CQs only)', async () => {
    const F = await import('./ftqso');
    await cqThen(F, (t) => [dec(t, 'G4XYZ EA1ZZ RR73', -6, 900)], (q) => q.act((s) => (s.s.skipHome = false)));
    expect(final(1).text).toBe('CQ W9XYZ EN37');
    F.drop(1);
  });

  it('the hunt skips Tx1 when skip is ticked: its report first', async () => {
    const F = await import('./ftqso');
    await cqThen(F, (t) => [dec(t, 'CQ F5XYZ JN18', -8, 900)], (q) =>
      q.act((s) => {
        s.s.tx1Enabled = false;
        s.tx1Enabled = false;
      }),
    );
    expect(final(1).text).toBe('F5XYZ W9XYZ -08');
    F.drop(1);
  });

  it('the hunt by priority: a new continent before a stronger station from a country worked already', async () => {
    const cty = await import('./cty');
    const C = await import('./candidates');
    const ent = (name: string, continent: string) => ({ name, iso2: name, prefix: '', continent, cq: 0, itu: 0, lat: 0, lon: 0 }) as never;
    const spy = vi.spyOn(cty, 'lookup').mockImplementation((c: string) => (/^[WK]\d/.test(c) ? ent('United States', 'NA') : /^F/.test(c) ? ent('France', 'EU') : /^JA/.test(c) ? ent('Japan', 'AS') : null));
    const w = { qsos: 2, countries: new Map([['France', { n: 1, continent: 'EU', iso2: 'FR', calls: ['F1AA'] }]]), grids: new Map([['JN18', { n: 1, calls: ['F1AA'], lastMs: 0 }], ['PM95', { n: 1, calls: ['JA9ZZ'], lastMs: 0 }]]), continents: new Set(['EU', 'NA']) };
    const ww = vi.spyOn(C, 'workedOn').mockReturnValue(w as never);
    const F = await import('./ftqso');
    await cqThen(F, (t) => [dec(t, 'CQ F5XYZ JN18', 8, 900), dec(t, 'CQ JA1ABC PM95', -16, 1200)], (q) => q.act((s) => (s.s.skipHome = false)));
    expect(final(1).text).toBe('JA1ABC W9XYZ EN37');
    expect(F.existing(1)!.note).toMatch(/new continent/);
    F.drop(1);
    spy.mockRestore();
    ww.mockRestore();
  });

  it.each([
    ['hears', 'F5XYZ W9XYZ EN37'],
    ['signal', 'JA1ABC W9XYZ EN37'],
  ] as const)('the hunt ranked by %s: hears me first, one hearing me before a new continent that may not; by signal the priority first', async (by, want) => {
    const cty = await import('./cty');
    const C = await import('./candidates');
    const H = await import('./hearing');
    const ent = (name: string, continent: string) => ({ name, iso2: name, prefix: '', continent, cq: 0, itu: 0, lat: 0, lon: 0 }) as never;
    const spy = vi.spyOn(cty, 'lookup').mockImplementation((c: string) => (/^[WK]\d/.test(c) ? ent('United States', 'NA') : /^F/.test(c) ? ent('France', 'EU') : /^JA/.test(c) ? ent('Japan', 'AS') : null));
    const w = { qsos: 2, countries: new Map([['France', { n: 1, continent: 'EU', iso2: 'FR', calls: ['F1AA'] }]]), grids: new Map([['JN18', { n: 1, calls: ['F1AA'], lastMs: 0 }], ['PM95', { n: 1, calls: ['JA9ZZ'], lastMs: 0 }]]), continents: new Set(['EU', 'NA']) };
    const ww = vi.spyOn(C, 'workedOn').mockReturnValue(w as never);
    H.useHearing.setState({ spots: [{ rx: 'F5XYZ', rxGrid: 'JN18', hz: 14_074_500, band: '20m', mode: 'FT8', snr: -14, tMs: T0, gotMs: T0 }] });
    const F = await import('./ftqso');
    const band = (t: number) => [dec(t, 'CQ F5XYZ JN18', -12, 900), dec(t, 'CQ JA1ABC PM95', 4, 1200)];
    await cqThen(F, band, (q) => q.act((s) => ((s.s.skipHome = false), (s.s.huntBy = by))));
    expect(final(1).text).toBe(want);
    F.drop(1);
    H.useHearing.setState({ spots: [] });
    spy.mockRestore();
    ww.mockRestore();
  });

  it('the hunt: a station hearing me that never answers, given up on: counted, ignored at the limit, then never hunted', async () => {
    const H = await import('./hearing');
    const C = await import('./candidates');
    C.unignore('all');
    const F = await import('./ftqso');
    H.useHearing.setState({ spots: [{ rx: 'F5XYZ', rxGrid: 'JN18', hz: 14_074_500, band: '20m', mode: 'FT8', snr: -14, tMs: T0, gotMs: T0 }] });
    const cq = (t: number) => [dec(t, 'CQ F5XYZ JN18', -8, 900)];
    const q = await cqThen(F, cq, (q) => q.act((s) => ((s.s.ignoreAfter = 1), (s.s.skipHome = false))));
    expect(final(1).text).toBe('F5XYZ W9XYZ EN37');
    for (const [k, t] of [[1, 45_000], [2, 75_000]] as const) {
      started[k]!.on({ id: started[k]!.id, state: 2 });
      await at(t + 13_000);
      started[k]!.on({ id: started[k]!.id, state: 3 });
      await at(t + 29_450);
      heard!(cq(T0 + t + 15_000), T0 + t + 15_000);
      await at(t + 31_200);
    }
    expect(final(3).text).toBe('CQ W9XYZ EN37');
    expect(q.note).toMatch(/it hears me: ignored now/);
    expect(C.isIgnored('F5XYZ')).toBe(true);
    C.unignore('all');
    H.useHearing.setState({ spots: [] });
    F.drop(1);
  });

  describe('the never-answer list', () => {
    const NEVER = 'F5XYZ';
    beforeEach(async () => {
      const N = await import('./never');
      N.add(NEVER);
      onTestFinished(() => N.remove([NEVER]));
    });

    for (const respond of ['CQ: First', 'CQ: Max Dist', 'CQ: Max dB', 'CQ: Min dB'] as const)
      it(`${respond}: calling me alone, my CQ goes on; with another, the other is answered`, async () => {
        const F = await import('./ftqso');
        const snr = respond === 'CQ: Min dB' ? -20 : 5;
        let q = await cqThen(F, (t) => [dec(t, 'W9XYZ F5XYZ JN18', snr, 900)], (q) => q.act((s) => (s.s.respondCQ = respond)));
        expect(final(1).text).toBe('CQ W9XYZ EN37');
        expect(q.seq.dxCall).toBe('');
        F.drop(1);
        started.length = 0;
        vi.setSystemTime(T0);
        for (const first of [true, false]) {
          q = await cqThen(F, (t) => {
            const a = dec(t, 'W9XYZ F5XYZ JN18', snr, 900);
            const b = dec(t, 'W9XYZ K1ABC FN42', -10, 1200);
            return first ? [a, b] : [b, a];
          }, (q) => q.act((s) => (s.s.respondCQ = respond)));
          expect(final(1).text).toBe('K1ABC W9XYZ -10');
          F.drop(1);
          started.length = 0;
          vi.setSystemTime(T0);
        }
      });

    it('the hunt: its CQ, or its RR73 to another, not answered', async () => {
      const F = await import('./ftqso');
      for (const msg of ['CQ F5XYZ JN18', 'K0ZZ F5XYZ RR73', 'CQ F5XYZ/P JN18']) {
        await cqThen(F, (t) => [dec(t, msg, 8, 900)], (q) => q.act((s) => ((s.s.huntWho = 'free'), (s.s.skipHome = false), (s.s.huntBy = 'signal'))));
        expect(final(1).text, msg).toBe('CQ W9XYZ EN37');
        F.drop(1);
        started.length = 0;
        vi.setSystemTime(T0);
      }
      // (the same without the list: answered)
      (await import('./never')).remove([NEVER]);
      await cqThen(F, (t) => [dec(t, 'CQ F5XYZ JN18', 8, 900)], (q) => q.act((s) => (s.s.skipHome = false)));
      expect(final(1).text).toBe('F5XYZ W9XYZ EN37');
      F.drop(1);
    });

    // (K1ABC in hand: it answered my CQ, my report to it went)
    const working = async (F: typeof import('./ftqso')) => {
      const q = await cqThen(F, (t) => [dec(t, 'W9XYZ K1ABC FN42', -7)], (q) => q.act((s) => (s.s.respondCQ = 'CQ: Max dB')));
      started[1]!.on({ id: started[1]!.id, state: 2 });
      await at(58_000);
      started[1]!.on({ id: started[1]!.id, state: 3 });
      await at(74_450);
      return q;
    };

    it('the DX gone quiet: not answered instead of it', async () => {
      const F = await import('./ftqso');
      const q = await working(F);
      heard!([dec(T0 + 60_000, 'W9XYZ F5XYZ JN18', 5, 900)], T0 + 60_000);
      await at(76_000);
      expect(final(2).text).toBe('K1ABC W9XYZ -07');
      expect(q.seq.dxCall).toBe('K1ABC');
      F.drop(1);
    });

    it('calling while I was busy: not in the queue for after', async () => {
      const F = await import('./ftqso');
      const q = await working(F);
      q.act((s) => ((s.s.skip73 = true), (s.s.hunt = true), (s.s.skipHome = false), (s.s.logOnRrr = true)));
      heard!([dec(T0 + 60_000, 'W9XYZ K1ABC R-08', -8), dec(T0 + 60_000, 'W9XYZ F5XYZ JN18', 5, 900)], T0 + 60_000);
      await at(76_000);
      started[2]!.on({ id: started[2]!.id, state: 2 });
      await at(88_000);
      started[2]!.on({ id: started[2]!.id, state: 3 });
      await at(104_450);
      heard!([dec(T0 + 90_000, 'W9XYZ K1ABC 73', -8)], T0 + 90_000);
      await at(106_000);
      expect(final(2).text).toBe('K1ABC W9XYZ RR73');
      expect(final(3).text).toBe('CQ W9XYZ EN37');
      F.drop(1);
    });

    it('a double-click on it works, to the QSO’s end; then it is passed over again', async () => {
      const F = await import('./ftqso');
      const LB = await import('./logbook');
      const logged: string[] = [];
      const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f.CALL!), true));
      onTestFinished(() => (spy.mockRestore(), F.drop(1)));
      const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
      q.act((s) => ((s.s.respondCQ = 'CQ: Max dB'), (s.s.skip73 = true)));
      const over = async (k: number, slot: number) => {
        await at(slot + 1_200);
        started[k]!.on({ id: started[k]!.id, state: 2 });
        await at(slot + 13_000);
        started[k]!.on({ id: started[k]!.id, state: 3 });
      };
      await at(14_500);
      const cq = dec(T0, 'CQ F5XYZ JN18', -7);
      heard!([cq], T0);
      await q.doubleClick(cq, []);
      await over(0, 15_000);
      await at(44_450);
      heard!([dec(T0 + 30_000, 'W9XYZ F5XYZ -12', -11)], T0 + 30_000);
      await over(1, 45_000);
      await at(74_450);
      heard!([dec(T0 + 60_000, 'W9XYZ F5XYZ RR73', -10)], T0 + 60_000);
      await over(2, 75_000);
      expect([0, 1, 2].map((i) => final(i).text)).toEqual(['F5XYZ W9XYZ EN37', 'F5XYZ W9XYZ R-11', 'CQ W9XYZ EN37']);
      expect(logged).toEqual(['F5XYZ']);
      // calling me afresh: not answered
      await at(104_450);
      heard!([dec(T0 + 90_000, 'W9XYZ F5XYZ JN18', -10)], T0 + 90_000);
      await at(106_200);
      expect(final(3).text).toBe('CQ W9XYZ EN37');
    });

    it('put on the list with its QSO going on: that QSO is finished', async () => {
      const F = await import('./ftqso');
      const N = await import('./never');
      await working(F);
      N.add('K1ABC');
      onTestFinished(() => N.remove(['K1ABC']));
      heard!([dec(T0 + 60_000, 'W9XYZ K1ABC R-08', -8)], T0 + 60_000);
      await at(76_000);
      expect(final(2).text).toBe('K1ABC W9XYZ RR73');
      F.drop(1);
    });
  });

  it('odd/even smart: CQs unanswered, the run tries the other cycle', async () => {
    const F = await import('./ftqso');
    const q = await cqThen(F, () => [], (q) => q.act((s) => ((s.s.flip = 'smart'), (s.s.flipAfter = 2), (s.s.hunt = false))));
    expect(q.seq.txFirst).toBe(false);
    started[1]!.on({ id: started[1]!.id, state: 2 });
    await at(58_000);
    started[1]!.on({ id: started[1]!.id, state: 3 });
    await at(74_450);
    heard!([], T0 + 60_000);
    await at(76_000);
    expect(q.seq.txFirst).toBe(true);
    expect(q.note).toMatch(/2 CQs unanswered, trying the other half/);
    F.drop(1);
  });

  it('the Run window: Start calls CQ with Enable Tx on; a QSO goes in the run record; Stop and Clear', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
    q.act((s) => (s.s.respondCQ = 'CQ: None'));
    await at(5_000);
    q.startRun();
    expect(q.seq.auto).toBe(true);
    expect(q.seq.s.respondCQ).toBe('CQ: Max dB');
    const over = async (k: number, slot: number) => {
      await at(slot + 1_200);
      started[k]!.on({ id: started[k]!.id, state: 2 });
      await at(slot + 13_000);
      started[k]!.on({ id: started[k]!.id, state: 3 });
    };
    await over(0, 15_000);
    expect(final(0).text).toBe('CQ W9XYZ EN37');
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ K1ABC FN42', -7)], T0 + 30_000);
    await over(1, 45_000);
    await at(74_450);
    heard!([dec(T0 + 60_000, 'W9XYZ K1ABC R-10', -8)], T0 + 60_000);
    await over(2, 75_000);
    expect(final(2).text).toBe('K1ABC W9XYZ RR73');
    expect(q.run.qsos.map((x) => x.call)).toEqual(['K1ABC']);
    expect(q.run.qsos[0]!.hunted).toBe(false);
    expect(q.run.overs).toBe(3);
    expect(q.run.cqs).toBe(1);
    expect(q.run.events.map((e) => e.text)).toContain('Run started');
    expect(q.run.events.some((e) => /^Logged K1ABC/.test(e.text))).toBe(true);
    expect(q.awayAt).toBe(q.seq.touchedAt + 30 * 60_000);
    q.stopRun(false);
    expect(q.seq.auto).toBe(false);
    expect(q.awayAt).toBeNull();
    q.clearRun();
    expect(q.run.qsos).toEqual([]);
    F.drop(1);
  });

  it('odd/even every 2 overs: the over asked for in the old cycle goes (never cut: the server may have keyed it already), the new cycle starting a period after it', async () => {
    const F = await import('./ftqso');
    const q = await cqThen(F, () => [], (q) => q.act((s) => ((s.s.flip = 'every'), (s.s.flipAfter = 2), (s.s.hunt = false))));
    expect(q.seq.txFirst).toBe(false);
    started[1]!.on({ id: started[1]!.id, state: 2 });
    await at(58_000);
    started[1]!.on({ id: started[1]!.id, state: 3 });
    // (the old cycle's next over asked for at 73.5 s, the period before decoded at 74.45 s: moved, that over cancelled)
    await at(74_450);
    heard!([], T0 + 60_000);
    await at(76_000);
    expect(q.seq.txFirst).toBe(true);
    expect(started[2]!.a.slotMs).toBe(T0 + 75_000);
    expect(cancels.some((c) => c.id === started[2]!.id)).toBe(false);
    expect(q.note).toMatch(/Tx → even: 2 overs/);
    await at(76_200);
    started[2]!.on({ id: started[2]!.id, state: 2 });
    await at(88_000);
    started[2]!.on({ id: started[2]!.id, state: 3 });
    // (not at 90 s, straight after the 75 s over: at 120 s)
    await at(100_000);
    expect(started.length).toBe(3);
    await at(119_000);
    expect(started[3]!.a.slotMs).toBe(T0 + 120_000);
    expect(final(3).text).toBe('CQ W9XYZ EN37');
    F.drop(1);
  });

  it('odd/even: an over on the air as it moves goes on, and the next is not back to back with it', async () => {
    const F = await import('./ftqso');
    const q = await cqThen(F, () => [], (q) => q.act((s) => ((s.s.flip = 'every'), (s.s.flipAfter = 2), (s.s.hunt = false))));
    started[1]!.on({ id: started[1]!.id, state: 2 });
    await at(58_000);
    started[1]!.on({ id: started[1]!.id, state: 3 });
    // (the decodes late: my 75 s over already keyed)
    await at(75_100);
    started[2]!.on({ id: started[2]!.id, state: 2 });
    heard!([], T0 + 60_000);
    await at(76_000);
    expect(q.seq.txFirst).toBe(true);
    expect(cancels.some((c) => c.id === started[2]!.id)).toBe(false);
    await at(88_000);
    started[2]!.on({ id: started[2]!.id, state: 3 });
    await at(100_000);
    // (not at 90 s, straight after the 75 s over: at 120 s)
    expect(started.length).toBe(3);
    await at(119_000);
    expect(started[3]!.a.slotMs).toBe(T0 + 120_000);
    F.drop(1);
  });

  it('odd/even: never with Tx even/1st frozen', async () => {
    const F = await import('./ftqso');
    const q = await cqThen(F, () => [], (q) => q.act((s) => ((s.s.flip = 'every'), (s.s.flipAfter = 1), (s.s.hunt = false), (s.s.txFirstFrozen = false))));
    expect(q.seq.txFirst).toBe(false);
    F.drop(1);
  });

  it('the operator timeout: a run making QSO after QSO stops with nobody at the page (the watchdog never trips: each message new)', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    q.act((s) => ((s.s.operatorMin = 10), (s.s.watchdogMin = 6)));
    await at(5_000);
    q.act((s) => s.backToCq());
    // (a new caller every other period: QSO after QSO, every message a new one)
    let k = 0;
    for (let t = 15_000; t < 15 * 60_000; t += 30_000) {
      await at(t + 1_200);
      const x = started[k];
      if (x) {
        x.on({ id: x.id, state: 2 });
        await at(t + 13_000);
        x.on({ id: x.id, state: 3 });
        k++;
      }
      await at(t + 29_450);
      const n = Math.floor((t - 15_000) / 30_000);
      const who = `K${Math.floor(n / 3)}ABC`;
      heard!([dec(T0 + t + 15_000, `W9XYZ ${who} ${['FN42', 'R-10', '73'][n % 3]}`, -7)], T0 + t + 15_000);
    }
    const last = started.at(-1)!.a.slotMs! - T0;
    // (QSOs all along until then: many stations worked, many different messages)
    expect(new Set(started.map((x) => x.a.text.split(' ')[0])).size).toBeGreaterThan(5);
    expect(started.filter((x) => /RR73$/.test(final(started.indexOf(x)).text)).length).toBeGreaterThan(3);
    // (nobody at the page from 5 s: off by 10 min 5 s, the QSO then in hand given at most 3 min more)
    expect(last).toBeLessThan(13 * 60_000 + 5_000);
    expect(last).toBeGreaterThan(9 * 60_000);
    expect(q.seq.auto).toBe(false);
    expect(q.note).toMatch(/No operator action for 10 min/);
    F.drop(1);
  });

  it('reads CQs, minimal ones too', async () => {
    const F = await import('./ftqso');
    const w = (m: string) => m.split(' ');
    expect([w('CQ SP6CA'), w('CQ SP6CA JO80'), w('CQ DX SP6CA JO80'), w('CQ EU SP6CA'), w('CQ POTA K1ABC FN42'), w('CQ EA8/DL1ABC IL18'), w('CQ K1ABC/P FN42')].map((x) => F.cqOf(x))).toEqual([
      { call: 'SP6CA', to: '', grid: '' },
      { call: 'SP6CA', to: '', grid: 'JO80' },
      { call: 'SP6CA', to: 'DX', grid: 'JO80' },
      { call: 'SP6CA', to: 'EU', grid: '' },
      null,
      { call: 'EA8/DL1ABC', to: '', grid: 'IL18' },
      { call: 'K1ABC/P', to: '', grid: 'FN42' },
    ]);
  });

  it('Tx 6 drops the QSO: its station answering again does not take Tx back', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7);
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    q.act((s) => s.callCq());
    expect([q.seq.auto, q.seq.dxCall, q.seq.ntx]).toEqual([true, '', 6]);
    await at(15_000 + 1_200);
    const last = started.at(-1)!;
    expect(updates.filter((u) => u.id === last.id && u.text).at(-1)?.text ?? last.a.text).toBe('CQ W9XYZ EN37');
    // and off stays off
    q.act((s) => s.haltTx());
    q.act((s) => s.callCq());
    expect(q.seq.auto).toBe(false);
    F.drop(1);
  });

  it('starts part way into my slot only while it can still be decoded', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_074_000, source: () => 'FT8 on A' });
    await at(14_500);
    const cq = dec(T0, 'CQ K1ABC FN42', -7);
    heard!([cq], T0);
    // 3 s into my (odd) slot: too late to decode; my next one, 30 s on
    await at(18_000);
    await q.doubleClick(cq, []);
    await at(18_200);
    expect(q.seq.auto).toBe(true);
    expect(started).toHaveLength(0);
    await at(47_000);
    expect(started).toHaveLength(1);
    expect(started[0]!.a.slotMs).toBe(T0 + 45_000);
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

  it('asks for my slot 1.5 s ahead without waiting for the period before’s decodes', async () => {
    const F = await import('./ftqso');
    const q = F.of(3, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on C' });
    q.act((s) => (s.txFirst = false));
    // (the decoder is running: the period before was decoded)
    heard!([], T0 - 15_000);
    await at(10_000);
    q.enableTx(true);
    // my slot is :15; the :00 period's decodes not in yet
    await at(13_400);
    expect(started).toHaveLength(0);
    await at(13_600);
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

// Every way a QSO ends, calling CQ or answering one: the run goes on to CQ with Enable Tx kept on (After a QSO: call
// CQ), logging it once; a station gone silent is given up on and the run goes on; After a QSO: stop ends it, saying so.
describe('a run never stops after a QSO, however it ends', () => {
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
  const CQ = 'CQ W9XYZ EN37';
  const me = (m: string) => `M7TUC W9XYZ ${m}`;
  const they = (m: string) => `W9XYZ M7TUC ${m}`;
  const cqs = (n: number) => Array<string>(n).fill(CQ);
  interface Case {
    name: string;
    /** Calling CQ (they answer it), or answering their CQ. */
    how: 'cq' | 'answer';
    /** Their message in each period I listen in (null: nothing heard from them). */
    theirs: (string | null)[];
    o?: { rrr?: boolean; skip73?: boolean; stop?: boolean; dialog?: boolean };
    mine: string[];
    logged: string[];
    auto?: boolean;
    asks?: string[];
    note?: RegExp;
  }
  const cases: Case[] = [
    { name: 'they call me; my RR73, their 73', how: 'cq', theirs: [they('IO91'), they('R-10'), they('73')], mine: [CQ, me('-09'), me('RR73'), ...cqs(4)], logged: ['M7TUC'] },
    { name: 'they call me; my RR73, nothing back', how: 'cq', theirs: [they('IO91'), they('R-10'), null], mine: [CQ, me('-09'), me('RR73'), ...cqs(4)], logged: ['M7TUC'] },
    { name: 'they call me; my RRR, their 73 (logged as it signs off)', how: 'cq', theirs: [they('IO91'), they('R-10'), they('73')], o: { rrr: true }, mine: [CQ, me('-09'), me('RRR'), ...cqs(4)], logged: ['M7TUC'] },
    { name: 'they call me; my RRR not copied, again, then their 73', how: 'cq', theirs: [they('IO91'), they('R-10'), they('R-10'), they('73')], o: { rrr: true }, mine: [CQ, me('-09'), me('RRR'), me('RRR'), ...cqs(4)], logged: ['M7TUC'] },
    { name: 'they call me; my RRR, then silence: logged as my RRR went, then given up on', how: 'cq', theirs: [they('IO91'), they('R-10'), null, null, null, null], o: { rrr: true }, mine: [CQ, me('-09'), ...Array<string>(5).fill(me('RRR')), ...cqs(3)], logged: ['M7TUC'], note: /No answer from M7TUC after 5 calls/ },
    { name: 'they call me with a report; their RR73, my 73', how: 'cq', theirs: [they('-10'), they('RR73')], mine: [CQ, me('R-09'), me('73'), ...cqs(3)], logged: ['M7TUC'] },
    { name: 'they call me with a report; their RRR, my 73', how: 'cq', theirs: [they('-10'), they('RRR')], mine: [CQ, me('R-09'), me('73'), ...cqs(3)], logged: ['M7TUC'] },
    { name: 'they call me, then silence: given up on', how: 'cq', theirs: [they('IO91'), null, null, null, null], mine: [CQ, ...Array<string>(5).fill(me('-09')), ...cqs(3)], logged: [], note: /No answer from M7TUC after 5 calls/ },
    { name: 'I answer; their RR73, my 73', how: 'answer', theirs: [they('-10'), they('RR73')], mine: [me('EN37'), me('R-09'), me('73'), ...cqs(3)], logged: ['M7TUC'] },
    { name: 'I answer; their RR73, my 73 (Skip 73 off)', how: 'answer', theirs: [they('-10'), they('RR73')], o: { skip73: false }, mine: [me('EN37'), me('R-09'), me('73'), ...cqs(3)], logged: ['M7TUC'] },
    { name: 'I answer; their RRR, my 73', how: 'answer', theirs: [they('-10'), they('RRR')], mine: [me('EN37'), me('R-09'), me('73'), ...cqs(3)], logged: ['M7TUC'] },
    { name: 'I answer; their bare 73 to my roger: my roger again (as WSJT-X), then given up on', how: 'answer', theirs: [they('-10'), they('73'), null, null, null, null], mine: [me('EN37'), ...Array<string>(5).fill(me('R-09')), ...cqs(4)], logged: [], note: /No answer from M7TUC after 5 calls/ },
    { name: 'I answer; never answered: given up on', how: 'answer', theirs: [null, null, null, null, null], mine: [...Array<string>(5).fill(me('EN37')), ...cqs(4)], logged: [], note: /No answer from M7TUC after 5 calls/ },
    { name: 'the log dialog: asked, and the run goes on while it waits', how: 'cq', theirs: [they('IO91'), they('R-10'), they('73')], o: { dialog: true }, mine: [CQ, me('-09'), me('RR73'), ...cqs(4)], logged: [], asks: ['M7TUC'] },
    { name: 'After a QSO: stop: Enable Tx off once it is logged, saying so', how: 'cq', theirs: [they('IO91'), they('R-10'), they('73')], o: { stop: true }, mine: [CQ, me('-09'), me('RR73')], logged: ['M7TUC'], auto: false, note: /QSO over: Enable Tx is off/ },
  ];
  for (const c of cases)
    it(c.name, async () => {
      const o = c.o ?? {};
      const F = await import('./ftqso');
      const LB = await import('./logbook');
      const logged: string[] = [];
      const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f.CALL!), true));
      const q = F.of(1, 'ft8', { dialHz: () => 10_136_000, source: () => 'FT8 on A' });
      q.act((s) => {
        s.s.autoLog = !o.dialog;
        if (o.dialog) [s.s.contestingOnly, s.s.promptToLog] = [true, true];
        if (o.skip73 === false) s.s.skip73 = false;
        if (o.stop) s.s.afterQso = 'stop';
        if (!!o.rrr === s.sendRR73) s.toggleTx4();
      });
      await at(14_500);
      q.startRun();
      if (c.how === 'answer') {
        const cq = dec(T0, 'CQ M7TUC IO91', -7);
        heard!([cq], T0);
        await q.doubleClick(cq, []);
      }
      // (my overs in the odd periods, theirs in the even; each period's decodes at 14.45 s)
      const over = async (k: number, slot: number) => {
        await at(slot + 1_200);
        if (!started[k]) return;
        started[k]!.on({ id: started[k]!.id, state: 2 });
        await at(slot + 13_000);
        started[k]!.on({ id: started[k]!.id, state: 3 });
      };
      await over(0, 15_000);
      for (let k = 0; k < c.theirs.length + 3; k++) {
        const p = 30_000 * (k + 1);
        await at(p + 14_450);
        const t = c.theirs[k];
        heard!(t ? [dec(T0 + p, t)] : [], T0 + p);
        await over(k + 1, p + 15_000);
      }
      await vi.advanceTimersByTimeAsync(0);
      expect(started.map((_, i) => final(i).text)).toEqual(c.mine);
      expect(q.seq.auto).toBe(c.auto ?? true);
      expect(logged).toEqual(c.logged);
      expect(q.logAsks.map((x) => x.call)).toEqual(c.asks ?? []);
      // (the run's record: the QSO once, whether logged now or asked about)
      expect(q.run.qsos.map((x) => x.call)).toEqual(c.logged.length || c.asks?.length ? ['M7TUC'] : []);
      if (c.note) expect(q.run.events.map((e) => e.text).join(' ; ')).toMatch(c.note);
      spy.mockRestore();
      F.drop(1);
    });
});

// The Tx watchdog and a run: a run started in the Run window isn't stopped by it (Away stop is its limit); Enable Tx
// turned on by hand is, as ever; a run stopped and Enable Tx turned on again by hand is operating by hand.
describe('the watchdog and a run', () => {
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
  /** CQ after CQ into silence for `min` minutes: Enable Tx at the end. */
  const silence = async (q: { seq: { auto: boolean } }, fromMs: number, min: number) => {
    for (let p = fromMs; p < fromMs + min * 60_000; p += 15_000) {
      const i = started.findIndex((x) => x.a.slotMs === T0 + p);
      if (i >= 0) {
        await at(p + 1_200);
        started[i]!.on({ id: started[i]!.id, state: 2 });
        await at(p + 13_000);
        started[i]!.on({ id: started[i]!.id, state: 3 });
      } else {
        await at(p + 14_450);
        heard!([], T0 + p);
      }
    }
    return q.seq.auto;
  };
  it('a run: CQ into silence for 10 min with the watchdog at 2 min goes on; Away stop still ends it', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
    q.act((s) => ((s.s.watchdogMin = 2), (s.s.hunt = false), (s.s.flip = 'off'), (s.s.operatorMin = 15)));
    await at(14_500);
    q.startRun();
    expect(q.running).toBe(true);
    expect(await silence(q, 15_000, 10)).toBe(true);
    expect(q.run.events.map((e) => e.text).join(' ; ')).not.toMatch(/watchdog/);
    // (Away stop: 15 min after the last operator action)
    expect(await silence(q, 15_000 + 10 * 60_000, 6)).toBe(false);
    expect(q.note).toMatch(/No operator action for 15 min/);
    expect(q.running).toBe(false);
    F.drop(1);
  });
  it('by hand: Enable Tx on, CQ into silence: the watchdog stops it at 2 min; after a run, Enable Tx by hand is by hand', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
    q.act((s) => ((s.s.watchdogMin = 2), (s.s.hunt = false), (s.s.flip = 'off')));
    await at(14_500);
    q.startRun();
    q.stopRun(false);
    expect(q.running).toBe(false);
    q.enableTx(true);
    expect(q.running).toBe(false);
    expect(await silence(q, 15_000, 4)).toBe(false);
    expect(q.note).toMatch(/Tx watchdog: no operator action for 2 min/);
    F.drop(1);
  });
});

// A run over several QSOs: CQ and the hunt taking turns while nobody calls, never two hunts without a CQ of mine
// between; QSO after QSO, a station calling as the last signs off answered at once.
describe('a run, QSO after QSO', () => {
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
  const C = (call: string, grid: string) => `CQ ${call} ${grid}`;
  const runs: { name: string; theirs: (string[] | null)[]; mine: string[]; logged: string[]; hunts: number; events: string[] }[] = [
    {
      name: 'nobody calling: CQ, a station hunted (2 calls), CQ, the next hunted...',
      theirs: [[C('K1ABC', 'FN42')], [C('K1ABC', 'FN42')], [C('K1ABC', 'FN42')], [C('G4AAA', 'IO91')], [C('G4AAA', 'IO91')], [C('G4AAA', 'IO91')], [C('JA1AA', 'PM95')], [C('JA1AA', 'PM95')]],
      mine: ['CQ W9XYZ EN37', 'K1ABC W9XYZ EN37', 'K1ABC W9XYZ EN37', 'CQ W9XYZ EN37', 'G4AAA W9XYZ EN37', 'G4AAA W9XYZ EN37', 'CQ W9XYZ EN37', 'JA1AA W9XYZ EN37', 'JA1AA W9XYZ EN37'],
      logged: [],
      hunts: 3,
      events: ['Run started', "Nobody calling: answering K1ABC's CQ", 'No answer from K1ABC after 2 calls: calling CQ', "Nobody calling: answering G4AAA's CQ", 'No answer from G4AAA after 2 calls: calling CQ', "Nobody calling: answering JA1AA's CQ"],
    },
    {
      name: 'three QSOs: one calling as the last signs off answered at once, then CQ, then one hunted',
      theirs: [['W9XYZ M7TUC IO91'], ['W9XYZ M7TUC R-10'], ['W9XYZ M7TUC 73', 'W9XYZ G4AAA IO91'], ['W9XYZ G4AAA R-05'], ['W9XYZ G4AAA RR73'], null, [C('JA1AA', 'PM95')], ['W9XYZ JA1AA R-15'], ['W9XYZ JA1AA RR73'], null],
      mine: ['CQ W9XYZ EN37', 'M7TUC W9XYZ -09', 'M7TUC W9XYZ RRR', 'G4AAA W9XYZ -09', 'G4AAA W9XYZ RRR', 'G4AAA W9XYZ 73', 'CQ W9XYZ EN37', 'JA1AA W9XYZ EN37', 'JA1AA W9XYZ RRR', 'JA1AA W9XYZ 73', 'CQ W9XYZ EN37'],
      logged: ['M7TUC', 'G4AAA', 'JA1AA'],
      hunts: 1,
      events: ['Run started', 'Logged M7TUC', 'Logged G4AAA', "Nobody calling: answering JA1AA's CQ", 'Logged JA1AA'],
    },
  ];
  for (const r of runs)
    it(r.name, async () => {
      const theirs = r.theirs;
      const F = await import('./ftqso');
      const LB = await import('./logbook');
      const logged: string[] = [];
      const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f.CALL!), true));
      const q = F.of(1, 'ft8', { dialHz: () => 10_136_000, source: () => 'FT8 on A' });
      q.act((s) => {
        s.s.autoLog = true;
        if (s.sendRR73) s.toggleTx4();
      });
      await at(14_500);
      q.startRun();
      const over = async (k: number, slot: number) => {
        await at(slot + 1_200);
        if (!started[k]) return;
        started[k]!.on({ id: started[k]!.id, state: 2 });
        await at(slot + 13_000);
        started[k]!.on({ id: started[k]!.id, state: 3 });
      };
      await over(0, 15_000);
      for (let k = 0; k < theirs.length; k++) {
        const p = 30_000 * (k + 1);
        await at(p + 14_450);
        heard!((theirs[k] ?? []).map((t, i) => dec(T0 + p, t, -9, 1000 + 300 * i)), T0 + p);
        await over(k + 1, p + 15_000);
      }
      expect(started.map((_, i) => final(i).text)).toEqual(r.mine);
      expect(q.seq.auto).toBe(true);
      expect(logged).toEqual(r.logged);
      expect(q.run.qsos.map((x) => x.call)).toEqual(r.logged);
      expect([q.run.hunts, q.run.overs, q.run.cqs]).toEqual([r.hunts, r.mine.length, r.mine.filter((m) => m.startsWith('CQ ')).length]);
      expect(q.run.events.map((e) => e.text)).toEqual(r.events);
      spy.mockRestore();
      F.drop(1);
    });
});

// A run over a simulated band, for many combinations of the settings: stations call my CQs, answer my calls, miss
// my messages and send theirs again, or go quiet; others call CQ (for the hunt). Whatever happens, the run keeps
// going (Enable Tx never off by itself), sends in every slot of its cycle (never two periods running), logs each QSO
// once and only a real one (reports both ways), and never calls a station past the cap.
describe('a run on a simulated band, every combination of settings', () => {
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

  interface Combo {
    rrr: boolean;
    skip73: boolean;
    watchdog: number;
    maxCalls: number;
    hunt: boolean;
    huntWho: 'cq' | 'free';
    huntBy: 'hears' | 'signal' | 'only';
    operatorMin: number;
    huntCalls: number;
    flip: 'off' | 'smart' | 'every';
    dialog: boolean;
    /** How likely a station copies my message (else it sends its last again, or nothing). */
    copy: number;
    respond: 'CQ: First' | 'CQ: Max Dist' | 'CQ: Max dB' | 'CQ: Min dB';
  }
  const axes = {
    rrr: [false, true],
    skip73: [false, true],
    watchdog: [0, 2, 6],
    maxCalls: [0, 1, 3, 5],
    hunt: [false, true],
    huntWho: ['cq', 'free'] as const,
    huntBy: ['hears', 'signal', 'only'] as const,
    operatorMin: [30, 240],
    huntCalls: [1, 2],
    flip: ['off', 'smart', 'every'] as const,
    dialog: [false, true],
    copy: [0.5, 0.85],
    respond: ['CQ: First', 'CQ: Max Dist', 'CQ: Max dB', 'CQ: Min dB'] as const,
  };
  // (every value of each setting with every value of each other one at least once: pairwise, by a seeded pick;
  // and the settings this run was stopped with on the air)
  let seed = 12345;
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  const pickOf = <T,>(a: readonly T[]) => a[Math.floor(rnd() * a.length)]!;
  const combos: Combo[] = [{ rrr: true, skip73: false, watchdog: 2, maxCalls: 3, hunt: true, huntWho: 'cq', huntBy: 'hears', operatorMin: 30, huntCalls: 2, flip: 'smart', dialog: false, copy: 0.6, respond: 'CQ: Max dB' }];
  const keys = Object.keys(axes) as (keyof typeof axes)[];
  const pairs = new Set<string>();
  for (const a of keys) for (const b of keys) if (a < b) for (const x of axes[a]) for (const y of axes[b]) pairs.add(`${a}=${x}|${b}=${y}`);
  const covered = (c: Combo) => {
    for (const a of keys) for (const b of keys) if (a < b) pairs.delete(`${a}=${c[a]}|${b}=${c[b]}`);
  };
  covered(combos[0]!);
  while (pairs.size) {
    // (the candidate that covers the most pairs not yet covered, of 40)
    let best: Combo | null = null;
    let bestN = -1;
    for (let t = 0; t < 40; t++) {
      const c = Object.fromEntries(keys.map((k) => [k, pickOf(axes[k] as readonly unknown[])])) as unknown as Combo;
      let n = 0;
      for (const a of keys) for (const b of keys) if (a < b && pairs.has(`${a}=${c[a]}|${b}=${c[b]}`)) n++;
      if (n > bestN) [best, bestN] = [c, n];
    }
    combos.push(best!);
    covered(best!);
  }

  const P = 15_000;
  const MINUTES = 20;
  for (const [ci, c] of combos.entries())
    for (const band of [1, 2, 3])
    it(`#${ci} band ${band} ${JSON.stringify(c)}`, async () => {
      const F = await import('./ftqso');
      const LB = await import('./logbook');
      const logged: string[] = [];
      const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f.CALL!), true));
      // (stations never to be answered, that call me, call CQ and finish QSOs, the strongest and the farthest)
      const N = await import('./never');
      N.add('PY*');
      onTestFinished(() => (spy.mockRestore(), F.drop(1), N.remove(['PY*'])));
      const q = F.of(1, 'ft8', { dialHz: () => 7_074_000, source: () => 'FT8 on A' });
      q.act((s) => {
        s.s.autoLog = !c.dialog;
        if (c.dialog) [s.s.contestingOnly, s.s.promptToLog] = [true, true];
        s.s.skip73 = c.skip73;
        s.s.watchdogMin = c.watchdog;
        s.s.maxCalls = c.maxCalls;
        s.s.hunt = c.hunt;
        s.s.huntWho = c.huntWho;
        s.s.huntBy = c.huntBy;
        s.s.huntCalls = c.huntCalls;
        s.s.flip = c.flip;
        s.s.flipAfter = 2;
        s.s.operatorMin = c.operatorMin;
        s.s.respondCQ = c.respond;
        if (c.rrr === s.sendRR73) s.toggleTx4();
      });
      let r = 1000 + ci * 7 + band * 7919;
      const roll = () => ((r = (r * 16807) % 2147483647) / 2147483647);
      let n = 0;
      const fresh = () => `K${++n}AB`;
      const gridOf = (call: string) => `FN${String(10 + (call.length * 7 + n) % 80).padStart(2, '0')}`;
      // each station's last message to me, and what it has had from me (its report, my roger)
      const last = new Map<string, string>();
      const got = new Map<string, { report: boolean; roger: boolean; theirR: boolean }>();
      const reply = (to: string, mine: string): string | null => {
        const w = mine.split(' ');
        const x = w[2] ?? '';
        const g = got.get(to) ?? { report: false, roger: false, theirR: false };
        got.set(to, g);
        let m: string | null = null;
        if (/^[A-R]{2}\d\d$/.test(x)) m = `W9XYZ ${to} -${String(5 + Math.floor(roll() * 15)).padStart(2, '0')}`;
        else if (/^[+-]\d\d$/.test(x)) {
          g.report = true;
          m = `W9XYZ ${to} R-${String(5 + Math.floor(roll() * 15)).padStart(2, '0')}`;
          g.theirR = true;
        } else if (/^R[+-]\d\d$/.test(x)) {
          g.report = true;
          m = `W9XYZ ${to} ${roll() < 0.5 ? 'RR73' : 'RRR'}`;
        } else if (x === 'RRR' || x === 'RR73') {
          g.roger = true;
          m = `W9XYZ ${to} 73`;
        }
        return m;
      };
      await at(14_500);
      q.startRun();
      const offs: string[] = [];
      let partner = '';
      for (let p = P; p < MINUTES * 60_000; p += P) {
        const slot = T0 + p;
        // (an over asked for and let go before its slot: the server says so, and it isn't sent)
        await at(p - 200);
        for (const x of started) if (x.a.slotMs === slot && cancels.some((k) => k.id === x.id)) x.on({ id: x.id, state: 4 });
        const mine = started.findIndex((x) => x.a.slotMs === slot && !cancels.some((k) => k.id === x.id));
        if (mine >= 0) {
          await at(p + 1_200);
          started[mine]!.on({ id: started[mine]!.id, state: 2 });
          await at(p + 13_000);
          started[mine]!.on({ id: started[mine]!.id, state: 3 });
          continue;
        }
        await at(p + 14_450);
        const decs: string[] = [];
        // (the other stations: a CQ or two, for the hunt)
        if (roll() < 0.8) decs.push(`CQ ${fresh()} FN42`);
        if (roll() < 0.4) decs.push(`K0ZZ ${fresh()} RR73`);
        // (answering my over in the period before, or not)
        const prev = started.findIndex((x) => x.a.slotMs === slot - P && !cancels.some((k) => k.id === x.id));
        if (prev >= 0) {
          const text = final(prev).text;
          if (text.startsWith('CQ ')) {
            if (roll() < 0.45) {
              partner = fresh();
              decs.push(roll() < 0.7 ? `W9XYZ ${partner} ${gridOf(partner)}` : `W9XYZ ${partner} -${String(5 + Math.floor(roll() * 15)).padStart(2, '0')}`);
            }
          } else {
            const to = text.split(' ')[0]!;
            if (roll() < c.copy) {
              const m = reply(to, text);
              if (m) {
                decs.push(m);
                last.set(to, m);
              }
            } else if (last.has(to) && roll() < 0.5) decs.push(last.get(to)!);
          }
        }
        const never: string[] = [];
        if (roll() < 0.5) never.push(`W9XYZ PY${n % 10}ZZ GG66`);
        if (roll() < 0.2) never.push(`W9XYZ PY${n % 10}YY -03`);
        if (roll() < 0.5) never.push(`CQ PY${n % 10}XX GG66`);
        if (roll() < 0.3) never.push(`K0ZZ PY${n % 10}WW RR73`);
        const early = roll() < 0.5;
        const own = decs.map((t, i) => dec(slot, t, -12, 600 + 400 * i));
        const theirs = never.map((t, i) => dec(slot, t, c.respond === 'CQ: Min dB' ? -17 : 5, 700 + 400 * i));
        heard!(early ? [...theirs, ...own] : [...own, ...theirs], slot);
        if (!q.seq.auto) offs.push(`${(p / 60_000).toFixed(2)} min: ${q.note}`);
        // (the log dialog answered as it asks)
        while (q.logAsk) q.logAnswer(q.logAsk);
        if (offs.length) break;
      }
      await vi.advanceTimersByTimeAsync(0);
      const sent = started.flatMap((x, i) => (cancels.some((k) => k.id === x.id) ? [] : [{ slot: x.a.slotMs! - T0, text: final(i).text }]));
      // the run went on by itself
      expect(offs).toEqual([]);
      // nobody on the never-answer list sent anything
      expect(sent.filter((s) => /^PY/.test(s.text))).toEqual([]);
      // never two periods running, and no stall: the next over 2 periods on (3 after moving cycle; 4 when a station
      // answered in the other cycle moves it back at once)
      for (let i = 1; i < sent.length; i++) {
        const gap = sent[i]!.slot - sent[i - 1]!.slot;
        expect(gap, `${sent[i - 1]!.text} → ${sent[i]!.text}`).toBeGreaterThanOrEqual(2 * P);
        expect(gap, `${sent[i - 1]!.text} → ${sent[i]!.text}`).toBeLessThanOrEqual(4 * P);
      }
      expect(sent.at(-1)!.slot).toBeGreaterThan(MINUTES * 60_000 - 5 * P);
      // each QSO once, and only with reports both ways
      expect(new Set(logged).size).toBe(logged.length);
      for (const call of logged) expect(got.get(call)?.report, `${call} logged without its report`).toBe(true);
      // never past the cap to one station
      const to = new Map<string, number>();
      for (const s of sent) if (!s.text.startsWith('CQ ')) to.set(s.text.split(' ')[0]!, (to.get(s.text.split(' ')[0]!) ?? 0) + 1);
      for (const [call, k] of to) expect(k, call).toBeLessThanOrEqual(HARD_CAP);
      // and it made QSOs
      expect(logged.length).toBeGreaterThan(0);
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
    // (A even: the slot it's in, part way; B odd: the next, asked for 1.5 s before it)
    expect(started.map((s) => s.a.slotMs)).toEqual([T0]);
    await at(13_600);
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
    await at(28_600);
    expect(started.length).toBe(1);
    expect(started[0]!.a.slotMs).toBe(T0 + 30_000);
    // B turned to later, while A's is only queued: B's replaces it
    b.enableTx(true);
    await at(28_800);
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
    await at(31_000);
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

describe('Hound, on the clock', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(T0);
    mem.clear();
    mem.set('hl2trx.station', JSON.stringify({ call: 'W9XYZ', locator: 'EN37ab' }));
    started.length = 0;
    updates.length = 0;
    cancels.length = 0;
    quiet.clear();
  });
  afterEach(() => vi.useRealTimers());

  /** Hound on, the Fox (KH7Z, on 500 Hz) double-clicked at :14.5. */
  async function calling() {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_095_000, source: () => 'FT8 on A' });
    onTestFinished(() => F.drop(1));
    q.setTxFreq(700);
    q.seq.randomHz = () => 2222;
    q.act((s) => s.setSpecOp('HOUND'));
    await at(14_500);
    const cq = dec(T0, 'CQ KH7Z', -7, 500);
    heard!([cq], T0);
    await q.doubleClick(cq, []);
    return { F, q };
  }
  /** Slot i's over, from its start to its end. */
  async function over(i: number, slot: number) {
    await at(slot + 1_200);
    started[i]!.on({ id: started[i]!.id, state: 2 });
    await at(slot + 13_000);
    started[i]!.on({ id: started[i]!.id, state: 3 });
  }

  it('calls above 1000 Hz past every give-up limit, answers the report on the Fox\'s frequency, repeats 300 Hz off, logs on RR73', async () => {
    const { q } = await calling();
    const LB = await import('./logbook');
    const logged: Record<string, string>[] = [];
    const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f), true));
    onTestFinished(() => spy.mockRestore());
    // six calls, the Fox working others: the run would have given up after 3 (5 for DX)
    for (let i = 0; i < 6; i++) {
      const slot = 15_000 + 30_000 * i;
      await over(i, slot);
      expect(final(i)).toMatchObject({ slotMs: T0 + slot, text: 'KH7Z W9XYZ EN37', audioHz: 2222 });
      await at(slot + 29_450);
      if (i < 5) heard!([dec(T0 + slot + 15_000, 'G4ABC RR73; K1ABC <KH7Z> -12', -8, 500), dec(T0 + slot + 15_000, 'W9XYZ G4XYZ IO91', 3, 1800)], T0 + slot + 15_000);
    }
    // its report to me, on another of its signals, in with my next call asked for already: changed to R + report there
    heard!([dec(T0 + 180_000, 'G4ABC RR73; W9XYZ <KH7Z> -15', -6, 560)], T0 + 180_000);
    await over(6, 195_000);
    expect(final(6)).toMatchObject({ slotMs: T0 + 195_000, text: 'KH7Z W9XYZ R-06', audioHz: 560 });
    // nothing back: the same 300 Hz up
    await at(224_450);
    heard!([dec(T0 + 210_000, 'K1ABC KH7Z -10', -6, 500)], T0 + 210_000);
    await over(7, 225_000);
    expect(final(7)).toMatchObject({ text: 'KH7Z W9XYZ R-06', audioHz: 860 });
    expect(logged).toEqual([]);
    // its RR73 to me, with another's report: logged, and nothing more sent
    await at(254_450);
    heard!([dec(T0 + 240_000, 'W9XYZ RR73; K1ABC <KH7Z> -11', -7, 500)], T0 + 240_000);
    await at(320_000);
    expect(q.seq.auto).toBe(false);
    expect(started.filter((x) => (x.a.slotMs ?? 0) > T0 + 225_000 && !cancels.some((c) => c.id === x.id))).toEqual([]);
    expect(logged.map((x) => [x.CALL, x.RST_SENT, x.RST_RCVD])).toEqual([['KH7Z', '-06', '-15']]);
  });

  it('no call to a Fox goes below 1000 Hz: not set so, dragged so on the air, nor kept from before', async () => {
    const F = await import('./ftqso');
    const env = { dialHz: () => 14_095_000, source: () => 'FT8 on A' };
    const { q } = await calling();
    expect([q.lowestTx, q.seq.txFreq]).toEqual([1000, 2222]);
    // set below: 1000, and why; set above: as asked, the note gone
    q.setTxFreq(400);
    expect([q.seq.txFreq, q.note]).toEqual([1000, 'Hound: calls to a Fox go above 1000 Hz']);
    q.setTxFreq(1700);
    expect([q.seq.txFreq, q.note]).toEqual([1700, '']);
    // dragged down with the call on the air
    await at(16_200);
    started[0]!.on({ id: started[0]!.id, state: 2 });
    for (const f of [1200, 900, 600, 300]) {
      q.setTxFreq(f);
      await at(Date.now() - T0 + 600);
    }
    expect(q.seq.txFreq).toBe(1000);
    expect(updates.flatMap((u) => u.audioHz ?? []).every((f) => f >= 1000)).toBe(true);
    await at(28_000);
    started[0]!.on({ id: started[0]!.id, state: 3 });
    // answering its report: on its frequency, moved as I like, and back above when the QSO is over
    await at(44_450);
    heard!([dec(T0 + 30_000, 'W9XYZ KH7Z -15', -6, 560)], T0 + 30_000);
    await at(44_700);
    expect([q.seq.ntx, q.seq.txFreq, q.lowestTx]).toEqual([3, 560, 100]);
    q.setTxFreq(520);
    expect(q.seq.txFreq).toBe(520);
    q.setTxFreq(560);
    await over(1, 45_000);
    expect(final(1)).toMatchObject({ text: 'KH7Z W9XYZ R-06', audioHz: 560 });
    await at(74_450);
    heard!([dec(T0 + 60_000, 'W9XYZ KH7Z RR73', -6, 560)], T0 + 60_000);
    await at(74_700);
    expect([q.seq.auto, q.lowestTx, q.seq.txFreq]).toEqual([false, 1000, 2222]);
    // Hound off: anywhere again. Kept from before, with Hound on as the page opens
    q.act((s) => s.setSpecOp('NONE'));
    q.setTxFreq(400);
    expect(q.seq.txFreq).toBe(400);
    F.drop(1);
    const kept = Object.fromEntries([...mem].filter(([, v]) => v.includes('"txFreq":400')));
    expect(Object.keys(kept)).toHaveLength(1);
    for (const [k, v] of Object.entries(kept)) mem.set(k, v.replace('"specOp":"NONE"', '"specOp":"HOUND"'));
    const again = F.of(1, 'ft8', env);
    expect(again.hound).toBe(true);
    expect(again.seq.txFreq).toBeGreaterThanOrEqual(1000);
  });

  it('Hound pressed with the Tx below 1000 Hz: moved to a spot clear of who was heard in my periods', async () => {
    const F = await import('./ftqso');
    const busy = [1050, 1300, 1550, 1800, 2050, 2300, 2550];
    for (let i = 0; i < 20; i++) {
      const slot = 60_000 * i;
      await at(slot + 14_450);
      const q = F.of(1, 'ft8', { dialHz: () => 14_095_000, source: () => 'FT8 on A' });
      q.setTxFreq(700);
      await at(slot + 29_450);
      heard!(busy.map((f, k) => dec(T0 + slot + 15_000, `KH7Z K${k}ABC FN20`, -5, f)), T0 + slot + 15_000);
      await at(slot + 30_000);
      q.act((s) => s.setSpecOp('HOUND'));
      expect(q.seq.txFreq).toBeGreaterThanOrEqual(1000);
      expect(busy.filter((b) => Math.abs(b - q.seq.txFreq) < 60)).toEqual([]);
      q.act((s) => s.setSpecOp('NONE'));
      F.drop(1);
    }
  });

  it('stops calling after 5 minutes, and goes on when Enable Tx is pressed', async () => {
    const { q } = await calling();
    for (let i = 0; i < 10; i++) await over(i, 15_000 + 30_000 * i);
    await at(330_000);
    expect(q.seq.auto).toBe(false);
    expect(q.note).toContain('called for 5 min');
    expect(started.filter((x) => !cancels.some((c) => c.id === x.id))).toHaveLength(10);
    q.enableTx(true);
    await at(345_000);
    expect(final(started.length - 1).text).toBe('KH7Z W9XYZ EN37');
    expect(q.houndUntil).toBe(T0 + 630_000);
  });

  it('never calls CQ, nor starts a run; a station in the odd periods is no Fox', async () => {
    const F = await import('./ftqso');
    const q = F.of(1, 'ft8', { dialHz: () => 14_095_000, source: () => 'FT8 on A' });
    onTestFinished(() => F.drop(1));
    q.act((s) => s.setSpecOp('HOUND'));
    q.act((s) => s.backToCq());
    q.startRun();
    expect(q.seq.auto).toBe(false);
    q.enableTx(true);
    await at(60_000);
    expect(started).toEqual([]);
    expect(q.note).toBe('Hound: double-click the Fox to call it');
    await q.doubleClick(dec(T0 + 15_000, 'CQ KH7Z', -7, 500), []);
    expect(q.note).toContain(':00 and :30');
    expect(q.seq.dxCall).toBe('');
  });

  it('heeds the Fox\'s part of the passband and spots nothing, only while it\'s on; kept over a reload; FT4 is not Hound', async () => {
    const F = await import('./ftqso');
    const env = { dialHz: () => 14_095_000, source: () => 'FT8 on A' };
    let q = F.of(1, 'ft8', env);
    const now = () => [q.shows({ freq: 1000 }), q.shows({ freq: 1001 }), quiet.has(1)];
    expect(now()).toEqual([true, true, false]);
    q.act((s) => s.setSpecOp('HOUND'));
    expect(now()).toEqual([true, false, true]);
    q.act((s) => (s.s.houndRxAll = true));
    expect(now()).toEqual([true, true, true]);
    F.drop(1);
    expect(quiet.has(1)).toBe(false);
    q = F.of(1, 'ft8', env);
    expect([q.hound, q.seq.ntx, ...now()]).toEqual([true, 1, true, true, true]);
    q.setMode('ft4');
    expect([q.hound, ...now()]).toEqual([false, true, true, false]);
    q.setMode('ft8');
    q.act((s) => s.setSpecOp('NONE'));
    expect([q.hound, ...now()]).toEqual([false, true, true, false]);
    F.drop(1);
  });
});
