// FT2 QSOs on the clock: two of this page's drivers working each other over a pretend band and server, with the time
// there really is: a signal keyed 0.25 s ahead, 2.52 s long, heard at the end of a decoder's window and decoded some time
// after it. And a station that starts its overs late in its slots, as Decodium's do.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { FtDecode } from './decoders/ft';
import type { Working } from './decoders/ft2';

const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage ??= {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
};
(globalThis as { window?: unknown }).window ??= globalThis;

const P = 3750;
const T0 = Date.UTC(2026, 11, 24, 12, 0, 0);
type On = (s: { id: number; state: number; sent?: string; reason?: string }) => void;
interface Over {
  id: number;
  rx: number;
  slotMs: number;
  text: string;
  hz: number;
  startMs: number;
  state: number;
  on: On;
}
const overs: Over[] = [];
const refused: number[] = [];
type Tell = (d: FtDecode[], p: number, more?: boolean) => void;
const tell = new Map<number, Tell>();
const working = new Map<number, Working | null>();
let latency = 150;
/** Where in a period the decoder's windows end: three, or a fast computer's six. */
const SLOW = [3000, 4250, 5500];
const FAST = [3000, 3625, 4250, 4875, 5500, 6125];
let ends = SLOW;
let lost: (o: Over) => boolean = () => false;
let nid = 0;

const [KEYED, WHOLE] = [250, 2520];
const later = (at: number, f: () => void) => void setTimeout(f, Math.max(0, at - Date.now()));

/** What the other end hears of an over: at the first of its windows that has nearly all of it, `latency` later. */
function hear(o: Over, to: number): void {
  if (lost(o)) return;
  const end = o.startMs + WHOLE;
  const main = Math.floor((o.startMs + WHOLE / 2) / P) * P;
  const w = ends.map((e) => main + e).find((e) => e >= end - 200)!;
  later(w + latency, () => {
    const d: FtDecode = { id: ++nid, periodMs: main, mode: 'ft2', snr: -8, dt: (o.startMs - main - 300) / 1000, freq: o.hz, dialHz: 14_084_000, message: o.text, lowConfidence: false, ap: 0 };
    arrivals.push({ to, main, end: w - main, d });
  });
}
const arrivals: { to: number; main: number; end: number; d: FtDecode }[] = [];

vi.mock('./datatx', () => ({
  DataState: { QUEUED: 0, ARMED: 1, ON_AIR: 2, DONE: 3, CANCELLED: 4, REFUSED: 5, FAILED: 6 },
  ready: () => true,
  onChange: () => () => {},
  check: async (_e: string, text: string) => ({ id: 0, ok: true, sent: text, kind: /^TNX/.test(text) ? 'free text' : 'standard', error: '' }),
  // (as the server: refused past 0.42 s; whole, from when it can)
  start: (a: { encoder: string; receiverId: number; slotMs: number; text: string; audioHz: number }, on: On) => {
    const id = overs.length + 1;
    const now = Date.now();
    expect(a.encoder).toBe('ft2');
    const o: Over = { id, rx: a.receiverId, slotMs: a.slotMs, text: a.text, hz: a.audioHz, startMs: Math.max(a.slotMs + 300, now + KEYED), state: 0, on };
    overs.push(o);
    if (now > a.slotMs + 420) {
      o.state = 5;
      later(now, () => on({ id, state: 5, reason: 'too late for that slot' }));
      return id;
    }
    later(o.startMs - KEYED, () => {
      if (o.state !== 0) return;
      o.state = 2;
      on({ id, state: 2, sent: o.text });
      later(o.startMs + WHOLE, () => {
        if (o.state !== 2) return;
        o.state = 3;
        hear(o, 3 - o.rx);
        on({ id, state: 3 });
      });
    });
    return id;
  },
  update: (id: number, c: { text?: string; audioHz?: number }) => {
    const o = overs[id - 1]!;
    if (Date.now() > o.slotMs + 420) {
      refused.push(id);
      later(Date.now(), () => o.on({ id, state: 5, reason: 'too late to change it in this slot' }));
      return;
    }
    if (c.text) o.text = c.text;
    if (c.audioHz) o.hz = c.audioHz;
  },
  cancel: (id: number, now: boolean) => {
    const o = overs[id - 1]!;
    if (o.state === 0 || (now && o.state === 2)) {
      o.state = 4;
      later(Date.now(), () => o.on({ id, state: 4 }));
    }
  },
}));
vi.mock('./decoders/host', () => ({
  instance: (rx: number) => ({ onDecodes: (f: Tell) => (tell.set(rx, f), () => {}), setWorking: (w: Working | null) => void working.set(rx, w) }),
  setNoSpots: () => {},
  onChange: () => () => {},
}));

