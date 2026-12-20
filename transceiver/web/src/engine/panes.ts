// Band panes: several views of the band at once, each with its own spectrum, waterfall and DDC. The layout (which
// panes, where each looks) is kept in this browser and comes back next time.

import type { Geometry, Levels } from './panadapter';
import type { PeakMode } from './peakhold';
import * as W3 from './wf3d';
import { KiwiDemod } from '../wire/gen/control_pb';

export type Show = 'both' | 'spectrum' | 'waterfall';

/** How a pane draws: which views, the spectrum's share of the height, and each view's levels. */
export interface Display {
  show: Show;
  split: number; // the spectrum's share of the height when both show, 0.15..0.85
  spec: Levels;
  wf: Levels;
  /** The spectrum's peak-hold trace. */
  peak: PeakMode;
  /** Time marks down the waterfall. */
  times: boolean;
  /** Smooth: each line slides into the waterfall, and the trace eases to it, over the time to the next. */
  smooth: boolean;
  /** The waterfall as a heat map (2D), a perspective surface of recent lines (3D), or both; the 3D view's depth (s of
   * history, front to back) and height (% of its tallest ridge). */
  wfView: W3.WfView;
  wfDepth: number;
  wfHeight: number;
}

export const DEFAULT_DISPLAY: Display = {
  show: 'both',
  split: 0.32,
  spec: { auto: true, lo: -140, hi: -60 },
  wf: { auto: true, lo: -130, hi: -90 },
  peak: 'off',
  times: true,
  smooth: true,
  wfView: '2d',
  wfDepth: W3.DEFAULT_DEPTH_S,
  wfHeight: W3.DEFAULT_HEIGHT,
};

export interface PaneSpec {
  key: number;
  /** The band it was opened for (its label), if any. */
  band?: string;
  center: number;
  span: number;
  display?: Display;
  /** In a window of its own (a receiver's): kept, so a restore opens it again (or, when the browser won't open a
   * window without a click, leaves it in the main window with its pop-out button). */
  out?: boolean;
  /** Where its own window was last (screen pixels): where it opens next time. */
  win?: WinGeom;
  /** The UberSDR receiver whose spectrum it draws (its id), as a selection gave it (placeSelection); absent: the
   * radio's. Kept, so a reload draws the same in each pane. */
  src?: number;
}

export interface WinGeom {
  x: number;
  y: number;
  w: number;
  h: number;
}

export function cleanWin(v: unknown): WinGeom | undefined {
  const g = v as Partial<WinGeom> | undefined;
  if (!g || typeof g !== 'object') return undefined;
  const ok = (n: unknown, lo: number, hi: number) => typeof n === 'number' && Number.isFinite(n) && n >= lo && n <= hi;
  if (!ok(g.x, -20000, 20000) || !ok(g.y, -20000, 20000) || !ok(g.w, 200, 10000) || !ok(g.h, 120, 10000)) return undefined;
  return { x: Math.round(g.x!), y: Math.round(g.y!), w: Math.round(g.w!), h: Math.round(g.h!) };
}

const levels = (v: unknown, d: Levels): Levels => {
  const x = v as Partial<Levels> | undefined;
  if (!x || typeof x.lo !== 'number' || typeof x.hi !== 'number' || !Number.isFinite(x.lo) || !Number.isFinite(x.hi) || x.hi - x.lo < 5) return d;
  return { auto: x.auto !== false, lo: Math.max(-200, x.lo), hi: Math.min(20, x.hi) };
};

const within = (v: unknown, lo: number, hi: number, d: number): number => (typeof v === 'number' && Number.isFinite(v) ? Math.round(Math.min(hi, Math.max(lo, v))) : d);

/** A display from what was saved: anything odd takes the default (one saved before the 3D view: 2D). */
export function cleanDisplay(v: unknown): Display {
  const x = v as Partial<Display> | undefined;
  if (!x) return DEFAULT_DISPLAY;
  return {
    show: x.show === 'spectrum' || x.show === 'waterfall' ? x.show : 'both',
    split: typeof x.split === 'number' && Number.isFinite(x.split) ? Math.min(0.85, Math.max(0.15, x.split)) : DEFAULT_DISPLAY.split,
    spec: levels(x.spec, DEFAULT_DISPLAY.spec),
    wf: levels(x.wf, DEFAULT_DISPLAY.wf),
    peak: x.peak === 'hold' || x.peak === 'decay' ? x.peak : 'off',
    times: x.times !== false,
    smooth: x.smooth !== false,
    wfView: x.wfView === '3d' || x.wfView === 'both' ? x.wfView : '2d',
    wfDepth: within(x.wfDepth, W3.MIN_DEPTH_S, W3.MAX_DEPTH_S, W3.DEFAULT_DEPTH_S),
    wfHeight: within(x.wfHeight, W3.MIN_HEIGHT, W3.MAX_HEIGHT, W3.DEFAULT_HEIGHT),
  };
}

