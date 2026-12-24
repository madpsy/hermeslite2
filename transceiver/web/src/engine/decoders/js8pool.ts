// The JS8 receiver's worker (js8worker.ts), one for the page: loaded with the first JS8 decoder, then each decoder's
// audio in and what's made of it out, by its key. Decoding takes its time from the same worker as the audio, so audio
// waits while it's busy; a computer too slow for the speeds chosen would fall ever further behind, so past MAX_BEHIND
// what comes is dropped until it has caught up, and that's said (`behind`).

import type { News } from '../js8';

export interface PoolState {
  state: 'idle' | 'loading' | 'ready' | 'error';
  error?: string;
  /** A speed's decoder is being made: some seconds, nothing decoded meanwhile. */
  making: boolean;
}

export interface FromRx {
  dial: number;
  news: News;
}
export interface Me {
  call: string;
  grid: string;
}

/** Audio waiting for the worker past this, samples at 12 kHz: no more until it's down to CAUGHT_UP. */
export const MAX_BEHIND = 20 * 12000;
export const CAUGHT_UP = 2 * 12000;

interface Rx {
  set: number;
  me: Me;
  fn: (m: FromRx) => void;
  /** Samples sent and not yet taken. */
  waiting: number;
  behind: boolean;
}

let worker: Worker | null = null;
let state: PoolState = { state: 'idle', making: false };
const watchers = new Set<() => void>();
const rxs = new Map<string, Rx>();

export const poolState = (): PoolState => state;
/** Whether a decoder's audio is being dropped, the computer too slow for it. */
export const behind = (key: string): boolean => rxs.get(key)?.behind ?? false;

export function onPoolState(fn: () => void): () => void {
  watchers.add(fn);
  return () => watchers.delete(fn);
}

function setState(s: Partial<PoolState>): void {
  if (state.state === 'error') return;
  state = { ...state, ...s };
  for (const f of watchers) f();
}

function make(): Worker {
  const w = new Worker(new URL('./js8worker.ts', import.meta.url), { type: 'module', name: 'js8-receiver' });
  setState({ state: 'loading' });
  w.addEventListener('message', (e: MessageEvent) => {
    const m = e.data as { type: string; key?: string; message?: string; on?: boolean; n?: number; dial?: number; news?: News };
    const r = m.key === undefined ? undefined : rxs.get(m.key);
    if (m.type === 'ready') {
      setState({ state: 'ready' });
      for (const [key, x] of rxs) w.postMessage({ type: 'open', key, set: x.set, me: x.me });
    } else if (m.type === 'error') setState({ state: 'error', error: m.message, making: false });
    else if (m.type === 'making') setState({ making: !!m.on });
    else if (m.type === 'news') r?.fn({ dial: m.dial!, news: m.news! });
    else if (m.type === 'took' && r) {
      r.waiting = Math.max(0, r.waiting - m.n!);
      if (r.behind && r.waiting <= CAUGHT_UP) {
        r.behind = false;
        setState({});
      }
    }
  });
  w.addEventListener('error', (e) => setState({ state: 'error', error: e.message || 'the JS8 receiver’s worker failed', making: false }));
  w.postMessage({ type: 'init', base: new URL(`${import.meta.env.BASE_URL}js8/`, location.href).href });
  return w;
}

const say = (m: unknown) => {
  // (until it's ready, `rxs` is what it will be told)
  if (state.state === 'ready') worker!.postMessage(m);
};

/** A decoder by `key`, of the speeds in `set` (bits): what comes of its audio to `fn`. */
export function open(key: string, set: number, me: Me, fn: (m: FromRx) => void): void {
  worker ??= make();
  rxs.set(key, { set, me, fn, waiting: 0, behind: false });
  say({ type: 'open', key, set, me });
}

export function listen(key: string, set: number): void {
  const r = rxs.get(key);
  if (!r || r.set === set) return;
  r.set = set;
  say({ type: 'listen', key, set });
}

/** This station's callsign and grid: what's addressed to it goes by them. */
export function station(key: string, me: Me): void {
  const r = rxs.get(key);
  if (!r || (r.me.call === me.call && r.me.grid === me.grid)) return;
  r.me = me;
  say({ type: 'me', key, me });
}

/** 12 kHz audio, its first sample at `utc` (ms), the receiver on `dial` Hz. */
export function audio(key: string, utc: number, dial: number, x: Float32Array): void {
  const r = rxs.get(key);
  if (!r || state.state !== 'ready' || !x.length || r.behind) return;
  if (r.waiting > MAX_BEHIND) {
    r.behind = true;
    setState({});
    return;
  }
  r.waiting += x.length;
  const copy = x.slice();
  worker!.postMessage({ type: 'audio', key, utc, dial, x: copy }, [copy.buffer]);
}

export function close(key: string): void {
  rxs.delete(key);
  say({ type: 'close', key });
}