/** The clock run to `ms` after T0: each decoder tells its windows as they're decoded. */
let at = 0;
async function run(ms: number): Promise<void> {
  for (; at < ms; at += 50) {
    await vi.advanceTimersByTimeAsync(T0 + at + 50 - Date.now());
    const t = Date.now() - latency;
    for (const e of ends) {
      const more = e !== 3000;
      const main = Math.floor((t - e) / P) * P;
      if (t - e - main >= 50) continue;
      for (const [rx, f] of tell) {
        // (a station hears nothing of a period it sends in)
        const mine = overs.some((o) => o.rx === rx && o.state >= 2 && o.state <= 3 && Math.floor((o.startMs + WHOLE / 2) / P) * P === main);
        const got = arrivals.filter((a) => a.to === rx && a.main === main && a.end === e);
        for (const a of got) arrivals.splice(arrivals.indexOf(a), 1);
        if (!more || got.length) f(mine ? [] : got.map((a) => a.d), main, more);
      }
    }
  }
}

const sentBy = (rx: number) => overs.filter((o) => o.rx === rx && o.state === 3);
const logged: string[] = [];

/** Two stations: W9XYZ on receiver 1, K1ABC on 2. */
async function two() {
  const F = await import('./ftqso');
  const LB = await import('./logbook');
  vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(`${f.STATION_CALLSIGN ?? ''}>${f.CALL} ${f.MODE}/${f.SUBMODE ?? ''} ${f.RST_SENT} ${f.RST_RCVD}`), true));
  const make = (rx: number, call: string, locator: string) => {
    mem.set('hl2trx.station', JSON.stringify({ call, locator }));
    const q = F.of(rx, 'ft2', { dialHz: () => 14_084_000, source: () => `FT2 on ${rx}` });
    q.seq.myCall = q.seq.baseCall = call;
    q.seq.myGrid = locator.slice(0, 4);
    q.seq.genStdMsgs('0', true);
    q.act((s) => {
      s.s.hunt = false;
      s.s.flip = 'off';
    });
    return q;
  };
  const a = make(1, 'W9XYZ', 'EN37ab');
  const b = make(2, 'K1ABC', 'FN42ab');
  // (two radios here, not two decoders sharing one)
  (a as unknown as { rivalFor: () => null }).rivalFor = () => null;
  (b as unknown as { rivalFor: () => null }).rivalFor = () => null;
  return { F, a, b };
}

/** Each over whole, in its own slot, never on top of the other station's. */
function check(): void {
  const done = overs.filter((o) => o.state === 3).sort((x, y) => x.startMs - y.startMs);
  for (const o of done) expect(o.startMs - o.slotMs).toBeGreaterThanOrEqual(300);
  for (const o of done) expect(o.startMs - o.slotMs).toBeLessThanOrEqual(670);
  for (let i = 1; i < done.length; i++) expect(done[i]!.startMs).toBeGreaterThan(done[i - 1]!.startMs + WHOLE);
}