export function setPaneDisplay(l: Layout, key: number, d: Display): Layout {
  return { ...l, panes: l.panes.map((p) => (p.key === key ? { ...p, display: cleanDisplay(d) } : p)) };
}

export interface Layout {
  panes: PaneSpec[];
  focus: number;
}

export const MAX_PANES = 10;
const KEY = 'hl2trx.layout';

export function defaultLayout(): Layout {
  return { panes: [{ key: 1, center: 19.2e6, span: 38.4e6 }], focus: 1 };
}

/** A stored layout made safe, or null when it is not one. */
export function cleanLayout(v: unknown): Layout | null {
  const l = v as Layout | null;
  if (!l || !Array.isArray(l.panes) || l.panes.length === 0 || l.panes.length > MAX_PANES) return null;
  const panes = l.panes
    .filter((p) => p && Number.isInteger(p.key) && p.key > 0 && Number.isFinite(p.center) && Number.isFinite(p.span) && p.span > 0)
    .map((p) => {
      const { out, win, src, ...rest } = p;
      const w = cleanWin(win);
      const s = Number.isInteger(src) && src! > 0 ? src : undefined;
      return { ...rest, ...(p.display ? { display: cleanDisplay(p.display) } : {}), ...(out === true ? { out: true } : {}), ...(w ? { win: w } : {}), ...(s ? { src: s } : {}) };
    });
  if (!panes.length) return null;
  return { panes, focus: panes.some((p) => p.key === l.focus) ? l.focus : panes[0]!.key };
}

export function loadLayout(): Layout {
  try {
    return cleanLayout(JSON.parse(localStorage.getItem(KEY) ?? 'null')) ?? defaultLayout();
  } catch {
    return defaultLayout();
  }
}

export function saveLayout(l: Layout): void {
  localStorage.setItem(KEY, JSON.stringify(l));
}

/** A new pane for a band (or a copy of the focused view), or null when there are already MAX_PANES. */
export function addPane(l: Layout, g: Geometry, band?: string): Layout | null {
  if (l.panes.length >= MAX_PANES) return null;
  const key = Math.max(0, ...l.panes.map((p) => p.key)) + 1;
  return { panes: [...l.panes, { key, band, center: g.center, span: g.span }], focus: key };
}

/** Without a pane (the last one stays). */
export function removePane(l: Layout, key: number): Layout {
  if (l.panes.length <= 1) return l;
  const panes = l.panes.filter((p) => p.key !== key);
  return { panes, focus: l.focus === key ? panes[0]!.key : l.focus };
}

/** A pane into its own window (`out`), or back into the main window; where its window is, if given. */
export function setOut(l: Layout, key: number, out: boolean, win?: WinGeom): Layout {
  return {
    ...l,
    panes: l.panes.map((p) => {
      if (p.key !== key) return p;
      const { out: _o, ...rest } = p;
      void _o;
      return { ...rest, ...(out ? { out: true } : {}), ...((win ?? p.win) ? { win: win ?? p.win } : {}) };
    }),
  };
}

/** The receiver a pane pops out with: the selected one if it's in view, else the one nearest the middle; none if the
 * pane shows none. */
export function paneReceiver(rxs: RxAt[], selected: number | null, view: Geometry): number | null {
  return receiverForClick(rxs, selected, view, view.center);
}

/** A pane's source set (0: the radio's). */
export function setPaneSource(l: Layout, key: number, src: number): Layout {
  return { ...l, panes: l.panes.map((p) => (p.key !== key ? p : src > 0 ? { ...p, src } : (({ src: _, ...rest }) => rest)(p))) };
}

export function setPaneGeometry(l: Layout, key: number, g: Geometry, band?: string | null): Layout {
  return {
    ...l,
    panes: l.panes.map((p) => (p.key === key ? { ...p, center: g.center, span: g.span, band: band === null ? undefined : (band ?? p.band) } : p)),
  };
}

export interface RxAt {
  id: number;
  freq: number;
}

/** Whether a pane's view shows `hz` (Hz). */
export function shows(view: Geometry, hz: number): boolean {
  return Math.abs(hz - view.center) <= view.span / 2;
}

