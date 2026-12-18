// The JTTY receiver's worker (jttyworker.ts), one for the page: loaded with the first JTTY decoder (WSJT-X's receiver
// as WebAssembly, from public/jtty/), then each decoder's audio in, its messages' updates out by its key.

export type PoolState = { state: 'idle' } | { state: 'loading' } | { state: 'ready' } | { state: 'error'; error?: string };

export interface JttyUpdate {
  /** The message's, the same in each of its updates (within a reception). */
  id: number;
  /** Its latest frame's tone 0, Hz in the audio. */
  freq: number;
  /** Its first and latest frame's sync, seconds from the reception's first sample. */
  start: number;
  latest: number;
  /** Its first frame's SNR, dB in 2500 Hz. */
  snr: number;
  /** growing; complete (its last frame came); expired (none for a while); ended (the reception ended first). */
  state: 'growing' | 'complete' | 'expired' | 'ended';
  /** As WSJT-X shows it, filler and all (missed frames " ... "). */
  text: string;
}

export interface FromRx {
  type: 'updates';
  key: string;
  gen: number;
  list: JttyUpdate[];
}

let worker: Worker | null = null;
let state: PoolState = { state: 'idle' };
const watchers = new Set<() => void>();
const readers = new Map<string, (m: FromRx) => void>();
const pending = new Set<string>();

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
  const w = new Worker(new URL('./jttyworker.ts', import.meta.url), { type: 'module', name: 'jtty-receiver' });
  setState({ state: 'loading' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; key?: string; message?: string };
    if (m.type === 'ready') {
      for (const key of pending) w.postMessage({ type: 'open', key });
      pending.clear();
      setState({ state: 'ready' });
    } else if (m.type === 'error') setState({ state: 'error', error: m.message });
    else if (m.key !== undefined) readers.get(m.key)?.(m as FromRx);
  });
  w.addEventListener('error', (e) => setState({ state: 'error', error: e.message || 'the JTTY receiver’s worker failed' }));
  w.postMessage({ type: 'init', base: new URL(`${import.meta.env.BASE_URL}jtty/`, location.href).href });
  return w;
}

/** A decoder by `key`: its messages' updates to `fn`. */
export function open(key: string, fn: (m: FromRx) => void): void {
  worker ??= make();
  readers.set(key, fn);
  if (state.state === 'ready') worker.postMessage({ type: 'open', key });
  else pending.add(key);
}

/** 12 kHz audio; a new `gen` ends the reception and starts another, listening keenest at `f0` ± `ftol`. */
export function audio(key: string, gen: number, f0: number, ftol: number, x: Float32Array): void {
  if (!worker || state.state !== 'ready') return;
  const copy = x.slice();
  worker.postMessage({ type: 'audio', key, gen, f0, ftol, x: copy }, [copy.buffer]);
}

export function close(key: string): void {
  readers.delete(key);
  pending.delete(key);
  worker?.postMessage({ type: 'drop', key });
}
