// The RTTY receiver's worker (rttypool.ts): the server tree's rtty crate's receiver, built to WebAssembly
// (public/rtty/rtty.wasm, by scripts/build-rtty.mjs), one module for the page and a receiver per key (a receiver's
// decoder). Mono 12 kHz audio in; the characters read, locks and losses out as they happen, and its state (the tones
// as tuned, signal to noise, polarity, quality) four times a second of audio.
//   in:  {type: 'init', base}                     base: the URL rtty.wasm is at
//        {type: 'open', key, rate, opts}           a receiver (opts: RttyOpts)
//        {type: 'set', key, opts}                  new settings (a new speed or shift starts it afresh)
//        {type: 'audio', key, gen, x}              samples; a new gen (a retune) starts it afresh
//        {type: 'find', key, near, range, req}     the higher tone of a pair near `near` (Hz), from its spectrum
//        {type: 'drop', key}
//   out: {type: 'ready'} | {type: 'error', message}
//        {type: 'text', key, gen, text, sure}      characters, and a digit each for how sure ('0'..'9')
//        {type: 'lock', key, gen, locked, reverse}
//        {type: 'status', key, gen, state, hiHz, snrDb, reverse, quality, afcHz}
//        {type: 'found', key, req, hz}             hz NaN: none

import type { RttyOpts } from './spec';

interface Exports {
  memory: WebAssembly.Memory;
  rtty_new(rate: number, hi: number, shift: number, baud: number, pol: number, usos: number, afc: number): number;
  rtty_free(h: number): void;
  rtty_set(h: number, hi: number, shift: number, baud: number, pol: number, usos: number, afc: number): void;
  rtty_input(h: number, n: number): number;
  rtty_feed(h: number, n: number): number;
  rtty_events(h: number): number;
  rtty_status(h: number): number;
  rtty_find(h: number, near: number, range: number): number;
}

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let ex: Exports | null = null;

interface Rx {
  h: number;
  rate: number;
  opts: RttyOpts;
  gen: number;
  fed: number;
  told: number;
}
const rxs = new Map<string, Rx>();

const pol = (o: RttyOpts) => (o.polarity === 'normal' ? 1 : o.polarity === 'reverse' ? 2 : 0);
const make = (rate: number, o: RttyOpts) => ex!.rtty_new(rate, o.markHz, o.shift, o.baud, pol(o), o.usos ? 1 : 0, o.afc ? 1 : 0);

function status(key: string, r: Rx): void {
  const p = ex!.rtty_status(r.h) >>> 3;
  const s = new Float64Array(ex!.memory.buffer, p * 8, 6);
  post({ type: 'status', key, gen: r.gen, state: s[0], hiHz: s[1], snrDb: s[2], reverse: s[3] === 1, quality: s[4], afcHz: s[5] });
}

function audio(key: string, gen: number, x: Float32Array): void {
  const r = rxs.get(key);
  if (!ex || !r || !x.length) return;
  if (gen !== r.gen) {
    // (a retune: read afresh)
    ex.rtty_free(r.h);
    r.h = make(r.rate, r.opts);
    r.gen = gen;
  }
  let text = '';
  let sure = '';
  for (let at = 0; at < x.length; at += 4096) {
    const part = x.subarray(at, Math.min(x.length, at + 4096));
    const ip = ex.rtty_input(r.h, part.length);
    new Float32Array(ex.memory.buffer, ip, part.length).set(part);
    const n = ex.rtty_feed(r.h, part.length);
    if (n === 0) continue;
    const ev = new Uint32Array(ex.memory.buffer, ex.rtty_events(r.h), n * 3);
    for (let i = 0; i < n; i++) {
      const [k, a, b] = [ev[3 * i]!, ev[3 * i + 1]!, ev[3 * i + 2]!];
      if (k === 1) {
        text += String.fromCodePoint(a);
        sure += String(Math.min(9, Math.floor(b / 100)));
      } else {
        if (text) post({ type: 'text', key, gen, text, sure });
        text = sure = '';
        post({ type: 'lock', key, gen, locked: k === 2, reverse: k === 2 && a === 1 });
      }
    }
  }
  if (text) post({ type: 'text', key, gen, text, sure });
  r.fed += x.length;
  if (r.fed - r.told >= r.rate / 4) {
    r.told = r.fed;
    status(key, r);
  }
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  if (m.type === 'init') {
    const url = `${String(m.base)}rtty.wasm`;
    fetch(url)
      .then((r) => {
        if (!r.ok) throw new Error(`rtty.wasm: HTTP ${r.status}`);
        return r.arrayBuffer();
      })
      .then((b) => WebAssembly.instantiate(b, {}))
      .then(
        (w) => {
          ex = w.instance.exports as unknown as Exports;
          post({ type: 'ready' });
        },
        (err: unknown) => post({ type: 'error', message: String((err as Error)?.message ?? err) }),
      );
  } else if (!ex) {
    return;
  } else if (m.type === 'open') {
    const key = String(m.key);
    const old = rxs.get(key);
    if (old) ex.rtty_free(old.h);
    const opts = m.opts as RttyOpts;
    const rate = Number(m.rate);
    rxs.set(key, { h: make(rate, opts), rate, opts, gen: 0, fed: 0, told: 0 });
  } else if (m.type === 'set') {
    const r = rxs.get(String(m.key));
    if (!r) return;
    r.opts = m.opts as RttyOpts;
    const o = r.opts;
    ex.rtty_set(r.h, o.markHz, o.shift, o.baud, pol(o), o.usos ? 1 : 0, o.afc ? 1 : 0);
    status(String(m.key), r);
  } else if (m.type === 'audio') {
    audio(String(m.key), Number(m.gen), m.x as Float32Array);
  } else if (m.type === 'find') {
    const r = rxs.get(String(m.key));
    post({ type: 'found', key: m.key, req: m.req, hz: r ? ex.rtty_find(r.h, Number(m.near), Number(m.range)) : NaN });
  } else if (m.type === 'drop') {
    const r = rxs.get(String(m.key));
    if (r) ex.rtty_free(r.h);
    rxs.delete(String(m.key));
  }
});

export {};
