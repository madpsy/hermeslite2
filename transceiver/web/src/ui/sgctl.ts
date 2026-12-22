// The spectrogram's link to the server: the viewer showing it says what it wants (a frequency span at its width, the
// seconds in view at its height, a statistic), and this asks for that much and no more: one screen when the
// frequency geometry changes, finer seconds when a zoom in time needs them, then the new rows as they come (live, at
// the same columns). Rings already filled are kept for the last few geometries, so zooming back out needs only the
// screen's catching up. One viewer is served at a time: of those showing (the docked preview, its zoom dialog, the
// panel floating or in a window of its own), the one that began showing last (the dialog over the preview), then the
// one before it once that one stops; none showing: no live rows.

import { useStore } from '../store';
import * as S from '../engine/spectrogram';
import type { SpectrogramImage, SpectrogramState } from '../wire/gen/control_pb';

/** What the viewer showing wants. */
export interface Want {
  f0: number;
  f1: number;
  /** Columns (CSS px across the map). */
  width: number;
  /** Rows (CSS px down the map) and the seconds in view. */
  height: number;
  t0: number;
  t1: number;
  stat: number;
}

/** Rings kept (the newest geometries). */
const KEEP = 3;
/** How long a want waits before it's asked for (a wheel's run of zooms asks once). */
const SETTLE_MS = 120;

const keyOf = (w: Pick<Want, 'f0' | 'f1' | 'width' | 'stat'>) => `${Math.round(w.f0)}:${Math.round(w.f1)}:${w.width}:${w.stat}`;

let state: S.State | null = null;
/** The viewers showing, by id, in the order they began showing (a want's change keeps a viewer's place). */
const viewers = new Map<number, Want>();
/** The viewer served: the last to begin showing. */
function served(): { id: number; want: Want } | null {
  let v: { id: number; want: Want } | null = null;
  for (const [id, want] of viewers) v = { id, want };
  return v;
}
/** Rings by their request's key, newest last. */
const rings = new Map<string, S.Ring>();
let activeKey = '';
/** The key live rows were last asked for ('' none). */
let liveKey = '';
let seq = 0;
const asked = new Map<number, string>();
let timer: ReturnType<typeof setTimeout> | null = null;
/** Images decoded in the order they came. */
let decoding: Promise<void> = Promise.resolve();
const listeners = new Set<() => void>();

function send(m: unknown): void {
  useStore.getState().send(m as never);
}

function changed(): void {
  for (const f of listeners) f();
}

/** Called on anything new: a row, a clear, a ring switched. */
export function onChange(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

export function getState(): S.State | null {
  return state;
}

/** The ring for what the viewer wants now; until it has come, the one used last (drawn stretched meanwhile). */
export function ring(): S.Ring | null {
  return rings.get(activeKey) ?? [...rings.values()].pop() ?? null;
}

function liveOff(): void {
  if (liveKey && useStore.getState().bound !== null) send({ case: 'spectrogramLive', value: { on: false } });
  liveKey = '';
}

function ask(w: Want): void {
  const k = keyOf(w);
  const n = ++seq;
  asked.set(n, k);
  send({
    case: 'spectrogramGet',
    value: { seq: n, t0: BigInt(Math.floor(w.t0)), t1: BigInt(Math.ceil(w.t1)), f0Hz: w.f0, f1Hz: w.f1, width: w.width, height: Math.max(1, Math.round(w.height)), stat: w.stat, fmean: false },
  });
}

function askLive(w: Want, r: S.Ring): void {
  const k = keyOf(w);
  if (liveKey === k) return;
  liveKey = k;
  send({ case: 'spectrogramLive', value: { on: true, f0Hz: w.f0, f1Hz: w.f1, width: w.width, stat: w.stat, fmean: false, after: BigInt(r.covered ?? r.newest ?? 0) } });
}

/** What the viewer wants now, asked for once it settles. */
function settle(): void {
  if (timer) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = null;
    const w = served()?.want;
    if (!w || useStore.getState().bound === null) return;
    const k = keyOf(w);
    const r = rings.get(k);
    if (k !== activeKey || !r) {
      activeKey = k;
      // (a ring kept for this geometry: shown at once, the screen caught up)
      ask(w);
      changed();
      return;
    }
    // (live rows again for a viewer back on a ring already filled)
    askLive(w, r);
    // Seconds coarser than the screen's rows: the finer ones for what's in view.
    const need = Math.max(1, Math.ceil((w.t1 - w.t0) / Math.max(1, w.height)));
    if (r.coarsest(Math.floor(w.t0), Math.ceil(w.t1)) > need) ask(w);
  }, SETTLE_MS);
}

