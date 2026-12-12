// The WSPR decoder's worker (wsprworker.ts): one, made on first use (a period takes well under a second, and comes
// every two minutes). Jobs wait here, one in flight; a period still waiting when a newer one of the same instance
// comes is dropped (decoding it late would only make it later).

export interface WsprRaw {
  snr: number;
  /** s, from the signal's nominal start (1 s into the period). */
  dt: number;
  /** MHz: the dial and the audio frequency. */
  freq: number;
  /** Hz over the transmission. */
  drift: number;
  message: string;
  callsign: string;
  /** Empty for a type 2 message; 6 characters for a type 3. */
  grid: string;
  /** dBm. */
  power: number;
  /** The decode as wsprd writes it to ALL_WSPR.TXT (what the server reports from). */
  allWsprLine: string;
}

export interface WsprJob {
  dial: number;
  /** YYMMDD and HHMM of the period's start (UTC), as wsprd takes them. */
  date: string;
  time: string;
  samples: Float32Array;
  opts: object;
}

export class Behind extends Error {}

interface Pending {
  key: string;
  job: WsprJob;
  resolve: (r: { decodes: WsprRaw[]; ms: number }) => void;
  reject: (e: Error) => void;
}

export type PoolState = { state: 'idle' | 'loading' | 'ready' | 'error'; error?: string };

let worker: Worker | null = null;
let state: PoolState = { state: 'idle' };
const watchers = new Set<() => void>();
let queue: Pending[] = [];
let busy: { id: number; p: Pending } | null = null;
let jobs = 0;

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

/** Where wspr.mjs and wspr.wasm are served. */
function base(): string {
  return new URL(`${import.meta.env.BASE_URL}wspr/`, location.href).href;
}

function make(): Worker {
  const w = new Worker(new URL('./wsprworker.ts', import.meta.url), { type: 'module', name: 'wspr-decoder' });
  setState({ state: 'loading' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; job?: number; message?: string; decodes?: WsprRaw[]; ms?: number };
    if (m.type === 'ready') setState({ state: 'ready' });
    else if (m.type === 'error') setState({ state: 'error', error: m.message });
    else if ((m.type === 'result' || m.type === 'failed') && busy && busy.id === m.job) {
      const p = busy.p;
      busy = null;
      if (m.type === 'result') p.resolve({ decodes: m.decodes ?? [], ms: m.ms ?? 0 });
      else p.reject(new Error(m.message));
      next();
    }
  });
  w.addEventListener('error', (e) => setState({ state: 'error', error: e.message || 'the decoder worker failed' }));
  w.postMessage({ type: 'init', base: base() });
  return w;
}

/** Load the decoder now (an instance's first period is two minutes away; its status shows at once). */
export function warm(): void {
  worker ??= make();
}

function next(): void {
  if (busy || !queue.length) return;
  const p = queue.shift()!;
  const id = ++jobs;
  busy = { id, p };
  worker!.postMessage({ type: 'decode', job: id, key: p.key, ...p.job }, [p.job.samples.buffer]);
}

/** One period of instance `key`, decoded. Rejects with Behind when a newer period of it overtook this one. */
export function decode(key: string, job: WsprJob): Promise<{ decodes: WsprRaw[]; ms: number }> {
  if (state.state === 'error') return Promise.reject(new Error(state.error));
  warm();
  return new Promise((resolve, reject) => {
    const i = queue.findIndex((p) => p.key === key);
    if (i >= 0) {
      queue[i]!.reject(new Behind('behind'));
      queue.splice(i, 1);
    }
    queue.push({ key, job, resolve, reject });
    next();
  });
}

/** Instance `key` is gone: its decoder freed, its waiting periods dropped. */
export function drop(key: string): void {
  queue = queue.filter((p) => p.key !== key);
  worker?.postMessage({ type: 'drop', key });
}
