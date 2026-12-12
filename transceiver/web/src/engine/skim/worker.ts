// A worker of the skimmer's pool: core.ts with the decoders, the same ones the decoder windows have (public/ft/,
// public/wspr/; GPL-3.0-or-later), each loaded when a channel first needs it.
//   in:  {type: 'init', ft, wspr}   the URLs their modules are at; then core.ts's messages
//   out: core.ts's

import { Core, type ChanDecoder, type ToCore } from './core';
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

let at = { ft: '', wspr: '' };
const mods = new Map<string, Promise<unknown>>();
function load<T>(base: string, file: string): Promise<T> {
  let m = mods.get(file);
  if (!m) {
    m = import(/* @vite-ignore */ `${base}${file}`).then((x: { default: (o: object) => Promise<T> }) => x.default({ locateFile: (f: string) => base + f }));
    mods.set(file, m);
    // (not kept if it failed: tried again for the next period)
    m.catch(() => mods.delete(file));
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
  const m = e.data as ToCore | { type: 'init'; ft: string; wspr: string };
  if (m.type === 'init') at = { ft: m.ft, wspr: m.wspr };
  else core.message(m);
});
