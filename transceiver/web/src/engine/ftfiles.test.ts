import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as F from './ftfiles';
import * as P from './prefs';

const T = 1_798_115_415_000;
const PER = 15_000;

/** A decoder: its audio (a level a period, in blocks), and what it says each gave. */
function decoder() {
  const audio = new Set<(x: Float32Array, utcMs: number) => void>();
  const heard = new Set<(d: never[], ms: number) => void>();
  const on = <T>(s: Set<T>) => (f: T) => (s.add(f), () => void s.delete(f));
  const st = { stamped: true };
  const inst = { onAudio: on(audio), onDecodes: on(heard), mode: 'ft8' as 'ft8' | 'ft4', get: () => st };
  const d = {
    inst: inst as never,
    st,
    dial: 14_074_000.4,
    mode: (m: 'ft8' | 'ft4') => (inst.mode = m),
    /** Audio from `ms` for `len` ms, at `level`. */
    play: (ms: number, len = PER, level = 0.5) => {
      for (let t = 0; t < len; t += 100) audio.forEach((f) => f(new Float32Array(12 * Math.min(100, len - t)).fill(level), ms + t));
    },
    heard: (n: number, ms = T) => heard.forEach((f) => f(new Array(n).fill({}) as never[], ms)),
    follow: (call = '', grid = '') => F.follow(inst as never, () => d.dial, () => ({ call, grid })),
    get listeners() {
      return audio.size + heard.size;
    },
  };
  return d;
}

const mem = new Map<string, string>();
let sent: { url: string; init: RequestInit }[] = [];
let answer: () => Response;
beforeEach(() => {
  mem.clear();
  vi.stubGlobal('localStorage', { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) });
  sent = [];
  answer = () => new Response(null, { status: 204 });
  vi.stubGlobal('fetch', async (url: string, init: RequestInit = {}) => (sent.push({ url, init }), answer()));
  F.setSession(() => 'a/b');
});
afterEach(() => {
  F.setSession(() => null);
  vi.unstubAllGlobals();
});
const settle = () => new Promise((r) => setTimeout(r, 0));
const keep = (wav: 'off' | 'decodes' | 'all') => P.put('ftFiles', { all: false, wav, mb: 1000 });

const url = (i: number) => new URL(`http://x${sent[i]!.url}`).searchParams;

