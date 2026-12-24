// FT2's windows: cut where they should be, decoded in a worker (a pretend one here), what's heard told once and in its
// period, the answering window first when the decoder is slow, and a lower depth when it's too slow.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { FtDecode } from './ft';
import { FAST_MS, Ft2Instance, RETRY_MS, SLOW_MS, type Ft2Raw } from './ft2';
import { ftSpec } from './spec';

interface Sent {
  type: string;
  job: number;
  base?: string;
  samples: Float32Array;
  opts: { time: number; depth: number; freqLow: number; freqHigh: number; myCall?: string; hisCall?: string; qsoProgress?: number; rxFreq?: number; hashCalls?: string[] };
}
let sent: Sent[] = [];
let workers: FakeWorker[] = [];
class FakeWorker {
  on: Record<string, (e: unknown) => void> = {};
  gone = false;
  constructor() {
    workers.push(this);
  }
  addEventListener(k: string, f: (e: unknown) => void) {
    this.on[k] = f;
  }
  postMessage(m: Sent) {
    sent.push(m);
  }
  terminate() {
    this.gone = true;
  }
  say(data: object) {
    this.on.message!({ data });
  }
}

const T0 = Date.UTC(2026, 11, 24, 12, 0, 0);
const jobs = () => sent.filter((m) => m.type === 'decode');
const raw = (startS: number, message: string, freq = 1500, o: Partial<Ft2Raw> = {}): Ft2Raw => ({ snr: -9, dt: startS - 0.5, freq, message, lowConfidence: false, ap: 0, ...o });

