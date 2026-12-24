// The JS8 receiver's worker (js8pool.ts): JS8Call's decoder, its 60 s of audio and its message assembly, built to
// WebAssembly (public/js8/, from web/js8), one module for the page and a receiver per key. Mono 12 kHz audio in, each
// block with its UTC stamp and the dial; what's made of it out. Each speed's part of the decoder is made when it's
// first listened to (some seconds on a small machine), shared by every receiver, and kept.
//   in:  {type: 'init', base}                              base: the URL js8.mjs is at
//        {type: 'open', key, set, me}                      set: the speeds' bits; me: {call, grid}
//        {type: 'listen', key, set} | {type: 'me', key, me}
//        {type: 'audio', key, utc, dial, x}                x: Float32Array, 12 kHz, ±1; utc: its first sample, ms
//        {type: 'close', key}
//   out: {type: 'ready'} | {type: 'error', message}
//        {type: 'making', on}                              getting a speed's decoder ready, and done
//        {type: 'took', key, n}                            so many samples done with
//        {type: 'news', key, dial, news}                   news: js8.ts's News

import type { News } from '../js8';

interface Js8Module {
  HEAP16: Int16Array;
  UTF8ToString(p: number): string;
  ccall(name: string, ret: string | null, types: string[], args: unknown[]): number;
  _hl2js8_prepare(set: number): number;
  _hl2js8_open(): number;
  _hl2js8_close(h: number): void;
  _hl2js8_listen(h: number, set: number): void;
  _hl2js8_in(h: number, n: number): number;
  _hl2js8_push(h: number, n: number, utc: number, dial: number): void;
  _hl2js8_take(h: number): number;
}

const EMPTY = '{"frames":[],"messages":[],"rows":[],"gone":[],"calls":[],"spots":[],"runs":[]}';

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let mod: Js8Module | null = null;
let made = 0;
const rxs = new Map<string, number>();

function prepare(set: number): void {
  if (!(set & ~made)) return;
  post({ type: 'making', on: true });
  if (mod!._hl2js8_prepare(set) !== 0) throw new Error('not enough memory');
  made |= set;
  post({ type: 'making', on: false });
}

const station = (h: number, me: { call: string; grid: string }) => mod!.ccall('hl2js8_station', null, ['number', 'string', 'string', 'string'], [h, me.call, me.grid, '']);

function handle(m: { type: string; [k: string]: unknown }): void {
  const key = String(m.key);
  const h = rxs.get(key);
  if (m.type === 'open') {
    if (h) mod!._hl2js8_close(h);
    prepare(Number(m.set));
    const n = mod!._hl2js8_open();
    mod!._hl2js8_listen(n, Number(m.set));
    station(n, m.me as { call: string; grid: string });
    rxs.set(key, n);
  } else if (!h) {
    return;
  } else if (m.type === 'listen') {
    prepare(Number(m.set));
    mod!._hl2js8_listen(h, Number(m.set));
  } else if (m.type === 'me') station(h, m.me as { call: string; grid: string });
  else if (m.type === 'close') {
    mod!._hl2js8_close(h);
    rxs.delete(key);
  } else if (m.type === 'audio') {
    const x = m.x as Float32Array;
    const dial = Number(m.dial);
    const at = mod!._hl2js8_in(h, x.length) >> 1;
    const to = mod!.HEAP16;
    for (let i = 0; i < x.length; i++) to[at + i] = Math.max(-32768, Math.min(32767, Math.round(x[i]! * 32768)));
    mod!._hl2js8_push(h, x.length, Number(m.utc), dial);
    const s = mod!.UTF8ToString(mod!._hl2js8_take(h));
    if (s !== EMPTY) post({ type: 'news', key, dial, news: JSON.parse(s) as News });
    post({ type: 'took', key, n: x.length });
  }
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  const failed = (err: unknown) => post({ type: 'error', message: String((err as Error)?.message ?? err) });
  if (m.type === 'init') {
    const url = `${String(m.base)}js8.mjs`;
    import(/* @vite-ignore */ url)
      .then((x: { default: () => Promise<Js8Module> }) => x.default())
      .then((j) => {
        mod = j;
        post({ type: 'ready' });
      })
      .catch(failed);
  } else if (mod) {
    try {
      handle(m);
    } catch (err) {
      failed(err);
    }
  }
});

export {};