/** A viewer shows the spectrogram and wants this (each change of its view, size or statistic). */
export function show(id: number, want: Want): void {
  viewers.set(id, want);
  if (served()?.id === id) settle();
}

/** A viewer no longer shows it: the one that began showing before it is served again, if any. */
export function hide(id: number): void {
  const was = served()?.id;
  if (!viewers.delete(id) || was !== id) return;
  if (timer) clearTimeout(timer);
  if (viewers.size) settle();
  else liveOff();
}

/** Empty the radio's hour (the server tells every page). */
export function clear(): void {
  send({ case: 'spectrogramClear', value: {} });
}

function stateOf(s: SpectrogramState | undefined): S.State {
  return { kept: !!s?.kept, generation: Number(s?.generation ?? 0n), oldest: Number(s?.oldest ?? 0n), newest: Number(s?.newest ?? 0n) };
}

function reset(): void {
  rings.clear();
  activeKey = '';
  liveKey = '';
  asked.clear();
}

/** The radio's state: a clear (a new generation) empties every ring and asks again. */
export function onState(s: SpectrogramState): void {
  const st = stateOf(s);
  const gen = state?.generation;
  state = st;
  if (gen !== undefined && gen !== st.generation) {
    reset();
    if (viewers.size) settle();
  }
  changed();
}

async function decode(p: SpectrogramImage): Promise<S.Img> {
  const geo: S.Geo = { firstBin: p.firstBin, bpc: p.binsPerCol, cols: p.cols, binHz: p.binHz, stat: p.stat, dbMin: p.dbMin, dbStep: p.dbStep };
  const data = p.cols && p.rows ? S.undelta(await S.inflate(p.data), p.cols) : new Uint8Array(0);
  return {
    seq: p.seq,
    live: p.live,
    state: stateOf(p.state),
    t0: Number(p.t0),
    spr: p.secsPerRow,
    rows: p.rows,
    geo,
    data,
    counts: p.counts,
    flags: p.flags,
  };
}

function put(img: S.Img): void {
  if (state && img.state.generation !== state.generation) {
    // (from before a clear the page hasn't heard of yet: its state first)
    onState({ kept: true, generation: BigInt(img.state.generation), oldest: BigInt(img.state.oldest), newest: BigInt(img.state.newest) } as SpectrogramState);
  }
  state = img.state;
  if (!img.geo.cols || img.data.length !== img.rows * img.geo.cols) return;
  let k: string | undefined;
  if (img.live) k = liveKey;
  else {
    k = asked.get(img.seq);
    asked.delete(img.seq);
  }
  if (!k) return;
  let r = rings.get(k);
  if (!r || !S.sameGeo(r.geo, img.geo)) {
    r = new S.Ring(img.geo);
    r.generation = img.state.generation;
  }
  // (newest last: the least recently used let go of past KEEP)
  rings.delete(k);
  rings.set(k, r);
  while (rings.size > KEEP) rings.delete(rings.keys().next().value!);
  r.put(img);
  const v = served();
  if (!img.live && k === activeKey && v && keyOf(v.want) === k) askLive(v.want, r);
  changed();
}

/** A view's rows, or new rows (live): decoded in the order they came. */
export function onImage(p: SpectrogramImage): void {
  decoding = decoding.then(
    () => decode(p).then(put),
    () => decode(p).then(put),
  );
  decoding.catch(() => {});
}

// A radio taken, changed or let go: nothing kept is that radio's.
useStore.subscribe((s, p) => {
  if (s.bound === p.bound) return;
  reset();
  state = null;
  changed();
  if (s.bound !== null && viewers.size) settle();
});
