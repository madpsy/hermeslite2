// The modes whose audio runs on: made without a seam, and FT2's and JS8's channels on their real decoders.
import { describe, expect, it } from 'vitest';
import { band, type Tx } from '../decoders/ft2scene';
import { Ft2Told, type Ft2Heard } from '../decoders/ft2told';
import { Core, type ChanDecoder, type Found, type FromCore } from './core';
import { Ft2Chan, type Ft2Module } from './ft2chan';
import { Seamless, toAudio } from './iq';
import { Js8Chan, type Js8ChanOpts, type Js8Module } from './js8chan';
import type { SkimMode } from './modes';

// (Node's file reading, which the page's types don't know: tests run in node)
const { readFileSync } = (await import(/* @vite-ignore */ `node:${'fs'}`)) as { readFileSync(path: URL): Uint8Array; readFileSync(path: URL, enc: string): string };

/** 2026-12-12 12:00:00 UTC. */
const T0 = 1_797_076_800_000;
const RATE = 4000;
const [OFFSET, HALF] = [1650, 1700];

/** A tone at `hz` of audio (above the dial) as the slice's I/Q, `n` samples from `utcMs`. */
function tone(hz: number, utcMs: number, n: number, level = 1): Float32Array {
  const iq = new Float32Array(2 * n);
  const first = Math.round(((utcMs % 60_000) * RATE) / 1000);
  for (let i = 0; i < n; i++) {
    const a = (2 * Math.PI * (((hz - OFFSET) * (first + i)) % RATE)) / RATE;
    iq[2 * i] = level * Math.cos(a);
    iq[2 * i + 1] = level * Math.sin(a);
  }
  return iq;
}

describe('audio without a seam', () => {
  it('a tone in pieces is one tone, at its time', () => {
    const s = new Seamless(RATE, OFFSET, HALF);
    const parts = Array.from({ length: 5 }, (_, i) => s.push(tone(1000, T0 + 1750 + i * 3750, 15_000), T0 + 1750 + i * 3750));
    for (const [i, p] of parts.entries()) {
      expect(p.x).toHaveLength(45_000);
      expect(p.utcMs).toBeCloseTo(T0 + 1750 + i * 3750 - 4.75, 6);
    }
    const x = Float32Array.from(parts.flatMap((p) => [...p.x]));
    // (cos of 1 kHz from the second's start: against what it should be, but for the filter's run in)
    const peak = 0.05 * Math.SQRT2;
    let worst = 0;
    for (let i = 500; i < x.length; i++) {
      const t = (parts[0]!.utcMs - T0) / 1000 + i / 12000;
      worst = Math.max(worst, Math.abs(x[i]! - peak * Math.cos(2 * Math.PI * 1000 * t)));
    }
    expect(worst).toBeLessThan(peak * 0.002);
  });
  it('the same as a whole period’s, but for its ends', () => {
    const iq = tone(2222, T0, 15_000);
    const whole = toAudio(iq, RATE, OFFSET, HALF);
    const { x } = new Seamless(RATE, OFFSET, HALF).push(iq, T0);
    const late = 19 * 3;
    for (let i = 300; i < 44_000; i += 7) expect(x[i + late]).toBeCloseTo(whole[i]!, 5);
  });
  it('a piece missing: silence before the next, nothing of the one before it', () => {
    const s = new Seamless(RATE, OFFSET, HALF);
    s.push(tone(1000, T0, 15_000), T0);
    const { x } = s.push(new Float32Array(30_000), T0 + 7500);
    expect(x.every((v) => v === 0)).toBe(true);
  });
  it('its level is held through a small change, and follows a big one', () => {
    const s = new Seamless(RATE, OFFSET, HALF);
    const peak = (l: number, i: number) => Math.max(...s.push(tone(1000, T0 + i * 3750, 15_000, l), T0 + i * 3750).x.subarray(1000).map(Math.abs));
    const first = peak(1, 0);
    expect(peak(1.3, 1) / first).toBeCloseTo(1.3, 2);
    expect(peak(4, 2) / first).toBeCloseTo(1, 2);
  });
});

/** 12 kHz audio as the slice the server would send: 4 kHz of I/Q, its zero OFFSET Hz up. */
function slice(x: ArrayLike<number>): Float32Array {
  const TAPS = 181;
  const mid = (TAPS - 1) / 2;
  const h = Array.from({ length: TAPS }, (_, i) => {
    const k = i - mid;
    const w = 0.42 + 0.5 * Math.cos((Math.PI * k) / mid) + 0.08 * Math.cos((2 * Math.PI * k) / mid);
    return (k ? Math.sin((2 * Math.PI * 2000 * k) / 12000) / (Math.PI * k) : 2000 / 6000) * w;
  });
  const n = Math.floor(x.length / 3);
  const iq = new Float32Array(2 * n);
  for (let i = 0; i < n; i++) {
    for (let t = 0; t < TAPS; t++) {
      const j = 3 * i + t - mid;
      if (j < 0 || j >= x.length) continue;
      const a = (-2 * Math.PI * ((OFFSET * j) % 12000)) / 12000;
      iq[2 * i]! += h[t]! * x[j]! * Math.cos(a);
      iq[2 * i + 1]! += h[t]! * x[j]! * Math.sin(a);
    }
  }
  return iq;
}

