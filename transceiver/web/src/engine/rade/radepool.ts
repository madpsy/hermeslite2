// The RADE receivers' worker (radeworker.ts), one for the page: started with the first receiver in RADE, each
// version's WebAssembly (V1's about 6 MB, V2's about 9 MB, from public/rade/, carried by the build) loaded with the
// first receiver of that version, then each receiver's audio in, what it decoded out by its key.

import type { RadeVersion } from './radewasm';

export type { RadeVersion };

export type PoolState = { state: 'idle' } | { state: 'loading' } | { state: 'ready' } | { state: 'error'; error?: string };

export type FromRx =
  | { type: 'speech'; key: string; x: Float32Array }
  | { type: 'status'; key: string; sync: boolean; snr: number; offset: number; mistune: number; ppm: number }
  | { type: 'call'; key: string; call: string; snr: number; offset: number };

let worker: Worker | null = null;
const states = new Map<RadeVersion, PoolState>();
const watchers = new Set<() => void>();
const readers = new Map<string, (m: FromRx) => void>();
/** Each receiver's version (its audio waits for that module). */
const versions = new Map<string, RadeVersion>();

/** A version's module: idle (not asked for yet), loading, ready, or failed. */
export function poolState(v: RadeVersion = 1): PoolState {
  return states.get(v) ?? { state: 'idle' };
}

export function onPoolState(fn: () => void): () => void {
  watchers.add(fn);
  return () => watchers.delete(fn);
}

function setState(v: RadeVersion, s: PoolState): void {
  if (poolState(v).state === 'error' && s.state !== 'error') return;
  states.set(v, s);
  for (const f of [...watchers]) f();
}

function make(): Worker {
  const w = new Worker(new URL('./radeworker.ts', import.meta.url), { type: 'module', name: 'rade-receiver' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; key?: string; message?: string; version?: RadeVersion };
    const v: RadeVersion = m.version === 2 ? 2 : 1;
    if (m.type === 'ready') setState(v, { state: 'ready' });
    else if (m.type === 'error') setState(v, { state: 'error', error: m.message });
    else if (m.key !== undefined) readers.get(m.key)?.(m as FromRx);
  });
  w.addEventListener('error', (e) => {
    const error = e.message || 'the RADE receiver’s worker failed';
    for (const v of [1, 2] as const) setState(v, { state: 'error', error });
  });
  w.postMessage({ type: 'init', base: new URL(`${import.meta.env.BASE_URL}rade/`, location.href).href });
  return w;
}

/** A receiver of `version` by `key`: what it decodes to `fn`. `bwe`: the bandwidth extension. (The worker keeps what
 * comes before its module is in.) Opened again with another version, it starts afresh with that one. */
export function open(key: string, bwe: boolean, fn: (m: FromRx) => void, version: RadeVersion = 1): void {
  worker ??= make();
  readers.set(key, fn);
  versions.set(key, version);
  if (poolState(version).state === 'idle') setState(version, { state: 'loading' });
  worker.postMessage({ type: 'open', key, bwe, version });
}

export function setBwe(key: string, on: boolean): void {
  worker?.postMessage({ type: 'bwe', key, on });
}

/** 8 kHz samples (copied: the caller's are its own). Dropped until the receiver's module is in. */
export function audio(key: string, gen: number, x: Float32Array): void {
  if (!worker || poolState(versions.get(key) ?? 1).state !== 'ready' || !x.length) return;
  const copy = x.slice();
  worker.postMessage({ type: 'audio', key, gen, x: copy }, [copy.buffer]);
}

export function close(key: string): void {
  readers.delete(key);
  versions.delete(key);
  worker?.postMessage({ type: 'drop', key });
}
