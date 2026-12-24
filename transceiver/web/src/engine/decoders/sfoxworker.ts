// The SuperFox decoder's worker (sfox.ts): one module for the page, a decoder per key (a receiver's).
//   in:  {type: 'init', base}                 base: the URL sfox.wasm is at
//        {type: 'decode', key, id, x, calls}  a period, 12 kHz mono; calls: ones a hash may stand for
//        {type: 'drop', key}
//   out: {type: 'ready'} | {type: 'error', message}
//        {type: 'done', id, frame}            frame null: no SuperFox
//        {type: 'failed', id, message}

import { SfoxModule } from './sfoxmod';

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let mod: SfoxModule | null = null;
const open = new Map<string, number>();
const said = (e: unknown) => String((e as Error)?.message ?? e);

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  if (m.type === 'init') {
    fetch(`${String(m.base)}sfox.wasm`)
      .then((r) => {
        if (!r.ok) throw new Error(`sfox.wasm: HTTP ${r.status}`);
        return r.arrayBuffer();
      })
      .then((b) => SfoxModule.load(b))
      .then(
        (x) => {
          mod = x;
          post({ type: 'ready' });
        },
        (err: unknown) => post({ type: 'error', message: said(err) }),
      );
  } else if (m.type === 'decode' && mod) {
    const key = String(m.key);
    try {
      let h = open.get(key);
      if (h === undefined) open.set(key, (h = mod.open()));
      post({ type: 'done', id: m.id, frame: mod.decode(h, m.x as Float32Array, m.calls as string[]) });
    } catch (err) {
      // (a new one for the next period: this one may be broken)
      open.delete(key);
      post({ type: 'failed', id: m.id, message: said(err) });
    }
  } else if (m.type === 'drop' && mod) {
    const h = open.get(String(m.key));
    if (h !== undefined) mod.close(h);
    open.delete(String(m.key));
  }
});

export {};
