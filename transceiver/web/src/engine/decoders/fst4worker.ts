// The worker of an FST4 or FST4W decoder (fst4pool.ts), one each: WSJT-X's decoders built to WebAssembly (public/fst4/,
// GPL-3.0-or-later; web/fst4/), decoding one period at a time.
//   in:  {type: 'init', base, saved}   base: the URL fst4.mjs and fst4.wasm are at; saved: what an earlier worker's
//                                      decoder had heard (its result's `saved`), or ''
//        {type: 'decode', ask (Fst4Ask), samples (12 kHz, from the period's start)}
//   out: {type: 'ready'} | {type: 'error', message}   once loaded
//        {type: 'result', decodes, ms, saved} | {type: 'failed', message}

import { Fst4Decoder, type Fst4Ask, type Fst4Module } from './fst4wasm';

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let dec: Fst4Decoder | null = null;
let loading: Promise<void> = Promise.resolve();

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; base?: string; saved?: string; ask?: Fst4Ask; samples?: Float32Array };
  if (m.type === 'init') {
    const base = String(m.base);
    loading = import(/* @vite-ignore */ `${base}fst4.mjs`)
      .then((mod: { default: (o: object) => Promise<Fst4Module> }) => mod.default({ locateFile: (f: string) => base + f }))
      .then(
        (x) => {
          dec = new Fst4Decoder(x);
          if (m.saved) dec.load(m.saved);
          post({ type: 'ready' });
        },
        (err: unknown) => post({ type: 'error', message: String((err as Error)?.message ?? err) }),
      );
  } else if (m.type === 'decode') void decode(m.ask!, m.samples!);
});

async function decode(ask: Fst4Ask, samples: Float32Array): Promise<void> {
  await loading;
  if (!dec) return;
  const t = performance.now();
  try {
    const decodes = dec.decode(samples, ask);
    post({ type: 'result', decodes, ms: performance.now() - t, saved: ask.kind === 'fst4w' ? dec.save() : '' });
  } catch (err) {
    post({ type: 'failed', message: String((err as Error)?.message ?? err) });
  }
}
