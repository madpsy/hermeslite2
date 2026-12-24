// A worker of the skimmer's pool: core.ts with the decoders, the same ones the decoder windows have (public/ft/,
// public/ft2/, public/js8/, public/wspr/; GPL-3.0-or-later), each loaded when a channel first needs it.
//   in:  {type: 'init', ft, ft2, js8, wspr}   the URLs their modules are at; then core.ts's messages
//   out: core.ts's

import { Core, type ChanDecoder, type ToCore } from './core';
import { Ft2Chan, type Ft2Module } from './ft2chan';
import { Js8Chan, type Js8ChanOpts, type Js8Module } from './js8chan';
import { MODE, type SkimMode } from './modes';
import type { FtRaw } from '../decoders/ftpool';
import type { WsprRaw } from '../decoders/wsprpool';
import { hhmmss } from '../decoders/periods';

interface FtModule {
  Decoder: new (mode: string) => { decode(x: Float32Array, utc: number, o: object): { decodes: FtRaw[] }; delete(): void };
}
interface WsprModule {
  WsprDecoder: new () => { decode(x: Float32Array, o: object): { decodes: WsprRaw[] }; release(): void; delete(): void };
}

type Bases = Record<'ft' | 'ft2' | 'js8' | 'wspr', string>;
let at: Bases = { ft: '', ft2: '', js8: '', wspr: '' };
const mods = new Map<string, Promise<unknown>>();
/** A module, by where it is: one for all this worker’s channels, or (`own`) one each (FT2’s, which says on standard error which
 * LDPC decoder it chose: no news to anyone). */
function load<T>(base: string, file: string, own = ''): Promise<T> {
  const key = file + own;
  let m = mods.get(key);
  if (!m) {
    m = import(/* @vite-ignore */ `${base}${file}`).then((x: { default: (o: object) => Promise<T> }) => x.default({ locateFile: (f: string) => base + f, ...(own ? { printErr: () => {} } : {}) }));
    mods.set(key, m);
    // (not kept if it failed: tried again for the next period)
    m.catch(() => mods.delete(key));
  }
  return m as Promise<T>;
}

async function open(mode: SkimMode, dial: number): Promise<ChanDecoder> {
  if (MODE[mode].decoder === 'ft') {
    const d = new (await load<FtModule>(at.ft, 'ft.mjs')).Decoder(mode);
    return {
      decode: (x, periodMs, o) => ({
        ft: d.decode(x, hhmmss(periodMs), o).decodes.map(({ snr, dt, freq, message, lowConfidence, ap }) => ({ snr, dt, freq, message, lowConfidence, ap })),
      }),
      close: () => d.delete(),
    };
  }
  if (MODE[mode].decoder === 'ft2') {
    const own = ` ${dial}`;
    const d = new Ft2Chan(await load<Ft2Module>(at.ft2, 'ft2.mjs', own));
    return { decode: (x, _, o, utcMs) => ({ ft: d.decode(x, utcMs, o) }), close: () => void mods.delete(`ft2.mjs${own}`) };
  }
  if (MODE[mode].decoder === 'js8') {
    const d = new Js8Chan(await load<Js8Module>(at.js8, 'js8.mjs'), dial);
    return { decode: (x, _, o, utcMs) => ({ js8: d.decode(x, utcMs, o as Js8ChanOpts) }), close: () => d.close() };
  }
  const d = new (await load<WsprModule>(at.wspr, 'wspr.mjs')).WsprDecoder();
  return {
    decode: (x, periodMs, o) => {
      const iso = new Date(periodMs).toISOString();
      const date = iso.slice(2, 4) + iso.slice(5, 7) + iso.slice(8, 10);
      const r = d.decode(x, { ...o, dialFreq: dial / 1e6, date, time: iso.slice(11, 13) + iso.slice(14, 16) });
      d.release();
      return { wspr: r.decodes.map(({ snr, dt, freq, drift, message, callsign, grid, power, allWsprLine }) => ({ snr, dt, freq, drift, message, callsign, grid, power, allWsprLine })) };
    },
    close: () => d.delete(),
  };
}

const core = new Core(open, (m) => (self as unknown as Worker).postMessage(m));

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as ToCore | ({ type: 'init' } & Bases);
  if (m.type === 'init') at = m;
  else core.message(m);
});
