// The RADE receivers' worker (radepool.ts), one for the page: each version's module (web/rade, public/rade/ in the
// page: V1's rade.mjs, V2's rade2.mjs) loaded with the first receiver of that version, then a RadeRx per key (a
// receiver), 8 kHz audio in, speech and what it found out.
//   in:  {type: 'init', base}                  base: the URL the modules are at
//        {type: 'open', key, bwe, version}     bwe: the bandwidth extension (48 kHz speech; off: 16 kHz, raised here)
//        {type: 'bwe', key, on}
//        {type: 'audio', key, gen, x}          8 kHz samples; a new gen (a retune) starts it looking afresh
//        {type: 'drop', key}
//   out: {type: 'ready', version} | {type: 'error', version, message}
//        {type: 'speech', key, x}              48 kHz mono, as it's decoded (V1 120 ms at a time, V2 40 ms)
//        {type: 'status', key, sync, snr, offset, mistune, ppm}   on a change of sync or mistune, else four times a
//                                              second of audio (mistune and ppm V2's: 0 and NaN in V1)
//        {type: 'call', key, call, snr, offset}     a callsign read (its check passed): V1's from an end of over,
//                                              V2's from the stream

import { RadeRx, moduleFile, type RadeFactory, type RadeModule, type RadeVersion } from './radewasm';
import { Interpolator } from '../interp';

const post = (m: unknown, t: Transferable[] = []) => (self as unknown as Worker).postMessage(m, t);
let base = '';
const mods = new Map<RadeVersion, RadeModule>();
const loading = new Set<RadeVersion>();

interface Rx {
  rx: RadeRx;
  gen: number;
  sync: boolean;
  mistune: number;
  calls: number;
  /** Samples in since the last status. */
  since: number;
  /** 16 kHz speech to 48 (the bandwidth extension off). */
  up: Interpolator | null;
}
const rxs = new Map<string, Rx>();
/** Opened before their module was in. */
const waiting = new Map<string, { bwe: boolean; version: RadeVersion }>();

function open(key: string, bwe: boolean, m: RadeModule): void {
  rxs.get(key)?.rx.close();
  const rx = new RadeRx(m);
  rx.bwe = bwe;
  rxs.set(key, { rx, gen: 0, sync: false, mistune: 0, calls: 0, since: 0, up: bwe ? null : new Interpolator(3) });
}

function load(version: RadeVersion): void {
  if (mods.has(version) || loading.has(version)) return;
  loading.add(version);
  import(/* @vite-ignore */ `${base}${moduleFile(version)}`)
    .then((x: { default: RadeFactory }) => x.default({ locateFile: (f: string) => base + f }))
    .then(
      (m) => {
        loading.delete(version);
        mods.set(version, m);
        for (const [key, w] of waiting) {
          if (w.version !== version) continue;
          open(key, w.bwe, m);
          waiting.delete(key);
        }
        post({ type: 'ready', version });
      },
      (err: unknown) => {
        loading.delete(version);
        post({ type: 'error', version, message: String((err as Error)?.message ?? err) });
      },
    );
}

function status(key: string, r: Rx): void {
  r.since = 0;
  post({
    type: 'status',
    key,
    sync: r.sync,
    snr: r.sync ? r.rx.snr : NaN,
    offset: r.sync ? r.rx.freqOffset : NaN,
    mistune: r.mistune,
    ppm: r.sync ? r.rx.clockPpm : NaN,
  });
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
  const mistune = r.rx.mistune;
  r.since += x.length;
  if (sync !== r.sync || mistune !== r.mistune) {
    r.sync = sync;
    r.mistune = mistune;
    status(key, r);
  } else if (r.since >= 2000) status(key, r);
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; key: string; [k: string]: unknown };
  if (m.type === 'init') {
    base = String(m.base);
    return;
  }
  if (m.type === 'open') {
    const version: RadeVersion = m.version === 2 ? 2 : 1;
    const bwe = m.bwe !== false;
    const mod = mods.get(version);
    waiting.delete(m.key);
    if (mod) open(m.key, bwe, mod);
    else {
      rxs.get(m.key)?.rx.close();
      rxs.delete(m.key);
      waiting.set(m.key, { bwe, version });
      load(version);
    }
    return;
  }
  if (m.type === 'drop') {
    waiting.delete(m.key);
    rxs.get(m.key)?.rx.close();
    rxs.delete(m.key);
    return;
  }
  const w = waiting.get(m.key);
  if (w && m.type === 'bwe') w.bwe = m.on === true;
  const r = rxs.get(m.key);
  if (!r) return;
  if (m.type === 'bwe') {
    r.rx.bwe = m.on === true;
    r.up = m.on === true ? null : new Interpolator(3);
  } else if (m.type === 'audio') audio(m.key, r, Number(m.gen), m.x as Float32Array);
});
