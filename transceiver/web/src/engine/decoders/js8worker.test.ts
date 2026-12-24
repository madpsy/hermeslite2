// The JS8 receiver as the page runs it (js8worker.ts with web/js8/js8.wasm) against the original decoder, built for a
// PC as its own program is: a minute of a made-up band (web/js8/testdata/band.mjs) at four speeds at once,
// stations on top of each other and one with a period lost. Every frame and message must come out the same, to the
// last digit printed (testdata/golden.txt, from web/js8/check.sh).
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import type { News } from '../js8';

// (Node's file reading, which the page's types don't know: tests run in node)
const { readFileSync } = (await import(/* @vite-ignore */ `node:${'fs'}`)) as { readFileSync(path: string, enc: string): string };
const dir = (f: string) => new URL(`../../../js8/${f}`, import.meta.url);
const golden = readFileSync(decodeURIComponent(dir('testdata/golden.txt').pathname), 'utf8').trim().split('\n');
const { band, HZ, FRAMES } = (await import(/* @vite-ignore */ dir('testdata/band.mjs').href)) as {
  band(tones: (submode: number, kind: number, frame: string) => Uint8Array): Int16Array;
  HZ: number;
  FRAMES: [number, number, number, number, number, number, string][];
};

const T0 = Date.UTC(2026, 9, 8);
const ALL = 1 | 2 | 4 | 8;
type Out = { type: string; key?: string; news?: News; message?: string; on?: boolean; n?: number };
const said: Out[] = [];
let tell: (m: object) => void;
let x: Int16Array;

/** The band through a receiver of the worker's, in blocks of `n`: what it said. */
function hear(key: string, n = 300, from = 0): Out[] {
  said.length = 0;
  for (let i = from; i < x.length; i += n) {
    tell({ type: 'audio', key, utc: T0 + (i * 1000) / HZ, dial: 7_078_000, x: Float32Array.from(x.subarray(i, i + n), (v) => v / 32768) });
  }
  return [...said];
}
const news = (o: Out[]) => o.flatMap((m) => (m.news ? [m.news] : []));
/** As golden.txt has them. */
const frames = (o: Out[]) => news(o).flatMap((n) => n.frames.map((f) => ['frame', f.submode, f.snr, f.dt.toFixed(3), f.freq.toFixed(3), f.quality.toFixed(3), f.kind, f.frame].join('\t')));
const messages = (o: Out[]) => news(o).flatMap((n) => n.messages.map((m) => ['message', m.from, m.to, m.cmd, m.num, m.text, m.snr, m.freq].join('\t')));

beforeAll(async () => {
  let hear: (e: { data: object }) => void = () => {};
  const until = async (type: string) => {
    for (let i = 0; i < 1200 && !said.some((m) => m.type === type || m.type === 'error'); i++) await new Promise((r) => setTimeout(r, 50));
    expect(said.map((m) => m.message ?? m.type)).toContain(type);
  };
  (globalThis as unknown as { self: unknown }).self = {
    postMessage: (m: Out) => said.push(m),
    addEventListener: (_: string, f: typeof hear) => (hear = f),
  };
  await import('./js8worker');
  tell = (data) => hear({ data });
  tell({ type: 'init', base: dir('').href });
  await until('ready');
  const j = await ((await import(/* @vite-ignore */ dir('js8.mjs').href)) as { default: () => Promise<{ HEAPU8: Uint8Array; ccall(...a: unknown[]): number }> }).default();
  x = band((submode, kind, frame) => {
    const p = j.ccall('hl2js8_encode', 'number', ['number', 'number', 'string'], [submode, kind, frame]);
    return j.HEAPU8.slice(p, p + 79);
  });
  tell({ type: 'open', key: 'a', set: ALL, me: { call: 'K1ABC', grid: '' } });
}, 120_000);
afterAll(() => tell({ type: 'close', key: 'a' }));

describe('the JS8 receiver', () => {
  it('the original decoder’s frames and messages, digit for digit', () => {
    const o = hear('a');
    expect(o.filter((m) => m.type === 'error')).toEqual([]);
    expect(frames(o)).toEqual(golden.filter((l) => l.startsWith('frame')));
    expect(messages(o)).toEqual(golden.filter((l) => l.startsWith('message')));
    // (each in the period it was sent in, and every sample accounted for)
    const sent = FRAMES.map(([at, submode, , , , , frame]) => `${at} ${submode} ${frame}`).sort();
    expect(news(o).flatMap((n) => n.frames.map((f) => `${(f.utc - T0) / 1000} ${f.submode} ${f.frame}`)).sort()).toEqual(sent);
    expect(o.reduce((s, m) => s + (m.type === 'took' ? m.n! : 0), 0)).toBe(x.length);
  }, 120_000);

  it('only the speeds listened to, for a second receiver with the same decoder, started half-way', () => {
    tell({ type: 'open', key: 'b', set: 1, me: { call: '', grid: '' } });
    const all = hear('b', 1200, 15 * HZ);
    expect(new Set(news(all).flatMap((n) => n.frames.map((f) => f.submode)))).toEqual(new Set([0]));
    // (the weakest, under K1ABC's, isn't got this way: nor is it by the original)
    expect(frames(all).map((l) => l.split('\t')[7])).toEqual(['-X9bt2dQGTWV', 'xb5AjSYkoF++', 'Vk64SQgN+De0']);
    tell({ type: 'close', key: 'b' });
    expect(hear('b', 12_000)).toEqual([]);
  }, 120_000);
});
