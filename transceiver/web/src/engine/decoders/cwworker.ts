// The CW reader's worker (cwpool.ts): the CW neural network's stream reader, built to WebAssembly (public/cwnn/), and
// its model: one module and one copy of the model, a reader per key (a receiver's decoder), each at its own rate. The
// reader reads a window every two seconds; text more than 1.5 s behind the newest audio is settled (push()), what
// follows is pending() and may still change; sure() and pendingSure() a digit a character (0: under 10% sure, 9: 90%
// or more); signal() the note (Hz) and speed (WPM) of the last few seconds, 0 until keying is heard.
//   in:  {type: 'init', base}               base: the URL cwnn.mjs, cwnn.wasm and the model are at
//        {type: 'audio', key, gen, rate, x}  mono samples (−1..1) at `rate`; a new gen (a retune) reads afresh
//        {type: 'flush', key}                settle what's being read (a retune, a stop)
//        {type: 'drop', key}                 the reader's gone
//   out: {type: 'ready'} | {type: 'error', message}         the module and the model, once
//        {type: 'text', key, gen, settled, sure, pending, pendingSure}
//        {type: 'signal', key, gen, pitch, wpm}            about once a second of audio
//        {type: 'failed', key, gen, message}               a reader wouldn't start

interface Reader {
  ok(): boolean;
  error(): string;
  push(samples: Float32Array): string;
  pending(): string;
  sure(): string;
  pendingSure(): string;
  signal(): { pitch: number; wpm: number };
  finish(): string;
  reset(): void;
  delete(): void;
}
interface CwNnModule {
  Reader: new (model: Uint8Array, rate: number) => Reader;
}

const MODEL = 'cw-nn-wide.onnx';

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let mod: CwNnModule | null = null;
let model: Uint8Array | null = null;
let failed = '';

interface Read {
  gen: number;
  rate: number;
  reader: Reader;
  shown: string;
  fed: number;
  told: number;
}
const reads = new Map<string, Read>();

function close(key: string): void {
  reads.get(key)?.reader.delete();
  reads.delete(key);
}

function settle(key: string, r: Read): void {
  const settled = r.reader.finish();
  if (settled || r.shown) post({ type: 'text', key, gen: r.gen, settled, sure: r.reader.sure(), pending: '', pendingSure: '' });
  r.reader.reset();
  r.shown = '';
}

function audio(key: string, gen: number, rate: number, x: Float32Array): void {
  if (!mod || !model || failed || !(rate > 0) || !x.length) return;
  let r = reads.get(key);
  if (r && (r.gen !== gen || r.rate !== rate)) {
    if (r.rate === rate) {
      // (a retune: what was read of the old frequency settled under its gen, the reader emptied for the new one)
      settle(key, r);
      r.gen = gen;
      r.fed = r.told = 0;
    } else {
      close(key);
      r = undefined;
    }
  }
  if (!r) {
    const reader = new mod.Reader(model, rate);
    if (!reader.ok()) {
      post({ type: 'failed', key, gen, message: reader.error() || 'the reader wouldn’t start' });
      reader.delete();
      return;
    }
    r = { gen, rate, reader, shown: '', fed: 0, told: 0 };
    reads.set(key, r);
  }
  const settled = r.reader.push(x);
  const pending = r.reader.pending();
  if (settled || pending !== r.shown) {
    r.shown = pending;
    post({ type: 'text', key, gen, settled, sure: r.reader.sure(), pending, pendingSure: r.reader.pendingSure() });
  }
  r.fed += x.length / rate;
  if (r.fed - r.told >= 1) {
    r.told = r.fed;
    const s = r.reader.signal();
    post({ type: 'signal', key, gen, pitch: s.pitch, wpm: s.wpm });
  }
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  if (m.type === 'init') {
    const base = String(m.base);
    Promise.all([
      import(/* @vite-ignore */ `${base}cwnn.mjs`).then((x: { default: (o: object) => Promise<CwNnModule> }) => x.default({ locateFile: (f: string) => base + f })),
      fetch(base + MODEL).then((r) => {
        if (!r.ok) throw new Error(`the model: HTTP ${r.status}`);
        return r.arrayBuffer();
      }),
    ]).then(
      ([m2, bytes]) => {
        mod = m2;
        model = new Uint8Array(bytes);
        post({ type: 'ready' });
      },
      (err: unknown) => {
        failed = String((err as Error)?.message ?? err);
        post({ type: 'error', message: failed });
      },
    );
  } else if (m.type === 'audio') {
    audio(String(m.key), Number(m.gen), Number(m.rate), m.x as Float32Array);
  } else if (m.type === 'flush') {
    const r = reads.get(String(m.key));
    if (r) settle(String(m.key), r);
  } else if (m.type === 'drop') {
    close(String(m.key));
  }
});

export {};
