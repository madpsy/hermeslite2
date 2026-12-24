// One receiver's FT2 decoder: Decodium's, built to WebAssembly (web/ft2, public/ft2/, GPL-3.0-or-later). Its state is
// the module's (what it heard is looked for again two periods later), so a receiver has a worker of its own.
//   in:  {type: 'init', base}   base: the URL ft2.mjs and ft2.wasm are at
//        {type: 'decode', job, samples (12 kHz, 3.75 s), opts}
//        {type: 'reset'}        another band, or a break in the audio: what was heard forgotten
//   out: {type: 'ready'} | {type: 'error', message}   once loaded
//        {type: 'result', job, decodes, ms} | {type: 'failed', job, message}

import type { Ft2Raw } from './ft2';

interface Ft2Module {
  decode(samples: Float32Array, options: object): Ft2Raw[];
  reset(): void;
}

let mod: Promise<Ft2Module> | null = null;

async function load(base: string): Promise<Ft2Module> {
  const { default: createFt2 } = (await import(/* @vite-ignore */ `${base}ft2.mjs`)) as { default: (o: object) => Promise<Ft2Module> };
  // (it says which LDPC decoder it chose, on standard error: no news to anyone here)
  return createFt2({ printErr: () => {} });
}

self.onmessage = async (e: MessageEvent) => {
  const m = e.data as { type: string; base?: string; job?: number; samples?: Float32Array; opts?: object };
  if (m.type === 'init') {
    mod = load(m.base!);
    mod.then(
      () => postMessage({ type: 'ready' }),
      (err: unknown) => postMessage({ type: 'error', message: err instanceof Error ? err.message : String(err) }),
    );
    return;
  }
  try {
    const d = await mod!;
    if (m.type === 'reset') d.reset();
    else if (m.type === 'decode') {
      const t = performance.now();
      const decodes = d.decode(m.samples!, m.opts!);
      postMessage({ type: 'result', job: m.job, decodes, ms: performance.now() - t });
    }
  } catch (err) {
    if (m.type === 'decode') postMessage({ type: 'failed', job: m.job, message: err instanceof Error ? err.message : String(err) });
  }
};
