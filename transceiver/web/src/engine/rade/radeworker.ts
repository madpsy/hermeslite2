// The RADE receivers' worker (radepool.ts), one for the page: rade.mjs (web/rade, public/rade/ in the page) loaded
// with the first receiver in RADE, then a RadeRx per key (a receiver), 8 kHz audio in, speech and what it found out.
//   in:  {type: 'init', base}                  base: the URL rade.mjs and rade.wasm are at
//        {type: 'open', key, bwe}              bwe: the bandwidth extension (48 kHz speech; off: 16 kHz, raised here)
//        {type: 'bwe', key, on}
//        {type: 'audio', key, gen, x}          8 kHz samples; a new gen (a retune) starts it looking afresh
//        {type: 'drop', key}
//   out: {type: 'ready'} | {type: 'error', message}
//        {type: 'speech', key, x}              48 kHz mono, as it's decoded (120 ms at a time)
//        {type: 'status', key, sync, snr, offset}   on a change of sync, else four times a second of audio
//        {type: 'call', key, call, snr, offset}     a callsign read from an end of over (its check passed)

import { RadeRx, type RadeFactory } from './radewasm';
import { Interpolator } from '../interp';

const post = (m: unknown, t: Transferable[] = []) => (self as unknown as Worker).postMessage(m, t);
let mod: Awaited<ReturnType<RadeFactory>> | null = null;

interface Rx {
  rx: RadeRx;
  gen: number;
  sync: boolean;
  calls: number;
  /** Samples in since the last status. */
  since: number;
  /** 16 kHz speech to 48 (the bandwidth extension off). */
  up: Interpolator | null;
}
const rxs = new Map<string, Rx>();
/** Opened before the module was in. */
const waiting = new Map<string, boolean>();

function open(key: string, bwe: boolean): void {
  rxs.get(key)?.rx.close();
  const rx = new RadeRx(mod!);
  rx.bwe = bwe;
  rxs.set(key, { rx, gen: 0, sync: false, calls: 0, since: 0, up: bwe ? null : new Interpolator(3) });
}

function status(key: string, r: Rx): void {
  r.since = 0;
  post({ type: 'status', key, sync: r.sync, snr: r.sync ? r.rx.snr : NaN, offset: r.sync ? r.rx.freqOffset : NaN });
}

function audio(key: string, r: Rx, gen: number, x: Float32Array): void {
  if (gen !== r.gen) {
    r.gen = gen;
    r.rx.reset();
  }
  let speech = r.rx.process(x);
  if (speech.length) {
    if (r.up) speech = r.up.process(speech);
    post({ type: 'speech', key, x: speech }, [speech.buffer]);
  }
  const calls = r.rx.calls;
  if (calls !== r.calls) {
    r.calls = calls;
    post({ type: 'call', key, call: r.rx.callsign, snr: r.rx.snr, offset: r.rx.freqOffset });
  }
  const sync = r.rx.sync;
  r.since += x.length;
  if (sync !== r.sync) {
    r.sync = sync;
    status(key, r);
  } else if (r.since >= 2000) status(key, r);
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; key: string; [k: string]: unknown };
  if (m.type === 'init') {
    const base = String(m.base);
    import(/* @vite-ignore */ `${base}rade.mjs`)
      .then((x: { default: RadeFactory }) => x.default({ locateFile: (f: string) => base + f }))
      .then(
        (x) => {
          mod = x;
          for (const [key, bwe] of waiting) open(key, bwe);
          waiting.clear();
          post({ type: 'ready' });
        },
        (err: unknown) => post({ type: 'error', message: String((err as Error)?.message ?? err) }),
      );
    return;
  }
  if (m.type === 'open') {
    if (mod) open(m.key, m.bwe !== false);
    else waiting.set(m.key, m.bwe !== false);
    return;
  }
  if (m.type === 'drop') {
    waiting.delete(m.key);
    rxs.get(m.key)?.rx.close();
    rxs.delete(m.key);
    return;
  }
  const r = rxs.get(m.key);
  if (!r) return;
  if (m.type === 'bwe') {
    r.rx.bwe = m.on === true;
    r.up = m.on === true ? null : new Interpolator(3);
  } else if (m.type === 'audio') audio(m.key, r, Number(m.gen), m.x as Float32Array);
});