describe('FT2 QSOs on the clock', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(T0);
    mem.clear();
    for (const l of [overs, refused, arrivals, logged]) l.length = 0;
    tell.clear();
    working.clear();
    latency = 150;
    ends = SLOW;
    lost = () => false;
    at = 0;
  });
  afterEach(async () => {
    const F = await import('./ftqso');
    F.drop(1);
    F.drop(2);
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  // (decoded at once, as on a fast machine; after the next over was asked for; as it's keyed; and too late for it)
  for (const [ms, sayTo] of [[150, 20_000], [700, 20_000], [1000, 20_000], [1700, 65_000]] as const) {
    it(`a whole QSO between two of these, ${ms} ms to decode`, async () => {
      latency = ms;
      const { a, b } = await two();
      await run(1_000);
      a.act((s) => (s.txFirst = true));
      a.enableTx(true);
      await run(P * 2 + 3_100 + ms);
      expect(sentBy(1).map((o) => o.text)).toContain('CQ W9XYZ EN37');
      const cq: FtDecode = { id: ++nid, periodMs: T0 + P * 2, mode: 'ft2', snr: -8, dt: 0, freq: 1500, dialHz: 14_084_000, message: 'CQ W9XYZ EN37', lowConfidence: false, ap: 0 };
      await b.doubleClick(cq, []);
      expect(b.seq.txFirst).toBe(false);
      await run(P * 2 + sayTo + 10_000);
      a.enableTx(false);
      b.enableTx(false);
      await run(at + 10_000);
      check();
      const mine = [...new Set(sentBy(1).map((o) => o.text))];
      const theirs = [...new Set(sentBy(2).map((o) => o.text))];
      expect(theirs.slice(0, 2)).toEqual(['W9XYZ K1ABC FN42', 'W9XYZ K1ABC R-08']);
      expect(mine.slice(0, 3)).toEqual(['CQ W9XYZ EN37', 'K1ABC W9XYZ -08', 'K1ABC W9XYZ RR73']);
      expect(logged.map((l) => l.split('>')[1]).sort()).toEqual(['K1ABC MFSK/FT2 -08 -08', 'W9XYZ MFSK/FT2 -08 -08']);
      if (ms <= 1000) {
        // no over wasted: the grid, the two reports and RR73 once each, in slots one after another
        const seq = overs.filter((o) => o.state === 3 && !/^CQ/.test(o.text)).sort((x, y) => x.startMs - y.startMs);
        expect(seq.slice(0, 4).map((o) => o.text)).toEqual(['W9XYZ K1ABC FN42', 'K1ABC W9XYZ -08', 'W9XYZ K1ABC R-08', 'K1ABC W9XYZ RR73']);
        expect(seq.slice(1, 4).map((o, i) => o.slotMs - seq[i]!.slotMs)).toEqual([P, P, P]);
      }
      expect(refused).toEqual([]);
    });
  }

  it('messages lost both ways: repeated until heard, the QSO finished', async () => {
    let n = 0;
    lost = (o) => !/^CQ/.test(o.text) && ++n % 3 === 1;
    const { a, b } = await two();
    a.act((s) => {
      s.txFirst = true;
      s.s.maxCalls = 0;
    });
    b.act((s) => (s.s.maxCalls = 0));
    a.enableTx(true);
    await run(P * 2 + 3_300);
    await b.doubleClick({ id: 1, periodMs: T0 + P * 2, mode: 'ft2', snr: -8, dt: 0, freq: 1500, dialHz: 14_084_000, message: 'CQ W9XYZ EN37', lowConfidence: false, ap: 0 }, []);
    expect(working.get(2)).toEqual({ hisCall: 'W9XYZ', progress: 1, rxFreq: 1500 });
    await run(120_000);
    check();
    expect(new Set(logged.map((l) => l.split('>')[1]!.split(' ')[0]))).toEqual(new Set(['K1ABC', 'W9XYZ']));
  });

  // (a fast computer has a window ending 3.625 s into the period: its answer goes in the very next slot)
  for (const [windows, answered] of [[SLOW, 8], [FAST, 6]] as const) it(`answers a station that starts its overs up to 0.68 s into its slots, never two at once: ${windows.length} windows`, async () => {
    ends = windows;
    const { F, a, b } = await two();
    F.drop(2);
    tell.delete(2);
    void b;
    a.act((s) => (s.txFirst = true));
    a.enableTx(true);
    await run(P + 1_000);
    // (its overs, by hand: where in its slot each starts)
    const theirs = (slot: number, into: number, text: string) => {
      const o: Over = { id: -1, rx: 2, slotMs: T0 + slot * P, text, hz: 1200, startMs: T0 + slot * P + into, state: 3, on: () => {} };
      later(o.startMs + WHOLE, () => hear(o, 1));
    };
    theirs(3, 340, 'W9XYZ K1ABC FN42');
    await run(P * 4 + 1_000);
    expect(overs.filter((o) => o.rx === 1).at(-1)!.text).toBe('K1ABC W9XYZ -08');
    // (this one ends 3.24 s into its slot, after the first window: decoded in a later one)
    theirs(5, 720, 'W9XYZ K1ABC R-12');
    await run(P * 9);
    const texts = overs.filter((o) => o.rx === 1 && o.state === 3).map((o) => `${(o.slotMs - T0) / P} ${o.text}`);
    expect(texts.find((t) => / RR73$/.test(t))).toBe(`${answered} K1ABC W9XYZ RR73`);
    expect(logged.map((l) => l.split('>')[1])).toEqual(['K1ABC MFSK/FT2 -08 -12']);
    check();
  });

  it('a late caller counts: my CQ was answered, though only the second window heard it', async () => {
    const { F, a } = await two();
    F.drop(2);
    tell.delete(2);
    a.act((s) => (s.txFirst = true));
    a.enableTx(true);
    await run(P * 3 + 3_200);
    const q = a as unknown as { unanswered: number };
    expect(q.unanswered).toBeGreaterThan(0);
    const d: FtDecode = { id: ++nid, periodMs: T0 + P * 3, mode: 'ft2', snr: -3, dt: 0.4, freq: 900, dialHz: 14_084_000, message: 'W9XYZ G4ABC IO91', lowConfidence: false, ap: 0 };
    tell.get(1)!([d], T0 + P * 3, true);
    await run(at + 100);
    expect(q.unanswered).toBe(0);
    expect(a.seq.dxCall).toBe('G4ABC');
  });

  it('past 0.35 s into its slot an over is left as it is; the next has the change', async () => {
    const { F, a } = await two();
    F.drop(2);
    tell.delete(2);
    a.act((s) => (s.txFirst = true));
    a.enableTx(true);
    await run(P * 2 + 600);
    expect(a.cur?.state).toBe('on');
    const now = a.cur!;
    a.act((s) => (s.txFreq = 1800, s.restart = true));
    await run(P * 2 + 1_000);
    expect([refused, overs.at(-1)!.hz, a.cur === now, a.seq.auto]).toEqual([[], 1500, true, true]);
    await run(P * 4 + 600);
    expect(overs.at(-1)).toMatchObject({ hz: 1800, slotMs: T0 + P * 4 });
    // (one the server refuses all the same changes nothing: it's sending)
    a.cur && overs.at(-1)!.on({ id: a.cur.id, state: 5, reason: 'too late to change it in this slot' });
    expect([a.cur?.state, a.seq.auto]).toEqual(['on', true]);
  });

  it('Halt cuts it at once; Enable Tx past 0.35 s waits for the next slot of mine', async () => {
    const { F, a } = await two();
    F.drop(2);
    tell.delete(2);
    a.act((s) => (s.txFirst = true));
    a.enableTx(true);
    await run(P * 2 + 800);
    expect(a.cur?.state).toBe('on');
    a.act((s) => s.haltTx());
    await run(P * 2 + 900);
    expect(overs.at(-1)!.state).toBe(4);
    expect([a.cur, a.seq.auto]).toEqual([null, false]);
    const n = overs.length;
    await run(P * 4 + 450);
    a.enableTx(true);
    await run(P * 5);
    expect(overs).toHaveLength(n);
    await run(P * 6);
    expect(overs.at(-1)!.slotMs).toBe(T0 + P * 6);
    // and within it, at once: whole, a little late
    a.act((s) => s.haltTx());
    await run(P * 8 + 250);
    a.enableTx(true);
    await run(P * 8 + 600);
    expect(overs.at(-1)!.slotMs).toBe(T0 + P * 8);
    expect(overs.at(-1)!.startMs - overs.at(-1)!.slotMs).toBeGreaterThan(300);
    check();
  });

  it('knows an even period from an odd one all round the minute, its times cut to whole seconds', async () => {
    const { FtSeq } = await import('./ftseq');
    const { hhmmss } = await import('./decoders/periods');
    for (let k = 0; k < 32; k++) {
      const d = { utc: String(hhmmss(T0 + k * P)).padStart(6, '0'), snr: -5, dt: 0, freq: 1000, message: 'CQ K1ABC FN42', isStandard: true };
      const s = new FtSeq({ mode: 'FT2' }, { myCall: 'W9XYZ', myGrid: 'EN37' });
      s.doubleClick(d);
      expect(s.txFirst, `period ${k}, ${d.utc}`).toBe(k % 2 === 1);
      const f = new FtSeq({ mode: 'FT2', txFirstFrozen: true }, { myCall: 'W9XYZ', myGrid: 'EN37' });
      expect(f.doubleClick(d), d.utc).toBe(k % 2 === 1 ? null : 'refused');
    }
  });

  it('is no Hound’s mode, and always ends with RR73', async () => {
    const { a } = await two();
    a.act((s) => (s.s.specOp = 'HOUND'));
    expect(a.hound).toBe(false);
    a.act((s) => s.toggleTx4());
    a.act((s) => (s.setDxCall('K1ABC'), s.genStdMsgs('-5')));
    expect(a.seq.tx[4]).toBe('K1ABC W9XYZ RR73');
  });
});