/** The receivers no pane shows (the overview is not a pane: a receiver only it shows has no pane). */
export function unshown(rxs: RxAt[], views: Geometry[]): number[] {
  return rxs.filter((r) => r.freq > 0 && !views.some((v) => shows(v, r.freq))).map((r) => r.id);
}

/** The selected receiver kept in a pane: where the focused pane goes so one shows `hz` (its span kept, `hz` in the
 * middle), or null when a pane already shows it (or there is no pane to move). */
export function bringIntoView(views: [number, Geometry][], focus: number, hz: number): { key: number; g: Geometry } | null {
  if (!(hz > 0) || views.some(([, v]) => shows(v, hz))) return null;
  const f = views.find(([k]) => k === focus) ?? views[0];
  if (!f) return null;
  return { key: f[0], g: { center: hz, span: f[1].span } };
}

/**
 * Which receiver a click in a pane tunes: the selected one if it is in the pane's view, else another receiver in
 * the view (nearest the click), else none (a click there makes a new receiver). A pane's clicks never pull a
 * receiver from another band.
 */
/** Where a pane goes when a receiver it was showing is tuned from `from` to `to` (Hz): null to stay. A step past the
 * edge scrolls it along (the receiver kept `margin` of the span inside it); a jump of more than half the span centres
 * the receiver. A receiver it wasn't showing doesn't move it. */
export function followTune(view: Geometry, from: number, to: number, margin = 0.05): Geometry | null {
  const lo = view.center - view.span / 2;
  const hi = view.center + view.span / 2;
  if (!(from >= lo && from <= hi)) return null;
  const m = view.span * margin;
  if (to >= lo + m && to <= hi - m) return null;
  if (Math.abs(to - from) > view.span / 2) return { center: to, span: view.span };
  const shift = to > hi - m ? to - (hi - m) : to - (lo + m);
  return { center: view.center + shift, span: view.span };
}

/** Whether a pane may go along with a receiver as it's tuned: the focused one and the receiver's own window (`own`)
 * always. Any other: not by a band button (`band`: that's for the focused pane), nor when it shows another receiver
 * too (`others`) and the focused pane has this one (`focusHas`): it stays with the other. */
export function goesAlong(p: { focused: boolean; own: boolean; others: boolean }, band: boolean, focusHas: boolean): boolean {
  if (p.focused || p.own) return true;
  return !band && !(p.others && focusHas);
}

export function receiverForClick(rxs: RxAt[], selected: number | null, view: Geometry, hz: number): number | null {
  const lo = view.center - view.span / 2;
  const hi = view.center + view.span / 2;
  const inside = rxs.filter((r) => r.freq >= lo && r.freq <= hi);
  if (selected !== null && inside.some((r) => r.id === selected)) return selected;
  if (!inside.length) return null;
  return inside.reduce((a, b) => (Math.abs(b.freq - hz) < Math.abs(a.freq - hz) ? b : a)).id;
}

/**
 * Whose spectrum a receiver is drawn on: 0 for the radio's, its own id when it's on an UberSDR instance (each of
 * those has a spectrum of its own). A pane draws one source, and only that source's receivers are its own: their
 * markers, its Decode buttons, its clicks.
 */
export function rxSource(id: number, remote: boolean): number {
  return remote ? id : 0;
}

/** A receiver as far as where it listens: the radio, an UberSDR instance, a KiwiSDR (Offload) box, another of the
 * station's HL2s beside the radio, or an SDR on the server's USB. */
export interface RxWhere {
  ubersdr?: unknown;
  kiwi?: { boxId: number; label: string; address?: string; demod?: KiwiDemod };
  radioRx?: { radioId: number; name: string };
  usbRx?: { key: string; label: string };
}

export type RxKind = 'radio' | 'ubersdr' | 'kiwi' | 'hl2' | 'usb';

export function kindOf(r: RxWhere | undefined): RxKind {
  return r?.radioRx ? 'hl2' : r?.usbRx ? 'usb' : r?.kiwi ? 'kiwi' : r?.ubersdr ? 'ubersdr' : 'radio';
}

/** On a KiwiSDR (Offload) box that demodulates it itself: a listener on its web server (kweb), not raw I/Q. */
export const boxDemod = (r: RxWhere | undefined): boolean => r?.kiwi?.demod === KiwiDemod.BOX;

/** The receiver's audio comes demodulated (an UberSDR instance's, or a box's demodulating it itself): the controls
 * that act ahead of the demodulator (notches, ANF, binaural, the adaptive filter, the AGC's level) are left out or
 * greyed, and what that demodulator has besides is in rxcaps.ts. Not a KiwiSDR (Offload) receiver taking raw I/Q:
 * that comes through this server's receiver chain, so every control works; nor one on another HL2 (it runs there as
 * on the radio). */
