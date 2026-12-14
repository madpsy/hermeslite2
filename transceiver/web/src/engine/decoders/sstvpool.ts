// The SSTV receiver's worker (sstvworker.ts), one for the page: loaded with the first SSTV decoder (its WebAssembly,
// about 160 kB, from public/sstv/, carried by the build), then each decoder's audio in, what it received out by its key.

export type PoolState = { state: 'idle' } | { state: 'loading' } | { state: 'ready' } | { state: 'error'; error?: string };

/** A mode, as the receiver knows it (and the server's encoder sends it): its id, name, size and length. */
export interface SstvModeInfo {
  id: string;
  name: string;
  w: number;
  h: number;
  secs: number;
  narrow: boolean;
  bw: boolean;
}

/** A picture kept, as the receiver tells it. */
export interface PicInfo {
  seq: number;
  mode: string;
  name: string;
  partial: boolean;
  w: number;
  h: number;
  vis: number;
  lines: number;
  total: number;
  syncs: number;
  offset: number | null;
  ppm: number | null;
  snr: number | null;
  /** The sample (of this receiver's audio since it started afresh) where it started. */
  start: number;
  meta: string;
}

export type FromRx =
  | { type: 'msg'; key: string; text: string }
  | { type: 'pic'; key: string; pic: PicInfo; px: Uint8Array }
  | { type: 'call'; key: string; call: string; seq: number | null }
  | { type: 'status'; key: string; s: number[]; live?: Uint8ClampedArray };

let worker: Worker | null = null;
let state: PoolState = { state: 'idle' };
let modes: SstvModeInfo[] = [];
const watchers = new Set<() => void>();
const readers = new Map<string, (m: FromRx) => void>();
/** Opened before the module was in: sent once it is (with its settings). */
const pending = new Map<string, { rate: number; set?: { force: number; nr: boolean } }>();

export function poolState(): PoolState {
  return state;
}

/** The modes (empty until the module is in). */
export function modeList(): SstvModeInfo[] {
  return modes;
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
  const w = new Worker(new URL('./sstvworker.ts', import.meta.url), { type: 'module', name: 'sstv-receiver' });
  setState({ state: 'loading' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; key?: string; message?: string; modes?: SstvModeInfo[] };
    if (m.type === 'ready') {
      modes = m.modes ?? [];
      for (const [key, p] of pending) {
        w.postMessage({ type: 'open', key, rate: p.rate });
        if (p.set) w.postMessage({ type: 'set', key, ...p.set });
      }
      pending.clear();
      setState({ state: 'ready' });
    } else if (m.type === 'error') setState({ state: 'error', error: m.message });
    else if (m.key !== undefined) readers.get(m.key)?.(m as FromRx);
  });
  w.addEventListener('error', (e) => setState({ state: 'error', error: e.message || 'the SSTV receiver’s worker failed' }));
  w.postMessage({ type: 'init', base: new URL(`${import.meta.env.BASE_URL}sstv/`, location.href).href });
  return w;
}

/** A receiver by `key` (mono audio at `rate`): what it receives to `fn`. */
export function open(key: string, rate: number, fn: (m: FromRx) => void): void {
  worker ??= make();
  readers.set(key, fn);
  if (state.state === 'ready') worker.postMessage({ type: 'open', key, rate });
  else pending.set(key, { rate });
}

/** Its settings: a mode forced (its index in the list; -1 by the header) and speck removal. */
export function set(key: string, force: number, nr: boolean): void {
  const p = pending.get(key);
  if (p) p.set = { force, nr };
  else worker?.postMessage({ type: 'set', key, force, nr });
}

export function audio(key: string, gen: number, x: Float32Array): void {
  if (!worker || state.state !== 'ready') return;
  const copy = x.slice();
  worker.postMessage({ type: 'audio', key, gen, x: copy }, [copy.buffer]);
}

export function mute(key: string, on: boolean): void {
  if (state.state === 'ready') worker?.postMessage({ type: 'mute', key, on });
}

export function stop(key: string): void {
  if (state.state === 'ready') worker?.postMessage({ type: 'stop', key });
}

export function close(key: string): void {
  readers.delete(key);
  pending.delete(key);
  worker?.postMessage({ type: 'drop', key });
}
