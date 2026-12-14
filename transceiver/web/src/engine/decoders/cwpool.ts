// The CW reader's worker (cwworker.ts), one for the page: loaded with the first CW decoder (the reader's 140 kB and
// its 15 MB model, from public/cwnn/, carried by the build), then each decoder's audio in, its text and signal out by
// its key.

export type PoolState = { state: 'idle' } | { state: 'loading' } | { state: 'ready' } | { state: 'error'; error?: string };

export type FromReader =
  | { type: 'text'; key: string; gen: number; settled: string; sure: string; pending: string; pendingSure: string }
  | { type: 'signal'; key: string; gen: number; pitch: number; wpm: number }
  | { type: 'failed'; key: string; gen: number; message: string };

let worker: Worker | null = null;
let state: PoolState = { state: 'idle' };
const watchers = new Set<() => void>();
const readers = new Map<string, (m: FromReader) => void>();

export function poolState(): PoolState {
  return state;
}

export function onPoolState(fn: () => void): () => void {
  watchers.add(fn);
  return () => watchers.delete(fn);
}

function setState(s: PoolState): void {
  if (state.state === 'error' && s.state !== 'error') return;
  state = s;
  for (const f of watchers) f();
}

/** Where cwnn.mjs, cwnn.wasm and the model are served. */
function base(): string {
  return new URL(`${import.meta.env.BASE_URL}cwnn/`, location.href).href;
}

function make(): Worker {
  const w = new Worker(new URL('./cwworker.ts', import.meta.url), { type: 'module', name: 'cw-reader' });
  setState({ state: 'loading' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; key?: string; message?: string };
    if (m.type === 'ready') setState({ state: 'ready' });
    else if (m.type === 'error') setState({ state: 'error', error: m.message });
    else if (m.key !== undefined) readers.get(m.key)?.(m as FromReader);
  });
  w.addEventListener('error', (e) => setState({ state: 'error', error: e.message || 'the CW reader’s worker failed' }));
  w.postMessage({ type: 'init', base: base() });
  return w;
}

/** A reader by `key`: its text and signal to `fn`. */
export function open(key: string, fn: (m: FromReader) => void): void {
  worker ??= make();
  readers.set(key, fn);
}

/** Mono samples (−1..1) at `rate`, read as `gen` (a new gen: a new line, read afresh). */
export function audio(key: string, gen: number, rate: number, x: Float32Array): void {
  if (!worker || state.state !== 'ready') return;
  const copy = x.slice();
  worker.postMessage({ type: 'audio', key, gen, rate, x: copy }, [copy.buffer]);
}

/** Settle what's being read now (a stop). */
export function flush(key: string): void {
  worker?.postMessage({ type: 'flush', key });
}

export function close(key: string): void {
  readers.delete(key);
  worker?.postMessage({ type: 'drop', key });
}
