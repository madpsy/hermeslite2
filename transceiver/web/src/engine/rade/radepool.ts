// The RADE receivers' worker (radeworker.ts), one for the page: loaded with the first receiver in RADE (its
// WebAssembly, about 6 MB, from public/rade/, carried by the build), then each receiver's audio in, what it decoded
// out by its key.

export type PoolState = { state: 'idle' } | { state: 'loading' } | { state: 'ready' } | { state: 'error'; error?: string };

export type FromRx =
  | { type: 'speech'; key: string; x: Float32Array }
  | { type: 'status'; key: string; sync: boolean; snr: number; offset: number }
  | { type: 'call'; key: string; call: string; snr: number; offset: number };

let worker: Worker | null = null;
let state: PoolState = { state: 'idle' };
const watchers = new Set<() => void>();
const readers = new Map<string, (m: FromRx) => void>();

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
  for (const f of [...watchers]) f();
}

function make(): Worker {
  const w = new Worker(new URL('./radeworker.ts', import.meta.url), { type: 'module', name: 'rade-receiver' });
  setState({ state: 'loading' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; key?: string; message?: string };
    if (m.type === 'ready') setState({ state: 'ready' });
    else if (m.type === 'error') setState({ state: 'error', error: m.message });
    else if (m.key !== undefined) readers.get(m.key)?.(m as FromRx);
  });
  w.addEventListener('error', (e) => setState({ state: 'error', error: e.message || 'the RADE receiver’s worker failed' }));
  w.postMessage({ type: 'init', base: new URL(`${import.meta.env.BASE_URL}rade/`, location.href).href });
  return w;
}

/** A receiver by `key`: what it decodes to `fn`. `bwe`: the bandwidth extension. (The worker keeps what comes
 * before its module is in.) */
export function open(key: string, bwe: boolean, fn: (m: FromRx) => void): void {
  worker ??= make();
  readers.set(key, fn);
  worker.postMessage({ type: 'open', key, bwe });
}

export function setBwe(key: string, on: boolean): void {
  worker?.postMessage({ type: 'bwe', key, on });
}

/** 8 kHz samples (copied: the caller's are its own). Dropped until the module is in. */
export function audio(key: string, gen: number, x: Float32Array): void {
  if (!worker || state.state !== 'ready' || !x.length) return;
  const copy = x.slice();
  worker.postMessage({ type: 'audio', key, gen, x: copy }, [copy.buffer]);
}

export function close(key: string): void {
  readers.delete(key);
  worker?.postMessage({ type: 'drop', key });
}
