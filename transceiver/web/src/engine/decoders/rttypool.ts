// The RTTY receiver's worker (rttyworker.ts), one for the page: loaded with the first RTTY decoder (its WebAssembly,
// about 100 kB, from public/rtty/, carried by the build), then each decoder's audio in, what it read out by its key.

import type { RttyOpts } from './spec';

export type PoolState = { state: 'idle' } | { state: 'loading' } | { state: 'ready' } | { state: 'error'; error?: string };

export type FromRx =
  | { type: 'text'; key: string; gen: number; text: string; sure: string }
  | { type: 'lock'; key: string; gen: number; locked: boolean; reverse: boolean }
  | { type: 'status'; key: string; gen: number; state: number; hiHz: number; snrDb: number; reverse: boolean; quality: number; afcHz: number }
  | { type: 'found'; key: string; req: number; hz: number };

let worker: Worker | null = null;
let state: PoolState = { state: 'idle' };
const watchers = new Set<() => void>();
const readers = new Map<string, (m: FromRx) => void>();
/** Opened before the module was in: sent once it is. */
const pending = new Map<string, { rate: number; opts: RttyOpts }>();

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

function make(): Worker {
  const w = new Worker(new URL('./rttyworker.ts', import.meta.url), { type: 'module', name: 'rtty-receiver' });
  setState({ state: 'loading' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; key?: string; message?: string };
    if (m.type === 'ready') {
      for (const [key, p] of pending) w.postMessage({ type: 'open', key, rate: p.rate, opts: p.opts });
      pending.clear();
      setState({ state: 'ready' });
    } else if (m.type === 'error') setState({ state: 'error', error: m.message });
    else if (m.key !== undefined) readers.get(m.key)?.(m as FromRx);
  });
  w.addEventListener('error', (e) => setState({ state: 'error', error: e.message || 'the RTTY receiver’s worker failed' }));
  w.postMessage({ type: 'init', base: new URL(`${import.meta.env.BASE_URL}rtty/`, location.href).href });
  return w;
}

/** A receiver by `key` (mono audio at `rate`): what it reads to `fn`. */
export function open(key: string, rate: number, opts: RttyOpts, fn: (m: FromRx) => void): void {
  worker ??= make();
  readers.set(key, fn);
  if (state.state === 'ready') worker.postMessage({ type: 'open', key, rate, opts });
  else pending.set(key, { rate, opts });
}

export function set(key: string, opts: RttyOpts): void {
  const p = pending.get(key);
  if (p) p.opts = opts;
  else worker?.postMessage({ type: 'set', key, opts });
}

export function audio(key: string, gen: number, x: Float32Array): void {
  if (!worker || state.state !== 'ready') return;
  const copy = x.slice();
  worker.postMessage({ type: 'audio', key, gen, x: copy }, [copy.buffer]);
}

let reqs = 0;
/** The higher tone of an RTTY pair within `range` Hz of `near` (from what it has heard): null, none. */
export function find(key: string, near: number, range: number): Promise<number | null> {
  if (!worker || state.state !== 'ready') return Promise.resolve(null);
  const req = ++reqs;
  const w = worker;
  return new Promise((resolve) => {
    const done = (hz: number | null) => {
      w.removeEventListener('message', on);
      resolve(hz);
    };
    const on = (e: MessageEvent) => {
      const m = e.data as FromRx;
      if (m.type === 'found' && m.key === key && m.req === req) done(Number.isFinite(m.hz) ? m.hz : null);
    };
    w.addEventListener('message', on);
    w.postMessage({ type: 'find', key, near, range, req });
    setTimeout(() => done(null), 2000);
  });
}

export function close(key: string): void {
  readers.delete(key);
  pending.delete(key);
  worker?.postMessage({ type: 'drop', key });
}