/** Audio from `t0` through the skimmer's own core, in frames of 100 ms: its periods' decodes. */
async function skim(mode: SkimMode, x: ArrayLike<number>, t0: number, dec: ChanDecoder, opts: object): Promise<{ periodMs: number; found: Found }[]> {
  const iq = slice(x);
  const out: FromCore[] = [];
  const core = new Core(
    () => Promise.resolve(dec),
    (m) => out.push(m),
    () => 0,
    () => Promise.resolve(),
  );
  core.message({ type: 'open', id: 1, mode, dial: 14.084e6, opts });
  for (let i = 0; i < iq.length; i += 800) {
    const b = new ArrayBuffer(24 + iq.subarray(i, i + 800).length * 2);
    const d = new DataView(b);
    d.setUint8(0, 0x24);
    d.setUint8(1, 24);
    d.setUint16(2, 1, true);
    d.setUint32(8, RATE, true);
    d.setFloat32(12, 1 / 8192, true);
    d.setBigInt64(16, BigInt(t0 + i / 8) * 1_000_000n, true);
    iq.subarray(i, i + 800).forEach((v, k) => d.setInt16(24 + 2 * k, Math.round((v / 32768) * 8192), true));
    core.message({ type: 'iq', buf: b, at: t0 + i / 8 + 100 });
    await new Promise((r) => setTimeout(r, 0));
  }
  expect(out.filter((m) => m.type === 'failed' || m.type === 'skipped')).toEqual([]);
  return out.flatMap((m) => (m.type === 'cycle' ? [m] : []));
}

it('FT2: what the decoder window’s windows hear, each once, in the period it was in', async () => {
  const dir = new URL('../../../ft2/', import.meta.url);
  const load = async (): Promise<Ft2Module> => (await import(/* @vite-ignore */ new URL('ft2.mjs', dir).href)).default({ printErr: () => {}, wasmBinary: readFileSync(new URL('ft2.wasm', dir)) });
  const G = JSON.parse(readFileSync(new URL('testdata/golden.json', dir), 'utf8')) as { t0: number; seconds: number; seed: number; txs: (Tx & { message: string })[] };
  // (without the one 10 Hz over another: which of the two is got hangs on the last bit of the audio)
  const pcm = band(G.seconds, G.txs.filter((t) => t.hz !== 1910), G.seed);
  const o = { depth: 3, freqLow: 200, freqHigh: 3200 };
  // the audio itself, window by window
  const [mod, told] = [await load(), new Ft2Told()];
  const want: string[] = [];
  const say = (d: { message: string; periodMs: number }) => `${(d.periodMs - G.t0) / 3750} ${d.message}`;
  for (let end = 3000; end <= G.seconds * 1000; end += 1250) {
    const w = new Float32Array(45_000);
    for (let i = 0; i < w.length; i++) w[i] = (pcm[(end - 3750) * 12 + i] ?? 0) / 32768;
    want.push(...told.take(mod.decode(w, { ...o, time: G.t0 + end, ...(told.hashed.length ? { hashCalls: told.hashed } : {}) }), G.t0 + end).map(say));
  }
  const c = new Ft2Chan(await load());
  const got = (await skim('ft2', pcm, G.t0, { decode: (x, _, opts, utc) => ({ ft: c.decode(x, utc, opts) }), close: () => {} }, o)).flatMap((m) => ('ft' in m.found ? m.found.ft : [])) as Ft2Heard[];
  const last = Math.max(...got.map((d) => d.periodMs));
  const inTime = want.filter((w) => G.t0 + Number(w.split(' ')[0]) * 3750 <= last);
  expect(want.length).toBeGreaterThan(9);
  expect(got.map(say).sort()).toEqual(inTime.sort());
}, 120_000);

it('JS8: every frame and message of the original’s', async () => {
  const dir = new URL('../../../js8/', import.meta.url);
  const mod = (await (await import(/* @vite-ignore */ new URL('js8.mjs', dir).href)).default()) as Js8Module & { HEAPU8: Uint8Array };
  const B = (await import(/* @vite-ignore */ new URL('testdata/band.mjs', dir).href)) as { band(t: (submode: number, kind: number, frame: string) => Uint8Array): Int16Array; FRAMES: [number, number, number, number, number, number, string][] };
  const x = B.band((submode, kind, frame) => {
    const p = mod.ccall('hl2js8_encode', 'number', ['number', 'number', 'string'], [submode, kind, frame]);
    return mod.HEAPU8.slice(p, p + 79);
  });
  const golden = (readFileSync(new URL('testdata/golden.txt', dir), 'utf8') as string).trim().split('\n').map((l) => l.split('\t'));
  const c = new Js8Chan(mod, 7.078e6);
  const t0 = Date.UTC(2026, 9, 8);
  const news = (await skim('js8', x, t0, { decode: (a, _, opts, utc) => ({ js8: c.decode(a, utc, opts as Js8ChanOpts) }), close: () => c.close() }, { set: 15, me: { call: 'K1ABC', grid: '' } })).flatMap((m) => ('js8' in m.found ? [m.found.js8] : []));
  expect(news.flatMap((n) => n.frames.map((f) => `${(f.utc - t0) / 1000} ${f.submode} ${f.frame}`)).sort()).toEqual(B.FRAMES.map(([at, submode, , , , , frame]) => `${at} ${submode} ${frame}`).sort());
  expect(news.flatMap((n) => n.messages.map((m) => [m.from, m.to, m.cmd, m.num, m.text].join(' '))).sort()).toEqual(
    golden.filter((l) => l[0] === 'message').map((l) => l.slice(1, 6).join(' ')).sort(),
  );
}, 120_000);
