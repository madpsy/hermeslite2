// The WSPR decoder's worker (wsprpool.ts): WSJT-X's wsprd, built to WebAssembly (public/wspr/, GPL-3.0-or-later).
// It keeps a decoder per instance and dial (wsprd carries its hash table, the calls type 3 messages name, from
// period to period, as WSJT-X does on one dial) and decodes one period at a time.
//   in:  {type: 'init', base}   base: the URL wspr.mjs and wspr.wasm are at
//        {type: 'decode', job, key, dial (Hz), date (YYMMDD), time (HHMM), samples (12 kHz, from the period's start),
//         opts (wsprd's)}
//        {type: 'drop', key}     the instance is gone
//   out: {type: 'ready'} | {type: 'error', message}   once loaded
//        {type: 'result', job, decodes, ms} | {type: 'failed', job, message}

interface Raw {
  snr: number;
  dt: number;
  freq: number;
  drift: number;
  message: string;
  callsign: string;
  grid: string;
  power: number;
  /** The decode as wsprd writes it to ALL_WSPR.TXT. */
  allWsprLine: string;
}
interface WsprDecoder {
  decode(samples: Float32Array, options?: object): { decodes: Raw[] };
  release(): void;
  delete(): void;
}
interface WsprModule {
  WsprDecoder: new () => WsprDecoder;
}

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let wspr: WsprModule | null = null;
let loading: Promise<void> = Promise.resolve();
const decoders = new Map<string, { dial: number; dec: WsprDecoder }>();

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  if (m.type === 'init') {
    const base = String(m.base);
    loading = import(/* @vite-ignore */ `${base}wspr.mjs`)
      .then((mod: { default: (o: object) => Promise<WsprModule> }) => mod.default({ locateFile: (f: string) => base + f }))
      .then(
        (x) => {
          wspr = x;
          post({ type: 'ready' });
        },
        (err: unknown) => post({ type: 'error', message: String((err as Error)?.message ?? err) }),
      );
    return;
  }
  if (m.type === 'drop') {
    const d = decoders.get(String(m.key));
    d?.dec.delete();
    decoders.delete(String(m.key));
    return;
  }
  if (m.type === 'decode') void decode(m);
});

async function decode(m: { [k: string]: unknown }): Promise<void> {
  await loading;
  if (!wspr) {
    post({ type: 'failed', job: m.job, message: 'the decoder did not load' });
    return;
  }
  const key = String(m.key);
  const dial = Number(m.dial);
  let d = decoders.get(key);
  if (!d || d.dial !== dial) {
    d?.dec.delete();
    d = { dial, dec: new wspr.WsprDecoder() };
    decoders.set(key, d);
  }
  const t = performance.now();
  try {
    const r = d.dec.decode(m.samples as Float32Array, { ...(m.opts as object), dialFreq: dial / 1e6, date: String(m.date), time: String(m.time) });
    d.dec.release();
    const decodes = r.decodes.map(({ snr, dt, freq, drift, message, callsign, grid, power, allWsprLine }) => ({ snr, dt, freq, drift, message, callsign, grid, power, allWsprLine }));
    post({ type: 'result', job: m.job, decodes, ms: performance.now() - t });
  } catch (err) {
    post({ type: 'failed', job: m.job, message: String((err as Error)?.message ?? err) });
  }
}

export {};
