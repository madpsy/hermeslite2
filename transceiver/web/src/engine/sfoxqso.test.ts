// Hound on a SuperFox, on the clock and with nothing pretended between the receiver's audio and the QSO: frames made by
// WSJT-X's own encoder (server/crates/sfox/tests/golden.txt) sent as 48 kHz stereo audio in noise into the receiver's tap,
// read by the real worker and module, listed, answered and logged. Only the server's side (datatx) is played.

import { afterEach, beforeAll, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import type { FtDecode } from './decoders/ft';
import type { Cycle } from './reporting';

const mem = new Map<string, string>();
const G = globalThis as Record<string, unknown>;
G.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
G.window ??= globalThis;
G.location ??= { href: 'http://localhost/' };

interface Started {
  id: number;
  a: { slotMs?: number; text: string; audioHz: number; encoder: string };
  on: (s: { id: number; state: number }) => void;
}
const started: Started[] = [];
const updates: { id: number; text?: string; audioHz?: number }[] = [];
const cancels: { id: number }[] = [];
vi.mock('./datatx', () => ({
  DataState: { QUEUED: 0, ARMED: 1, ON_AIR: 2, DONE: 3, CANCELLED: 4, REFUSED: 5, FAILED: 6 },
  ready: () => true,
  onChange: () => () => {},
  check: async (_e: string, text: string) => ({ id: 0, ok: true, sent: text, kind: 'standard', error: '' }),
  start: (a: Started['a'], on: Started['on']) => (started.push({ id: started.length + 1, a, on }), started.length),
  update: (id: number, c: object) => void updates.push({ id, ...c }),
  cancel: (id: number) => void cancels.push({ id }),
}));
let ft8Heard: ((d: FtDecode[], p: number) => void) | null = null;
const inst = { onDecodes: (f: typeof ft8Heard) => ((ft8Heard = f), () => {}) };
vi.mock('./decoders/host', () => ({ instance: () => inst, setNoSpots: () => {}, onChange: () => () => {}, choice: () => ({ psk: true, wsprnet: true }) }));
const cycles: Cycle[] = [];
vi.mock('./reporting', () => ({ cycle: (c: Cycle) => void cycles.push(c) }));

// The page's worker, its own code, in this thread.
let toWorker: (e: { data: unknown }) => void = () => {};
const toPage = new Set<(e: { data: unknown }) => void>();
G.self = { addEventListener: (_t: string, f: typeof toWorker) => (toWorker = f), postMessage: (m: unknown) => queueMicrotask(() => toPage.forEach((f) => f({ data: m }))) };
const loaded = import('./decoders/sfoxworker');
G.Worker = class {
  addEventListener(t: string, f: (e: { data: unknown }) => void) {
    if (t === 'message') toPage.add(f);
  }
  postMessage(m: unknown) {
    void loaded.then(() => toWorker({ data: m }));
  }
};

// (Node's file reading, which the page's types don't know: tests run in node)
const { readFileSync, existsSync } = (await import(/* @vite-ignore */ `node:${'fs'}`)) as { readFileSync(p: string, enc?: string): Uint8Array & string; existsSync(p: string): boolean };
const file = (f: string) => decodeURIComponent(new URL(`../../${f}`, import.meta.url).pathname);
const WASM = file('public/sfox/sfox.wasm');
if (!existsSync(WASM)) throw new Error('the SuperFox decoder isn’t built: npm run build-sfox');
G.fetch = async () => new Response(new Uint8Array(readFileSync(WASM)));

const frames = new Map(
  (readFileSync(file('../server/crates/sfox/tests/golden.txt'), 'utf8') as string)
    .split('\n> ')
    .slice(1)
    .map((g): [string, { tones: number[]; lines: string[] }] => {
      const [name, tones, ...lines] = g.trim().split('\n');
      return [name!, { tones: tones!.split(' ').map(Number), lines: lines.filter((l) => !l.startsWith('$')) }];
    }),
);

import * as rxtap from './rxtap';
import * as F from './ftqso';
import * as LB from './logbook';
import type { FoxDecode } from './decoders/sfox';

const T0 = Date.UTC(2026, 11, 10, 12, 0, 0);
const RX = 1;
let dial = 14_090_000;
const at = async (ms: number) => void (await vi.advanceTimersByTimeAsync(T0 + ms - Date.now()));

let seed = 1;
const rnd = () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

/** The period from `slot` as the receiver hears it, the clock going with it: noise, and the frame of that name `db` over
 *  it. To `to` s. */
async function air(slot: number, name: string | null, o: { db?: number; hz?: number; to?: number; onBlock?: (s: number) => void } = {}): Promise<void> {
  const n = 48_000;
  const tones = name === null ? null : frames.get(name)!.tones;
  const amp = 0.05 * Math.sqrt(2 * (2500 / 24_000) * 10 ** ((o.db ?? -10) / 10));
  let phase = 0;
  for (let b = 0; b < (o.to ?? 14.6) * 10; b++) {
    const x = new Float32Array((n / 10) * 2);
    for (let i = 0; i < n / 10; i++) {
      let v = 0.05 * Math.sqrt(-2 * Math.log(rnd() || 1e-9)) * Math.cos(2 * Math.PI * rnd());
      const k = tones ? Math.floor(((b * n) / 10 + i - 0.585 * n) / 4096) : -1;
      if (tones && k >= 0 && k < 151) {
        phase += (2 * Math.PI * (750 + (o.hz ?? 0) + 11.71875 * tones[k]!)) / n;
        v += amp * Math.sin(phase);
      }
      x[2 * i] = x[2 * i + 1] = v;
    }
    await at(slot + (b + 1) * 100);
    rxtap.emit(RX, x, 2, false, T0 + slot + b * 100);
    o.onBlock?.(b / 10);
    // (the FT8 decoder, done first with nothing)
    if (b === 138) ft8Heard?.([], T0 + slot);
  }
  await at(slot + 14_800);
}

/** What over i finally sends (asked for ahead, then changed by the period before's decodes). */
function final(i: number) {
  const x = started[i]!;
  const u = updates.filter((v) => v.id === x.id);
  return { slot: x.a.slotMs! - T0, text: u.filter((v) => v.text).at(-1)?.text ?? x.a.text, audioHz: u.filter((v) => v.audioHz).at(-1)?.audioHz ?? x.a.audioHz, encoder: x.a.encoder };
}
/** Over i on the air in its slot. */
async function over(i: number, slot: number) {
  await at(slot + 1_200);
  started[i]!.on({ id: started[i]!.id, state: 2 });
  await at(slot + 13_000);
  started[i]!.on({ id: started[i]!.id, state: 3 });
}
const left = () => started.filter((x) => !cancels.some((c) => c.id === x.id));

function hound(txHz = 700) {
  const q = F.of(RX, 'ft8', { dialHz: () => dial, source: () => 'FT8 on A' });
  onTestFinished(() => F.drop(RX));
  q.act((s) => s.setSpecOp('HOUND'));
  q.setTxFreq(txHz);
  const logged: Record<string, string>[] = [];
  const spy = vi.spyOn(LB, 'logQso').mockImplementation(async (f) => (logged.push(f), true));
  onTestFinished(() => spy.mockRestore());
  return { q, logged };
}
const lines = (q: F.FtQso): string[] => q.fox!.get().decodes.map((d) => d.message);
const line = (q: F.FtQso, m: string): FoxDecode => q.fox!.get().decodes.findLast((d) => d.message === m)!;

describe('Hound on a SuperFox', () => {
  beforeAll(async () => {
    // (the module in, on real time)
    const { SfoxDecoder } = await import('./decoders/sfox');
    const d = new SfoxDecoder(99, { dialHz: () => 0, calls: () => [], heard: () => {}, changed: () => {} });
    let up: () => void;
    const ready = new Promise<void>((r) => (up = r));
    toPage.add((e) => (e.data as { type: string }).type === 'ready' && up());
    d.listen(true);
    await ready;
    d.listen(false);
  });
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(T0);
    mem.clear();
    mem.set('hl2trx.station', JSON.stringify({ call: 'W9XYZ', locator: 'EN37ab' }));
    for (const a of [started, updates, cancels, cycles]) a.length = 0;
    dial = 14_090_000;
  });
  afterEach(() => vi.useRealTimers());

  it('a whole QSO: its CQ double-clicked, called among others’ answers, the report answered, repeated, the RR73 logged', async () => {
    const { q, logged } = hound();
    await air(0, 'cq', { hz: 12 });
    expect(q.fox!.get().last).toMatchObject({ fox: 'KH7Z', snr: -10 });
    expect(lines(q)).toEqual(['CQ KH7Z BL01']);
    expect(line(q, 'CQ KH7Z BL01')).toMatchObject({ periodMs: T0, freq: 762, dialHz: dial, mode: 'ft8' });
    expect(q.shows(line(q, 'CQ KH7Z BL01'))).toBe(true);
    // (not below 1000 Hz until a SuperFox was heard: from then on anywhere, and it stays there)
    expect(q.seq.txFreq).toBe(1000);
    q.setTxFreq(700);
    expect(q.seq.txFreq).toBe(700);
    await q.doubleClick(line(q, 'CQ KH7Z BL01'), []);
    await over(0, 15_000);
    expect(final(0)).toEqual({ slot: 15_000, text: 'KH7Z W9XYZ EN37', audioHz: 700, encoder: 'ft8' });
    // two others answered at once, then nine
    await air(30_000, 'two without me');
    await over(1, 45_000);
    await air(60_000, 'nine without me');
    await over(2, 75_000);
    for (const i of [1, 2]) expect(final(i)).toMatchObject({ text: 'KH7Z W9XYZ EN37', audioHz: 700 });
    expect(lines(q)).toHaveLength(1 + 3 + 9);
    // nine again with my report among them, in time for the over asked for already
    await air(90_000, 'nine, a report to me');
    await over(3, 105_000);
    expect(final(3)).toMatchObject({ slot: 105_000, text: 'KH7Z W9XYZ R-10', audioHz: 700 });
    // mine not copied, the Fox going on with others: again, where I was (an ordinary Fox's would be 300 Hz off)
    await air(120_000, 'two without me');
    await over(4, 135_000);
    expect(final(4)).toMatchObject({ text: 'KH7Z W9XYZ R-10', audioHz: 700 });
    expect(logged).toEqual([]);
    await air(150_000, 'nine, my RR73');
    expect(logged.map((x) => [x.CALL, x.MODE, x.RST_SENT, x.RST_RCVD])).toEqual([['KH7Z', 'FT8', '-10', '-09']]);
    expect(q.seq.auto).toBe(false);
    // and nothing more, whatever it says (my RR73 again)
    await at(179_000);
    await air(180_000, 'two, my RR73');
    await at(240_000);
    expect(left().filter((x) => x.a.slotMs! > T0 + 135_000)).toEqual([]);
    expect(logged).toHaveLength(1);
    // the Fox to PSK Reporter each period, as WSJT-X does
    expect(cycles.map((c) => [c.mode, (c.periodMs - T0) / 1000, c.psk, c.ft.every((x) => x.message.includes('KH7Z'))])).toEqual([0, 30, 60, 90, 120, 150, 180].map((s) => ['FT8', s, true, true]));
  });

  it('an RR73 with the Fox’s text beside it ends the QSO; the text is only to be read, though it says the same', async () => {
    const { q, logged } = hound(1500);
    await air(0, 'two, a report to me');
    await q.doubleClick(line(q, 'W9XYZ KH7Z -15'), []);
    await over(0, 15_000);
    expect(final(0)).toMatchObject({ text: 'KH7Z W9XYZ R-10', audioHz: 1500 });
    const say = (q as unknown as { heardFox: (d: FoxDecode[], p: number) => void }).heardFox.bind(q);
    say([{ ...line(q, 'W9XYZ KH7Z -15'), id: 1e6, periodMs: T0 + 30_000, message: 'W9XYZ KH7Z RR73', sfox: 'text' }], T0 + 30_000);
    await at(29_000);
    expect([logged.length, q.seq.auto]).toEqual([0, true]);
    await air(30_000, 'text and hounds');
    expect(lines(q).slice(-3)).toEqual(['QRT AT 1800Z. TNX ALL', 'W9XYZ KH7Z RR73', 'G4ABC KH7Z -18']);
    expect([logged.length, q.seq.auto]).toEqual([1, false]);
  });

  it('its text double-clicked calls the Fox; one known by a hash alone can’t be called until its CQ', async () => {
    const { q } = hound(1500);
    await air(0, 'a compound Fox works three');
    expect(lines(q)[0]).toBe('W9XYZ <...> RR73');
    await q.doubleClick(q.fox!.get().decodes[0]!, []);
    expect([q.seq.dxCall, q.seq.auto]).toEqual(['', false]);
    expect(q.note).toContain('isn’t known yet');
    await air(30_000, 'a compound Fox calls CQ');
    await air(60_000, 'a compound Fox works three');
    expect(lines(q).at(-1)).toBe('JA1ABC <PJ4/K1ABC> +04');
    await q.doubleClick(q.fox!.get().decodes.at(-1)!, []);
    expect(q.seq.dxCall).toBe('PJ4/K1ABC');
    await at(76_200);
    expect(final(0)).toMatchObject({ slot: 75_000, audioHz: 1500 });
    expect(final(0).text).toMatch(/^<?PJ4\/K1ABC>? <?W9XYZ>?/);
    q.act((s) => (s.haltTx(), s.clearDx()));
    await at(89_000);
    await air(90_000, 'text and hounds');
    await q.doubleClick(line(q, 'QRT AT 1800Z. TNX ALL'), []);
    expect(q.seq.dxCall).toBe('KH7Z');
    expect(q.seq.auto).toBe(true);
  });

  it('its call typed in: known for a SuperFox’s once it has been heard, and my frequency stays', async () => {
    const { q } = hound();
    q.act((s) => (s.setDxCall('KH7Z'), s.genStdMsgs('-10')));
    expect(q.lowestTx).toBe(1000);
    await air(0, 'cq');
    q.setTxFreq(700);
    q.enableTx(true);
    await over(0, 15_000);
    expect(final(0)).toMatchObject({ text: 'KH7Z W9XYZ EN37', audioHz: 700 });
    expect(q.seq.superFox).toBe(true);
    // another station's isn't
    q.act((s) => (s.haltTx(), s.clearDx(), s.setDxCall('K1ABC')));
    expect([q.lowestTx, q.seq.txFreq >= 1000]).toEqual([1000, true]);
  });

  it('its line chosen in another program is answered as here: my frequency stays', async () => {
    const { q } = hound(1500);
    await air(0, 'cq');
    const { id: _id, periodMs, mode, snr, dt, freq, message } = line(q, 'CQ KH7Z BL01');
    await q.remoteReply({ id: 9e6, periodMs, mode, snr, dt, freq, dialHz: dial, message, lowConfidence: false, ap: 0 }, [], true);
    expect(q.seq.dxCall).toBe('KH7Z');
    expect(q.seq.txFreq).toBe(1500);
    expect((q.seq as unknown as { houndState: { superFox?: boolean } }).houndState.superFox).toBe(true);
  });

  it('an ordinary Fox after a SuperFox is answered on its own frequency again', async () => {
    const { q } = hound(1500);
    await air(0, 'cq');
    await q.doubleClick(line(q, 'CQ KH7Z BL01'), []);
    await over(0, 15_000);
    await at(44_450);
    ft8Heard!([{ id: 9e6, periodMs: T0 + 30_000, mode: 'ft8', snr: -7, dt: 0.1, freq: 480, dialHz: dial, message: 'K1ABC RR73; W9XYZ <KH7Z> -12', lowConfidence: false, ap: 0 }], T0 + 30_000);
    await over(1, 45_000);
    expect(final(1)).toMatchObject({ text: 'KH7Z W9XYZ R-07', audioHz: 480 });
    await at(74_450);
    ft8Heard!([], T0 + 60_000);
    await over(2, 75_000);
    expect(final(2)).toMatchObject({ text: 'KH7Z W9XYZ R-07', audioHz: 780 });
  });

  it('hears nothing with Hound off, in the odd periods, in a period retuned in, or turned off in', async () => {
    const { q, logged } = hound();
    await air(15_000, 'cq');
    expect(lines(q)).toEqual([]);
    await air(30_000, 'cq', { onBlock: (s) => s === 9 && (dial = 14_091_000) });
    expect(lines(q)).toEqual([]);
    await air(60_000, 'cq', { to: 6 });
    expect(lines(q)).toEqual([]);
    await air(90_000, 'cq');
    expect(lines(q)).toHaveLength(1);
    q.act((s) => s.setSpecOp('NONE'));
    expect(rxtap.wanted(RX)).toBe(false);
    await air(120_000, 'cq');
    // (what was heard stays listed)
    expect(lines(q)).toHaveLength(1);
    q.act((s) => s.setSpecOp('HOUND'));
    await air(150_000, 'cq', { onBlock: (s) => s >= 14.4 && q.hound && q.act((x) => x.setSpecOp('NONE')) });
    expect(lines(q)).toHaveLength(1);
    q.act((s) => s.setSpecOp('HOUND'));
    q.setMode('ft4');
    expect(rxtap.wanted(RX)).toBe(false);
    expect([started, logged]).toEqual([[], []]);
    F.drop(RX);
    expect(rxtap.wanted(RX)).toBe(false);
  });

  it('listed by period with the FT8 decoder’s own', async () => {
    const { withFox } = await import('./decoders/sfox');
    const d = (periodMs: number, id: number) => ({ periodMs, id }) as FtDecode;
    const ft = [d(0, 1), d(15, 2), d(15, 3), d(45, 4)];
    expect(withFox(ft, [])).toBe(ft);
    expect(withFox(ft, [d(0, 5), d(30, 6), d(60, 7)] as FoxDecode[]).map((x) => x.id)).toEqual([5, 1, 2, 3, 6, 4, 7]);
    expect(withFox([], [d(0, 5)] as FoxDecode[]).map((x) => x.id)).toEqual([5]);
  });
});