export const demodulatedElsewhere = (r: RxWhere | undefined): boolean => !!r?.ubersdr || boxDemod(r);

/** Not the radio's: it needs no radio, and stays while the connection does (an UberSDR instance's, a box's, a USB
 * SDR's). (One on another HL2 needs the radio: it's held beside it, and goes with it.) */
export const offRadio = (r: RxWhere | undefined): boolean => !!r && (!!r.ubersdr || !!r.kiwi || !!r.usbRx);

/** Drawn on a spectrum other than the radio's: an UberSDR instance's, a box's, a USB SDR's, or another HL2's. */
export const ownSource = (r: RxWhere | undefined): boolean => offRadio(r) || !!r?.radioRx;

const boxOf = (k: { boxId: number; label: string; address?: string }) => (k.boxId ? `#${k.boxId}` : `@${k.address || k.label}`);

/** What the receivers sharing one spectrum have in common (null: its own, or the radio's): a box, another HL2, a
 * USB SDR. */
export function groupOf(r: RxWhere | undefined): string | null {
  if (r?.radioRx) return `r${r.radioRx.radioId}`;
  if (r?.usbRx) return `u${r.usbRx.key}`;
  if (r?.kiwi) return boxOf(r.kiwi);
  return null;
}

/**
 * rxSource for every kind: 0 for the radio's; an UberSDR receiver's own id; for a receiver on a KiwiSDR (Offload)
 * box, another HL2 or a USB SDR, the first (lowest id) of this page's receivers on that box, radio or device, so the
 * receivers on one are one pane's own, as the radio's are.
 */
export function sourceOf(id: number, receivers: Record<number, RxWhere | undefined>): number {
  const r = receivers[id];
  if (!r) return 0;
  const g = groupOf(r);
  if (g !== null) return firstOf(g, receivers, id);
  return r.ubersdr ? id : 0;
}

/** The first (lowest id) of the receivers in group `g`, no later than `upTo` (0: none). */
export function firstOf(g: string, receivers: Record<number, RxWhere | undefined>, upTo = Infinity): number {
  let first = upTo;
  for (const k of Object.keys(receivers)) if (Number(k) < first && groupOf(receivers[Number(k)]) === g) first = Number(k);
  return Number.isFinite(first) ? first : 0;
}

/** A view's source as its parameters say it (ViewParams): the UberSDR receiver's, the box's, the other HL2's or the
 * USB SDR's receiver id, the right one set and the others 0 (all 0: the radio's). All four are sent, so one replaces
 * another. */
export function viewSource(
  src: number,
  receivers: Record<number, RxWhere | undefined>,
): { ubersdrReceiverId: number; kiwiReceiverId: number; radioReceiverId: number; usbReceiverId: number } {
  const k = src ? kindOf(receivers[src]) : 'radio';
  return { ubersdrReceiverId: k === 'ubersdr' ? src : 0, kiwiReceiverId: k === 'kiwi' ? src : 0, radioReceiverId: k === 'hl2' ? src : 0, usbReceiverId: k === 'usb' ? src : 0 };
}

/**
 * Where a newly selected receiver (of source `src`) is drawn: the focused pane if it draws that source already;
 * else another pane drawing it, which takes the focus (one with the receiver in view first; else it's brought to
 * the receiver); else the focused pane takes the source. Panes: [key, source, shows the receiver]. A pane keeps its
 * source until a selection moves it like this.
 */
export function placeSelection(panes: [number, number, boolean][], focus: number, src: number): { focus: number; take: boolean } {
  if (panes.some(([k, s]) => k === focus && s === src)) return { focus, take: false };
  const other = panes.find(([k, s, shows]) => k !== focus && s === src && shows) ?? panes.find(([k, s]) => k !== focus && s === src);
  if (other) return { focus: other[0], take: false };
  return { focus, take: true };
}

/** A pane's view request tag: its key, and which of its requests it is (each new view of a pane a new one), so a view
 * asked for before (before the radio was taken, an UberSDR receiver's) is told from the one the pane has now. */
export function viewRef(key: number, gen: number): bigint {
  return BigInt(key) | (BigInt(gen) << 32n);
}

export function fromViewRef(ref: bigint): { key: number; gen: number } {
  return { key: Number(ref & 0xffff_ffffn), gen: Number(ref >> 32n) };
}