describe('periods kept', () => {
  it('none unless asked for', () => {
    const d = decoder();
    d.follow();
    d.play(T);
    d.heard(5);
    d.play(T + PER);
    expect(sent).toEqual([]);
  });

  it('one another decoder beside read something in, before the period’s end or after it', () => {
    keep('decodes');
    const d = decoder();
    d.follow();
    d.play(T, 14_500);
    F.heardBeside(d.inst, T);
    expect(sent.length).toBe(0);
    d.play(T + 14_500, 500);
    expect(sent.length).toBe(1);
    d.heard(2); // (the FT8 decoder's own, later: not again)
    d.play(T + PER);
    d.heard(0, T + PER);
    expect(sent.length).toBe(1);
    F.heardBeside(d.inst, T + PER);
    F.heardBeside(d.inst, T + PER);
    expect(sent.length).toBe(2);
    F.heardBeside(decoder().inst, T);
    F.heardBeside(undefined, T);
    expect(sent.length).toBe(2);
  });

  it('every one: once each, whole, with what it is and whom it was with', () => {
    keep('all');
    const d = decoder();
    d.follow('K1ABC/P', 'FN42');
    d.play(T, 14_500);
    d.heard(3);
    expect(sent.length).toBe(0); // (not over yet)
    d.play(T + 14_500, 500);
    expect(sent.length).toBe(1);
    expect(sent[0]!.url).toBe(`/api/sessions/a%2Fb/ft-files/wav?period=${T}&mode=FT8&dial=14074000&dx=K1ABC&dxgrid=FN42`);
    // (all 15 s of it, past the decoder's 14.4)
    expect(new Int16Array(sent[0]!.init.body as ArrayBuffer)).toEqual(new Int16Array(180_000).fill(16384));
    d.play(T + PER);
    expect(sent.length).toBe(2);
    expect(url(1).get('period')).toBe(String(T + PER));
  });

  it('those with decodes: told before its end or after it', () => {
    keep('decodes');
    const d = decoder();
    const stop = d.follow();
    d.play(T, 14_800);
    d.heard(2);
    d.play(T + 14_800, 200);
    expect(sent.length).toBe(1);
    // nothing in it: not kept
    d.play(T + PER, 14_800);
    d.heard(0, T + PER);
    d.play(T + PER + 14_800, 200);
    expect(sent.length).toBe(1);
    // a slow decoder: known after the period's end
    d.play(T + 2 * PER);
    expect(sent.length).toBe(1);
    d.heard(4, T + PER); // (another period's)
    expect(sent.length).toBe(1);
    d.heard(4, T + 2 * PER);
    expect(sent.length).toBe(2);
    expect(url(1).get('period')).toBe(String(T + 2 * PER));
    d.heard(4, T + 2 * PER);
    expect(sent.length).toBe(2);
    // turned off in between
    d.play(T + 3 * PER);
    keep('off');
    d.heard(4, T + 3 * PER);
    expect(sent.length).toBe(2);
    keep('decodes');
    stop();
    expect(d.listeners).toBe(0);
  });

  it('a period the receiver was tuned in, begun half-way or with a hole in it is not kept', () => {
    keep('all');
    const d = decoder();
    d.follow();
    d.play(T + 5_000, 10_000);
    expect(sent.length).toBe(0);
    d.play(T + PER, 5_000);
    d.dial = 7_074_000;
    d.play(T + PER + 5_000, 10_000);
    expect(sent.length).toBe(0);
    d.play(T + 2 * PER, 5_000);
    d.play(T + 2 * PER + 8_000, 7_000);
    expect(sent.length).toBe(0);
    d.play(T + 3 * PER);
    expect(sent.length).toBe(1);
    expect([url(0).get('period'), url(0).get('dial')]).toEqual([String(T + 3 * PER), '7074000']);
  });

  it('FT4 from the moment it is chosen', () => {
    keep('all');
    const d = decoder();
    d.follow();
    d.play(T, 7_000);
    d.mode('ft4');
    d.play(T + 7_000, 500);
    d.play(T + 7_500, 7_500);
    expect(sent.length).toBe(1);
    expect([url(0).get('period'), url(0).get('mode')]).toEqual([String(T + 7_500), 'FT4']);
    expect((sent[0]!.init.body as ArrayBuffer).byteLength).toBe(180_000);
  });

  it('a failure is said, and forgotten when the next goes', async () => {
    keep('all');
    const d = decoder();
    d.follow();
    answer = () => new Response(JSON.stringify({ error: "the server's disk is full" }), { status: 507 });
    d.play(T);
    await settle();
    expect(F.failed).toBe("the server's disk is full");
    answer = () => new Response(null, { status: 204 });
    d.play(T + PER);
    await settle();
    expect(F.failed).toBe('');
    F.setSession(() => null);
    d.play(T + 2 * PER);
    await settle();
    expect(F.failed).toBe('no session');
  });
});

it('the samples as a WAV has them, clipped', () => {
  expect([...new Int16Array(F.pcm16(new Float32Array([0, 1, -1, 2, -2, 0.25, NaN, 1 / 32768])))]).toEqual([0, 32767, -32768, 32767, -32768, 8192, 0, 1]);
  expect([...new Uint8Array(F.pcm16(new Float32Array([1 / 32768])))]).toEqual([1, 0]);
});

it('a whole day is the disk the panel says it is', () => {
  expect(F.DAY_BYTES).toBe((86_400 / 15) * 360_000);
});