describe('an FT2 decoder on a receiver', () => {
  let dial = 14_084_000;
  let i: Ft2Instance;
  let told: { p: number; m: string[]; more: boolean }[] = [];
  let all: FtDecode[] = [];
  let at = 0;

  /** Audio (48 kHz) from where it has got to `to` ms after T0, in 20 ms blocks, the clock with it; `x`: its value. */
  const play = (to: number, x: (ms: number) => number = () => 0, stamped = true) => {
    for (; at < to; at += 20) {
      const b = new Float32Array(960);
      for (let k = 0; k < 960; k++) b[k] = x(at + k / 48);
      vi.setSystemTime(T0 + at + 20);
      i.feed(b, 1, stamped ? T0 + at : NaN, false);
    }
  };
  /** The same, whatever is decoded meanwhile answered at once (nothing heard). `ms`: what each is said to take: too
   *  long for the extra windows, unless given. */
  const quiet = (to: number, stamped = true, ms = FAST_MS + 1) => {
    while (at < to) {
      const n = jobs().length;
      play(at + 20, () => 0, stamped);
      if (jobs().length > n) answer([], ms, 0);
    }
  };
  const answer = (d: Ft2Raw[], ms = 300, wait = ms) => {
    const j = jobs().at(-1)!;
    vi.setSystemTime(Date.now() + wait);
    workers.at(-1)!.say({ type: 'result', job: j.job, decodes: d, ms });
  };

  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(T0);
    vi.stubGlobal('Worker', FakeWorker);
    vi.stubGlobal('location', { href: 'https://hl2trx.local/' });
    vi.stubGlobal('localStorage', { getItem: (k: string) => (k === 'hl2trx.station' ? JSON.stringify({ call: 'W9XYZ', locator: 'EN37' }) : null), setItem: () => {} });
    sent = [];
    workers = [];
    told = [];
    all = [];
    at = 0;
    dial = 14_084_000;
    i = new Ft2Instance(1, ftSpec('ft2'), () => dial);
    i.onDecodes((d, p, more) => {
      told.push({ p: p - T0, m: d.map((x) => x.message), more: !!more });
      all.push(...d);
    });
    workers[0]!.say({ type: 'ready' });
  });
  afterEach(() => {
    i.stop();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('loads its module from public/ft2, and says so when it cannot', () => {
    expect(sent[0]).toMatchObject({ type: 'init', base: 'https://hl2trx.local/ft2/' });
    expect(i.get().status).toBe('ready');
    workers[0]!.say({ type: 'error', message: 'no wasm' });
    expect(i.get()).toMatchObject({ status: 'error', error: 'no wasm' });
    play(12_000);
    expect(jobs()).toHaveLength(0);
  });

  it('decodes three windows a period, 3.75 s each, ending 3.0, 4.25 and 5.5 s after it starts', () => {
    // (a pulse at 5 s: in each window that has it, where it should be)
    const got: [number, number][] = [];
    const had = () => {
      const j = jobs().at(-1);
      if (!j || got.some((g) => g[0] === j.opts.time - T0)) return;
      expect(j.samples).toHaveLength(45_000);
      let peak = 0;
      for (let k = 0; k < 45_000; k++) if (Math.abs(j.samples[k]!) > Math.abs(j.samples[peak]!)) peak = k;
      if (j.opts.time - T0 < 3750) return answer([], 300, 0);
      got.push([j.opts.time - T0, j.samples[peak] ? peak / 12 + j.opts.time - T0 - 3750 : NaN]);
      answer([], 300, 0);
    };
    for (let t = 20; t <= 13_020; t += 20) {
      play(t, (ms) => (ms >= 5000 && ms < 5000.2 ? 1 : 0));
      had();
    }
    expect(got.map((g) => g[0])).toEqual([4250, 5500, 6750, 8000, 9250, 10_500, 11_750, 13_000]);
    for (const [end, p] of got) {
      if (end > 5000 && end - 3750 < 5000) expect(Math.abs(p - 5000)).toBeLessThan(0.3);
      else expect(p).toBeNaN();
    }
    expect(jobs()[0]!.opts).toMatchObject({ depth: 3, freqLow: 200, freqHigh: 3200, myCall: 'W9XYZ' });
  });

  it('on a fast computer six windows; as soon as one takes long, or is still being decoded, no more than the three', () => {
    const ends = () => jobs().map((j) => (j.opts.time - T0) % 3750);
    quiet(3_750 * 3, true, FAST_MS);
    sent = [];
    quiet(3_750 * 5 - 20, true, FAST_MS);
    expect(ends()).toEqual([500, 1125, 1750, 2375, 3000, 3625, 500, 1125, 1750, 2375, 3000, 3625]);
    // (one ending 3.625 s into a period: heard late, told with the rest of it)
    quiet(3_750 * 5 + 3_600, true, FAST_MS);
    play(3_750 * 5 + 3_640);
    const n = told.length;
    answer([raw(0.8, 'CQ K1ABC FN42')], FAST_MS + 1, 0);
    expect(told).toHaveLength(n + 1);
    sent = [];
    quiet(3_750 * 8);
    expect(ends()).toEqual([500, 1750, 3000, 500, 1750, 3000]);
    // still at the answering window when an extra one ends: that's let go, not kept waiting
    quiet(3_750 * 8 + 2_980, true, FAST_MS);
    play(3_750 * 8 + 3_010);
    expect(ends().at(-1)).toBe(3000);
    const k = jobs().length;
    play(3_750 * 8 + 3_700);
    answer([], 100, 0);
    expect(jobs()).toHaveLength(k);
  });

  it('tells each period at its answering window, and once what several windows hear', () => {
    quiet(6_740);
    play(6_760);
    // (the window ends 6.75 s: from 3.0 s; the period starting 3.75 s)
    expect(jobs().at(-1)!.opts.time - T0).toBe(6_750);
    answer([raw(1.05, 'CQ K1ABC FN42'), raw(1.3, 'CQ DL1ABC JO62', 800)]);
    expect(told.at(-1)).toEqual({ p: 3_750, m: ['CQ K1ABC FN42', 'CQ DL1ABC JO62'], more: false });
    // K1ABC started at 4.05 s, 0.3 s into its period: on time
    expect(all.map((d) => d.dt)).toEqual([0, 0.25]);
    expect(all[0]).toMatchObject({ mode: 'ft2', dialHz: 14_084_000, periodMs: T0 + 3_750, freq: 1500 });
    expect(i.get().last).toMatchObject({ periodMs: T0 + 3_750, count: 2 });
    // the next window hears them again, a third that started late, and one whose middle is in the next period
    play(8_010);
    expect(jobs().at(-1)!.opts.time - T0).toBe(8_000);
    answer([raw(-0.18, 'CQ K1ABC FN42', 1501), raw(0.9, 'W9XYZ G4ABC IO91', 2000)]);
    expect(told.at(-1)).toEqual({ p: 3_750, m: ['W9XYZ G4ABC IO91'], more: true });
    expect(i.get().last).toMatchObject({ count: 3 });
    play(9_260);
    answer([raw(1.2, 'CQ JA1ABC PM95', 600)]);
    expect(told.at(-1)).toEqual({ p: 7_500, m: ['CQ JA1ABC PM95'], more: true });
    // the same message again two periods later is another transmission
    quiet(14_240);
    play(14_260);
    expect(jobs().at(-1)!.opts.time - T0).toBe(14_250);
    answer([raw(1.05, 'CQ K1ABC FN42')]);
    expect(told.at(-1)).toEqual({ p: 11_250, m: ['CQ K1ABC FN42'], more: false });
    // nothing heard: told all the same, the answering window's only
    const n = told.length;
    play(15_510);
    answer([]);
    expect(told).toHaveLength(n);
    quiet(17_980);
    play(18_010);
    answer([]);
    expect(told.at(-1)).toEqual({ p: 15_000, m: [], more: false });
    i.clear();
    expect(i.get().decodes).toEqual([]);
  });

  it('gives the decoder the QSO in hand', () => {
    i.setWorking({ hisCall: 'K1ABC', progress: 2, rxFreq: 1234 });
    play(6_760);
    expect(jobs().at(-1)!.opts).toMatchObject({ myCall: 'W9XYZ', hisCall: 'K1ABC', qsoProgress: 2, rxFreq: 1234 });
    i.setWorking(null);
    answer([]);
    play(8_010);
    expect(jobs().at(-1)!.opts.hisCall).toBeUndefined();
  });

  it('gives it the compound calls: those heard, and the one being worked', () => {
    quiet(6_740);
    play(6_760);
    expect(jobs().at(-1)!.opts.hashCalls).toBeUndefined();
    answer([raw(1.05, 'CQ PJ4/K1ABC'), raw(1.05, 'CQ DL1ABC JO62', 800), raw(1.05, 'CQ YW18FIFA', 900), raw(1.05, 'CQ F/G4ABC', 1000, { lowConfidence: true })]);
    play(8_010);
    expect(jobs().at(-1)!.opts.hashCalls).toEqual(['YW18FIFA', 'PJ4/K1ABC']);
    i.setWorking({ hisCall: 'VP2E/DL1ABC', progress: 1, rxFreq: 1000 });
    answer([raw(0.2, 'W9XYZ <PJ4/K1ABC> -08')]);
    play(9_260);
    expect(jobs().at(-1)!.opts.hashCalls).toEqual(['VP2E/DL1ABC', 'PJ4/K1ABC', 'YW18FIFA']);
    i.setWorking({ hisCall: 'DL1ABC', progress: 1, rxFreq: 1000 });
    answer([]);
    play(10_510);
    expect(jobs().at(-1)!.opts.hashCalls).toEqual(['PJ4/K1ABC', 'YW18FIFA']);
    // with a special call of my own, everyone's is sent to me as a hash
    vi.stubGlobal('localStorage', { getItem: (k: string) => (k === 'hl2trx.station' ? JSON.stringify({ call: 'PJ4/W9XYZ', locator: '' }) : null), setItem: () => {} });
    answer([]);
    play(11_760);
    expect(jobs().at(-1)!.opts.hashCalls).toEqual(['DL1ABC', 'PJ4/K1ABC', 'YW18FIFA']);
  });

  it('slow: the answering window waits, the others give way; one overtaken is a dropped cycle', () => {
    quiet(6_740);
    play(6_760);
    const n = jobs().length;
    // (that one isn't done yet as the next three end)
    play(10_510);
    expect(jobs()).toHaveLength(n);
    workers[0]!.say({ type: 'result', job: jobs().at(-1)!.job, decodes: [], ms: 3700 });
    expect(jobs().at(-1)!.opts.time - T0).toBe(10_500);
    // still not done two periods on
    play(18_010);
    expect(i.get().pace).toMatchObject({ level: 'behind', dropped: 1 });
    workers[0]!.say({ type: 'result', job: jobs().at(-1)!.job, decodes: [], ms: 7000 });
    expect(jobs().at(-1)!.opts.time - T0).toBe(18_000);
  });

  it('too slow to answer three times running: a depth less, and the one chosen again after ten minutes', () => {
    const run = (n: number, ms: number) => {
      for (let k = 0; k < n; ) {
        play(at + 20);
        const j = jobs().at(-1);
        if (!j || (j as { done?: boolean }).done) continue;
        (j as { done?: boolean }).done = true;
        const main = (j.opts.time - T0) % 3750 === 3000;
        if (main) k++;
        answer([], main ? ms : 300, main ? ms : 10);
      }
    };
    run(2, SLOW_MS + 50);
    run(1, SLOW_MS - 100);
    run(2, SLOW_MS + 50);
    expect(i.get().reduced).toBeNull();
    run(1, SLOW_MS + 50);
    expect(i.get().reduced).toBe(2);
    run(1, 100);
    expect(jobs().at(-1)!.opts.depth).toBe(2);
    run(3, SLOW_MS + 50);
    expect(i.get().reduced).toBe(1);
    run(5, SLOW_MS + 50);
    expect(i.get().reduced).toBe(1);
    vi.setSystemTime(Date.now() + RETRY_MS);
    at += RETRY_MS + 7_500;
    at -= at % 3750;
    run(1, 100);
    run(1, 100);
    expect(i.get().reduced).toBeNull();
    expect(jobs().at(-1)!.opts.depth).toBe(3);
    // the operator's own choice starts afresh
    run(3, SLOW_MS + 50);
    expect(i.get().reduced).toBe(2);
    i.setSpec({ ...ftSpec('ft2'), opts: { mode: 'ft2', depth: 1 } });
    expect(i.get().reduced).toBeNull();
    run(4, SLOW_MS + 50);
    expect(i.get().reduced).toBeNull();
  });

  it('retuned: the windows in hand dropped, what was heard forgotten', () => {
    quiet(6_740);
    play(6_760);
    answer([raw(1.05, 'CQ K1ABC FN42')]);
    play(7_000);
    const n = jobs().length;
    dial = 7_062_000;
    play(9_000);
    expect(sent.some((m) => m.type === 'reset')).toBe(true);
    expect(jobs()).toHaveLength(n);
    // (a window goes once half of it has come)
    play(10_520);
    expect(jobs().length).toBeGreaterThan(n);
    answer([raw(1.05, 'CQ K1ABC FN42')]);
    expect(all.at(-1)!.dialHz).toBe(7_062_000);
  });

  it('without the server’s stamps: cut by the browser’s clock, and said so', () => {
    quiet(6_740, false);
    play(6_800, () => 0, false);
    expect(i.get().stamped).toBe(false);
    expect(jobs().at(-1)!.opts.time - T0).toBe(6_750);
    expect(i.progress()).toBeCloseTo((6_800 - 3_750) / 3_750, 2);
  });

  it('a decode that fails is said; stopped: the worker ends, nothing more told', () => {
    play(6_760);
    workers[0]!.say({ type: 'failed', job: jobs().at(-1)!.job, message: 'out of memory' });
    expect(i.get()).toMatchObject({ status: 'error', error: 'out of memory' });
    i.stop();
    expect(workers[0]!.gone).toBe(true);
    const n = told.length;
    workers[0]!.say({ type: 'result', job: jobs().at(-1)!.job, decodes: [raw(1, 'CQ K1ABC FN42')], ms: 1 });
    play(12_000);
    expect(told).toHaveLength(n);
  });
});
