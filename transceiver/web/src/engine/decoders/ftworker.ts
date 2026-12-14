// A worker of the FT decoders' pool (ftpool.ts): WSJT-X's FT8 / FT4 decoder (jt9, built to WebAssembly; public/ft/,
// GPL-3.0-or-later). It keeps a decoder per instance and dial (WSJT-X carries hashed calls and a-priori state from
// period to period) and decodes one period at a time.
//   in:  {type: 'init', base}   base: the URL ft.mjs and ft.wasm are at
//        {type: 'decode', job, key, mode, dial, utc (HHMMSS), samples (12 kHz, the whole period), opts}
//        {type: 'drop', key}     the instance is gone
//   out: {type: 'ready'} | {type: 'error', message}   once loaded
//        {type: 'result', job, decodes, ms} | {type: 'failed', job, message}

interface FtDecoder {
  decode(samples: Float32Array, utc: number, options?: object): { decodes: { snr: number; dt: number; freq: number; message: string; lowConfidence: boolean; ap: number }[] };
  delete(): void;
}
interface FtModule {
  Decoder: new (mode: string) => FtDecoder;
}

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let ft: FtModule | null = null;
let loading: Promise<void> = Promise.resolve();
const decoders = new Map<string, { mode: string; dial: number; dec: FtDecoder }>();

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  if (m.type === 'init') {
    const base = String(m.base);
    loading = import(/* @vite-ignore */ `${base}ft.mjs`)
      .then((mod: { default: (o: object) => Promise<FtModule> }) => mod.default({ locateFile: (f: string) => base + f }))
      .then(
        (x) => {
          ft = x;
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
  if (!ft) {
    post({ type: 'failed', job: m.job, message: 'the decoder did not load' });
    return;
  }
  const key = String(m.key);
  const mode = String(m.mode);
  const dial = Number(m.dial);
  let d = decoders.get(key);
  if (!d || d.mode !== mode || d.dial !== dial) {
    d?.dec.delete();
    d = { mode, dial, dec: new ft.Decoder(mode) };
    decoders.set(key, d);
  }
  const t = performance.now();
  try {
    const r = d.dec.decode(m.samples as Float32Array, Number(m.utc), m.opts as object);
    const decodes = r.decodes.map(({ snr, dt, freq, message, lowConfidence, ap }) => ({ snr, dt, freq, message, lowConfidence, ap }));
    post({ type: 'result', job: m.job, decodes, ms: performance.now() - t });
  } catch (err) {
    post({ type: 'failed', job: m.job, message: String((err as Error)?.message ?? err) });
  }
}
