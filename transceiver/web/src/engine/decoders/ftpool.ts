// The FT decoders' workers (ftworker.ts): min(4, cores / 2) of them, made as needed. An instance stays on one worker
// (its decoder's state is there); jobs wait here, one in flight per worker, and a period still waiting when a newer
// one of the same instance comes is dropped (the instance is behind: decoding it late would only make it later).

export interface FtRaw {
  snr: number;
  dt: number;
  freq: number;
  message: string;
  lowConfidence: boolean;
  ap: number;
}

export interface FtJob {
  mode: string;
  dial: number;
  utc: number;
  samples: Float32Array;
  opts: object;
}

export class Behind extends Error {}

interface Pending {
  key: string;
  job: FtJob;
  resolve: (r: { decodes: FtRaw[]; ms: number }) => void;
  reject: (e: Error) => void;
}

interface W {
  w: Worker;
  keys: Set<string>;
  queue: Pending[];
  busy: Pending | null;
}

export type PoolState = { state: 'idle' | 'loading' | 'ready' | 'error'; error?: string };

const workers: W[] = [];
let state: PoolState = { state: 'idle' };
const watchers = new Set<() => void>();
let jobs = 0;
const waiting = new Map<number, Pending>();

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

function size(): number {
  const n = typeof navigator !== 'undefined' ? navigator.hardwareConcurrency || 2 : 2;
  return Math.min(4, Math.max(1, Math.floor(n / 2)));
}

/** Where ft.mjs and ft.wasm are served. */
function base(): string {
  return new URL(`${import.meta.env.BASE_URL}ft/`, location.href).href;
}

function make(): W {
  const w = new Worker(new URL('./ftworker.ts', import.meta.url), { type: 'module', name: 'ft-decoder' });
  const me: W = { w, keys: new Set(), queue: [], busy: null };
  if (state.state === 'idle') setState({ state: 'loading' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; job?: number; message?: string; decodes?: FtRaw[]; ms?: number };
    if (m.type === 'ready') setState({ state: 'ready' });
    else if (m.type === 'error') setState({ state: 'error', error: m.message });
    else if (m.type === 'result' || m.type === 'failed') {
      const p = waiting.get(m.job!);
      waiting.delete(m.job!);
      me.busy = null;
      if (p) {
        if (m.type === 'result') p.resolve({ decodes: m.decodes ?? [], ms: m.ms ?? 0 });
        else p.reject(new Error(m.message));
      }
      next(me);
    }
  });
  w.addEventListener('error', (e) => setState({ state: 'error', error: e.message || 'the decoder worker failed' }));
  w.postMessage({ type: 'init', base: base() });
  workers.push(me);
  return me;
}

function home(key: string): W {
  const have = workers.find((w) => w.keys.has(key));
  if (have) return have;
  const w = workers.length < size() ? make() : workers.reduce((a, b) => (b.keys.size < a.keys.size ? b : a));
  w.keys.add(key);
  return w;
}

function next(w: W): void {
  if (w.busy || !w.queue.length) return;
  const p = w.queue.shift()!;
  w.busy = p;
  const id = ++jobs;
  waiting.set(id, p);
  w.w.postMessage({ type: 'decode', job: id, key: p.key, ...p.job }, [p.job.samples.buffer]);
}

/** One period of instance `key`, decoded. Rejects with Behind when a newer period of it overtook this one. */
export function decode(key: string, job: FtJob): Promise<{ decodes: FtRaw[]; ms: number }> {
  if (state.state === 'error') return Promise.reject(new Error(state.error));
  const w = home(key);
  return new Promise((resolve, reject) => {
    const i = w.queue.findIndex((p) => p.key === key);
    if (i >= 0) {
      w.queue[i]!.reject(new Behind('behind'));
      w.queue.splice(i, 1);
    }
    w.queue.push({ key, job, resolve, reject });
    next(w);
  });
}

/** Instance `key` is gone: its decoder freed, its waiting periods dropped. */
export function drop(key: string): void {
  for (const w of workers) {
    if (!w.keys.delete(key)) continue;
    w.queue = w.queue.filter((p) => p.key !== key);
    w.w.postMessage({ type: 'drop', key });
  }
}
