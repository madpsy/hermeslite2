// A spectrum view: the trace above, the frequency scale, the waterfall below. Drawn imperatively (lines arrive at
// up to 30/s; React only owns the chrome around it). Pan and zoom act on the local geometry at once and tell the
// server, whose lines then follow.

import * as Scale from './scale';
import { PeakHold, markLabel, markStep } from './peakhold';
import { Wheel } from './tuning';
import { palette, type PaletteName } from './palette';
import { Waterfall } from './waterfall';
import * as W3 from './wf3d';
import { forget, sizeOf } from './elsize';
import type { Segment } from './bandplan';
import { notchAt, type NotchItem } from './notches';
import { labelOf as bookmarkLabel, layoutMarks, marksAt, type Mark, type PlacedMark } from './bookmarks';
import { HOLD_MS } from './press';
import { argbCss, hit, labelOf, layout, spotTitle, type Placed, type Spot } from './spots';
import { tipHz, tipLevel, tipPlace } from './pantip';
import { hitLabel, layersFor, layoutSlot, slotRows, type FtCall, type Placed as FtPlaced } from './ftcalls';

export const BAND_LO = 0;
export const BAND_HI = 38.4e6;
const MIN_SPAN = 5e3;

export interface Geometry {
  center: number;
  span: number;
}

const KEY_ROWS = 4096;
/** A passband edge's dashes (a dial is solid). */
const EDGE_DASH = [5, 4];

/** How a passband's fill fades across it, as a gradient's stops (0 its low edge, 1 its high one; the strength there),
 * for its edges' and its dial's pixels: strongest at the dial, weakest at the edge furthest from it. */
export function dialFade(x0: number, x1: number, xc: number): [number, number][] {
  const t = Math.min(1, Math.max(0, (xc - x0) / Math.max(1, x1 - x0)));
  const far = Math.max(t, 1 - t);
  const k = (d: number) => 1.8 - 1.5 * (d / far);
  // (a dial just inside an edge is at it: an SSB filter that starts at 0 Hz)
  if (t < 0.02) return [[0, k(0)], [1, k(1)]];
  if (t > 0.98) return [[0, k(1)], [1, k(0)]];
  return [[0, k(t)], [t, k(0)], [1, k(1 - t)]];
}

/** What a press grabs: a receiver's passband edge (its bandwidth) or its passband (to tune it), or the transmitter's
 * edge. `null`: nothing (the press pans the view, or is a click). */
export type Grab =
  | { kind: 'rxLo' | 'rxHi' | 'rxBody'; id: number; offset: number }
  | { kind: 'notch'; id: number; index: number; offset: number }
  | { kind: 'txLo' | 'txHi' };

/** The grab under pixel x (view from f0, hzpp Hz a pixel). Edges within `slop` px win, the selected receiver's first,
 * then the transmitter's; inside the selected receiver's passband (when it is wide enough to aim at) grabs it. */
export function grabAt(x: number, f0: number, hzpp: number, rxs: RxMark[], tx: TxMark | null, slop: number, txEdges: boolean): Grab | null {
  const px = (hz: number) => (hz - f0) / hzpp;
  let best: Grab | null = null;
  let d = slop;
  const rank = [...rxs].sort((a, b) => Number(b.selected) - Number(a.selected));
  for (const r of rank) {
    for (const [kind, hz] of [['rxLo', r.lo], ['rxHi', r.hi]] as const) {
      const dd = Math.abs(px(hz) - x);
      if (dd < d - (r.selected ? 0 : 0.5)) {
        d = dd;
        // (the pointer's distance from the edge, kept as it drags: the edge doesn't jump to the pointer)
        best = { kind, id: r.id, offset: f0 + (x - 0.5) * hzpp - hz };
      }
    }
    if (best) return best;
  }
  if (tx && txEdges && !tx.keyed)
    for (const [kind, hz] of [['txLo', tx.lo], ['txHi', tx.hi]] as const) {
      const dd = Math.abs(px(hz) - x);
      if (dd < d) {
        d = dd;
        best = { kind };
      }
    }
  if (best) return best;
  const sel = rxs.find((r) => r.selected);
  // A notch of the selected receiver (inside its passband, so ahead of grabbing the passband itself).
  const ni = sel?.notches ? notchAt(x, f0, hzpp, sel.notches, slop) : -1;
  // (offsets from the frequency under the pointer as the display reads it: a pixel's centre)
  const at = f0 + (x - 0.5) * hzpp;
  if (sel && ni >= 0) return { kind: 'notch', id: sel.id, index: ni, offset: at - sel.notches![ni]!.hz };
  if (sel && px(sel.hi) - px(sel.lo) >= 3 * slop && x > px(sel.lo) && x < px(sel.hi)) return { kind: 'rxBody', id: sel.id, offset: at - sel.freq };
  return null;
}

/** The receiver (not the selected one) a click at pixel x lands on: inside its passband, or within `slop` px of one
 * too narrow to aim at; the nearest centre when passbands overlap. Inside the selected receiver's passband: none (a
 * click there is the selected receiver's). */
export function rxHitAt(x: number, f0: number, hzpp: number, rxs: RxMark[], slop: number): number | null {
  const px = (hz: number) => (hz - f0) / hzpp;
  const sel = rxs.find((r) => r.selected);
  if (sel && x >= px(sel.lo) && x <= px(sel.hi)) return null;
  let best: number | null = null;
  let d = Infinity;
  for (const r of rxs) {
    if (r.selected) continue;
    const [a, b] = [px(r.lo), px(r.hi)];
    if (x < a - slop || x > b + slop) continue;
    const dd = Math.abs(x - (a + b) / 2);
    if (dd < d) {
      d = dd;
      best = r.id;
    }
  }
  return best;
}

/** What's at a point of the pane, for its menu. */
export interface PanAt {
  /** The frequency there, on the pane's (a transverter's: its IF), and Hz a pixel. */
  hz: number;
  hzpp: number;
  /** Where, in its window; and the window's document. */
  x: number;
  y: number;
  doc: Document;
  touch: boolean;
  /** The bookmarks whose marker it is, the nearest first; the spot whose label. */
  marks: Mark[];
  spot: Spot | null;
  /** Inside the selected receiver's passband: it, and the notch there, if any. */
  passband: { id: number; notch: number | null } | null;
}

/** The bookmarks' markers as last drawn: on the trace, or (the waterfall alone) on the waterfall. */
interface MarkRow {
  placed: PlacedMark[];
  over: 'trace' | 'wf';
  foot: number;
  rowTop: (row: number) => number;
}
const MARK_ROW = 15;
/** A finger held no further than this from where it went down is a hold (px). */
const HOLD_SLOP = 8;
const MAC = typeof navigator !== 'undefined' && /mac/i.test(navigator.platform);

/** A receiver's tag as last drawn on the spectrum (CSS px). */
export interface TagBox {
  id: number;
  x0: number;
  x1: number;
  y0: number;
  y1: number;
}

/** The receiver whose tag is at (x, y), if any (the last drawn wins: it is on top). */
export function tagAt(tags: TagBox[], x: number, y: number): number | null {
  for (let i = tags.length - 1; i >= 0; i--) {
    const t = tags[i]!;
    if (x >= t.x0 && x <= t.x1 && y >= t.y0 && y <= t.y1) return t.id;
  }
  return null;
}

/** Two fingers moved from (x1a, x2a) to (x1b, x2b), in pixels across a view `width` wide that showed `start`: the new
 * view. The span scales with the fingers' distance, and the frequency that was under their midpoint stays under it. */
export function pinchGeometry(start: Geometry, width: number, a: [number, number], b: [number, number]): Geometry {
  const d0 = Math.max(10, Math.abs(a[0] - a[1]));
  const d1 = Math.max(10, Math.abs(b[0] - b[1]));
  const m0 = (a[0] + a[1]) / 2;
  const m1 = (b[0] + b[1]) / 2;
  const f = start.center + (m0 / width - 0.5) * start.span;
  const span = Math.min(BAND_HI - BAND_LO, Math.max(MIN_SPAN, (start.span * d0) / d1));
  return { center: f - (m1 / width - 0.5) * span, span };
}

export interface Range {
  lo: number;
  hi: number;
}

/** A span another pane shows (for the overview). */
export interface Region {
  lo: number;
  hi: number;
  label: string;
  focused: boolean;
}

export interface RxMark {
  id: number;
  freq: number;
  /** Passband edges, absolute Hz. */
  lo: number;
  hi: number;
  selected: boolean;
  /** A tag over the passband, e.g. "A USB 2.7k". */
  label?: string;
  /** Its manual notches (absolute Hz), and whether they are switched on as a whole. */
  notches?: NotchItem[];
  notchesOn?: boolean;
  /** CW: the zero line (a signal on it is zero-beat) also drawn down the waterfall, where a CW signal is a trace. */
  zero?: boolean;
}

/** A display's levels (dB): automatic (following the noise floor and peaks) or the user's. */
export interface Levels {
  auto: boolean;
  lo: number;
  hi: number;
}

/** The transmitter: its carrier and occupied band, absolute Hz. */
export interface TxMark {
  freq: number;
  lo: number;
  hi: number;
  keyed: boolean;
  refused: boolean;
}

export interface DdcMark {
  index: number;
  lo: number;
  hi: number;
  active: boolean;
}

function hexRgb(h: string): [number, number, number] {
  const n = parseInt(h.replace('#', ''), 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** Where a mark at `x` goes on a canvas `w` wide: kept inside it (a receiver on the range's very edge, 38.4 MHz,
 * rounds a pixel or two past it, and must still show); null if it is really off the canvas. */
export function markX(x: number, w: number): number | null {
  if (!(x >= -2 && x <= w + 2)) return null;
  return Math.min(w - 0.5, Math.max(0.5, x));
}

export { formatHz } from './scale';

/** Spot labels: the rows' pitch, and what's kept clear over them when their number is worked out (px). */
const SPOT_OVER = 18;
const SPOT_ROW = 16;

export class Panadapter {
  geom: Geometry = { center: (BAND_LO + BAND_HI) / 2, span: BAND_HI - BAND_LO };
  /** What the scale adds to a frequency (a transverter in use: its offset inside its IF window). */
  offsetAt: (hz: number) => number = () => 0;
  /** The overview (full band to start with; it zooms and pans as any pane): receivers are flags with their letter
   * and frequency (passbands aren't grabbed: too small to aim at), and `regionsOf` gives the other panes' spans. */
  overview = false;
  regionsOf: () => Region[] = () => [];
  /** Where a spot (its RF) is drawn, in this display's frequencies (a transverter's IF), or null: not here. */
  spotAt: (hz: number) => number | null = (hz) => hz;
  /** The spots as drawn, back to the spots they are (a click tunes to the RF spotted). */
  private spotOrig = new Map<Spot, Spot>();
  /** Spot calls' widths in their font, measured once (again once a font has loaded). */
  private callWidths = new Map<string, number>();
  private callFonts = '';
  private callWidth(ctx: CanvasRenderingContext2D, call: string): number {
    const fonts = this.wfCanvas.ownerDocument.fonts?.status ?? '';
    if (fonts !== this.callFonts) {
      this.callFonts = fonts;
      this.callWidths.clear();
    }
    let w = this.callWidths.get(call);
    if (w === undefined) {
      w = ctx.measureText(call).width;
      if (this.callWidths.size > 5000) this.callWidths.clear();
      this.callWidths.set(call, w);
    }
    return w;
  }
  /** The spectrum's scale (bottom and top) and the waterfall's colour range (black to white), each auto or set. */
  spec: Levels = { auto: true, lo: -140, hi: -60 };
  wfLevels: Levels = { auto: true, lo: -130, hi: -90 };
  /** What auto chose last (the starting point when the user switches to manual). */
  autoSpec: Range = { lo: -140, hi: -60 };
  autoWf: Range = { lo: -130, hi: -90 };
  ddc: DdcMark[] = [];
  rxs: RxMark[] = [];
  tx: TxMark | null = null;
  /** The band plan's segments (a strip along the scale's foot), and where this radio may transmit (outside: dimmed;
   * empty: not known, nothing dimmed). */
  segments: Segment[] = [];
  txBands: [number, number][] = [];
  /** A click (not a drag) on the view: the frequency under it. */
  onClick: (hz: number) => void = () => {};
  /** A click on a receiver that isn't the selected one: select it (it isn't tuned). */
  onSelect: (id: number) => void = () => {};
  /** FT decodes to label on the waterfall, in their slots' rows, and a click on one (answer it). */
  ftCalls: FtCall[] = [];
  onFtCall: (c: FtCall) => void = () => {};
  /** Where the first row of labels over the spectrum starts (spots; the overview's flags), px: under the pane's box of
   * buttons in the corner, which would cover them (App measures it). */
  private markTop = 27;
  private ftPlaced: FtPlaced[] = [];
  private ftWidths = new Map<string, number>();
  /** Spots to label along the spectrum's top (newest first where they crowd), and a click on one. */
  spots: Spot[] = [];
  /** A spot's own colour before its program's or its source's (what the logbook has worked), or null. */
  spotColour: (s: Spot) => string | null = () => null;
  /** A spot's opacity over its age's fade (smart spot filtering dims some). */
  spotAlpha: (s: Spot) => number = () => 1;
  /** A mark on a spot's label (a colour: a bar down its left edge), or null: voice heard on that station. */
  spotMark: (s: Spot) => string | null = () => null;
  onSpot: (s: Spot) => void = () => {};
  /** What a spot's tooltip says. */
  spotTitle: (s: Spot) => string = spotTitle;
  private placed: Placed[] = [];
  /** The receivers' tags as last drawn on the spectrum: a click on one is that receiver. */
  private tags: TagBox[] = [];
  /** A grabbed edge or passband moved: where it is now (Hz; for a passband, the receiver's new frequency). */
  onGrab: (g: Grab, hz: number) => void = () => {};
  /** Whether the transmitter's edges can be dragged (its mode has edges to set). */
  txEdges = false;
  /** The bookmarks marked (by frequency), and a click on one's marker. */
  marks: readonly Mark[] = [];
  onMark: (m: Mark) => void = () => {};
  /** A right-click, or a finger held: the menu for what's under it. */
  onMenu: (at: PanAt) => void = () => {};
  private marked: MarkRow | null = null;
  /** A finger (or pen) down on a label: what it does if it's let go there (a drag pans, held it's the menu). */
  private tapped: (() => void) | null = null;
  private hold: ReturnType<typeof setTimeout> | null = null;
  private heldAt = -Infinity;
  /** Notches: place one (shift-click in the selected passband, or its right-click menu), remove one (double-click or
   * double-tap), make one wider or narrower (the wheel over it: +1 wider). */
  onNotchAdd: (id: number, hz: number) => void = () => {};
  onNotchRemove: (id: number, index: number) => void = () => {};
  onNotchWidth: (id: number, index: number, dir: number) => void = () => {};
  /** What the wheel does: zoom (tuning over a passband), or tune the selected receiver anywhere (Ctrl zooms). */
  wheelMode: () => 'zoom' | 'tune' = () => 'zoom';
  /** The wheel over a receiver's passband: tune it `n` steps (up positive). */
  onTuneSteps: (id: number, n: number) => void = () => {};
  private tuneWheel = new Wheel();
  private wheelAcc = 0;
  private grabDown: { x: number; y: number } | null = null;
  private lastTap: { id: number; index: number; t: number } | null = null;
  private grab: Grab | null = null;
  private downAt: { x: number; y: number } | null = null;
  private wf: Waterfall;
  private trace: CanvasRenderingContext2D;
  private scale: CanvasRenderingContext2D;
  private last: Float32Array | null = null;
  private lastF0 = 0;
  private lastHzpp = 1;
  private rbw = 1;
  private dirty = true;
  private raf = 0;
  /** The window the canvases are in: its frames draw them (a pane in a window of its own keeps drawing while the
   * main window is hidden), at its pixel ratio. */
  private win: Window = window;
  /** The pointer's x as a frequency's (on the 3D view, the x its frequency has on the scale; null beside it), and where
   * it is on its canvas. */
  private cursorX: number | null = null;
  private cursorPx: number | null = null;
  /** The canvas the pointer is on, its y there, and whether it's a finger. */
  private cursorOn: { el: HTMLElement; y: number; touch: boolean } | null = null;
  /** A drag: where it began, and Hz per pixel there over the scale's (on the 3D view, wider the farther back). */
  private drag: { x: number; center: number; k: number } | null = null;
  /** Fingers (or pointers) down, by id: their x now. Two make a pinch. */
  private pointers = new Map<number, number>();
  private pinch: { geom: Geometry; ids: [number, number]; xs: [number, number] } | null = null;
  private colors = { nodata: [0, 0, 0] as [number, number, number], grid: '', text: '', trace: '', fill: '', accent: '' };

  /** The marks over the waterfall edged in black: on every palette but the default, whose colours they were chosen
   * against (on another, a mark can be the colour of what's under it). */
  private edged = false;

  /** A colour variable, as the pane has it (the light theme leaves it dark). */
  private css(name: string): string {
    return getComputedStyle(this.wfCanvas).getPropertyValue(name).trim();
  }

  /** The page's colours read again (the theme has changed). */
  recolour(): void {
    const trace = this.css('--text-1');
    this.colors = {
      nodata: hexRgb(this.css('--wf-nodata') || '#15181b'),
      grid: this.css('--line-1'),
      text: this.css('--text-3'),
      trace,
      fill: `rgba(${hexRgb(trace).map((v) => Math.round(v * 255)).join(',')},0.07)`,
      accent: this.css('--accent'),
    };
    this.invalidate();
  }

  /** The waterfall's colours: what's on the screen is redrawn in them. */
  setMarkTop(px: number): void {
    if (px === this.markTop) return;
    this.markTop = px;
    this.invalidate();
  }

  setPalette(name: PaletteName): void {
    this.wf.setPalette(palette(name));
    this.edged = name !== 'inferno';
    this.invalidate();
  }

  constructor(
    private traceCanvas: HTMLCanvasElement,
    private scaleCanvas: HTMLCanvasElement,
    private wfCanvas: HTMLCanvasElement,
    private onGeometry: (g: Geometry) => void,
    private ovCanvas: HTMLCanvasElement | null = null,
    /** The tooltip at the pointer: the frequency and the level there, drawn with the view. */
    private tip: HTMLElement | null = null,
  ) {
    this.win = traceCanvas.ownerDocument.defaultView ?? window;
    this.wf = new Waterfall(wfCanvas);
    this.setPalette('inferno');
    // (its GL context back after a loss: the picture drawn again)
    this.wf.onRestored = () => this.invalidate();
    this.trace = traceCanvas.getContext('2d')!;
    this.scale = scaleCanvas.getContext('2d')!;
    this.recolour();
    for (const c of [traceCanvas, wfCanvas, scaleCanvas]) {
      c.addEventListener('wheel', this.wheel, { passive: false });
      c.addEventListener('pointerdown', this.down);
      c.addEventListener('pointermove', this.move);
      c.addEventListener('pointerup', this.up);
      c.addEventListener('pointercancel', this.up);
      c.addEventListener('pointerleave', this.leave);
      c.addEventListener('dblclick', this.dbl);
      c.addEventListener('contextmenu', this.context);
    }
    // (the canvases' sizes kept, not read each frame: drawn again when one changes)
    for (const c of this.sized()) sizeOf(c, this.resized);
    const loop = () => {
      const now = performance.now();
      // (between lines, smooth: the trace easing to the newest and the waterfall's row sliding in, drawn alone)
      const easing = this.ease(now);
      if (this.dirty) {
        this.dirty = false;
        this.draw();
      } else if (easing || this.wf.moving(now)) {
        const [f0, hzpp] = this.disp();
        this.drawWf(f0, hzpp, this.width);
        if (easing) this.drawTrace(f0, hzpp, this.width);
      }
      this.raf = this.win.requestAnimationFrame(loop);
    };
    this.raf = this.win.requestAnimationFrame(loop);
  }

  private sized(): HTMLCanvasElement[] {
    return [this.traceCanvas, this.scaleCanvas, this.wfCanvas, ...(this.ovCanvas ? [this.ovCanvas] : [])];
  }

  private resized = () => {
    this.dirty = true;
  };

  destroy(): void {
    this.win.cancelAnimationFrame(this.raf);
    this.unhold();
    this.wf.destroy();
    for (const c of this.sized()) forget(c);
  }

  get width(): number {
    return Math.max(16, sizeOf(this.wfCanvas).w);
  }

  /** The display's first pixel centre and Hz per pixel. */
  private disp(): [number, number] {
    const w = this.width;
    const hzpp = this.geom.span / w;
    return [this.geom.center - this.geom.span / 2 + hzpp / 2, hzpp];
  }

  /** Forget the history (a different radio). */
  clear(): void {
    this.wf.clear();
    this.last = null;
    this.peak.clear();
    this.timeRows.fill(0);
    this.ddc = [];
    this.dirty = true;
  }

  invalidate(): void {
    this.dirty = true;
  }

  setGeometry(g: Geometry, notify = true): void {
    let span = Math.min(BAND_HI - BAND_LO, Math.max(MIN_SPAN, g.span));
    let center = Math.min(BAND_HI - span / 2, Math.max(BAND_LO + span / 2, g.center));
    if (!Number.isFinite(center)) center = (BAND_LO + BAND_HI) / 2;
    if (!Number.isFinite(span)) span = BAND_HI - BAND_LO;
    if (center === this.geom.center && span === this.geom.span) return;
    this.geom = { center, span };
    this.dirty = true;
    if (notify) this.onGeometry(this.geom);
  }

  /** A line; `rbw` is its resolution bandwidth (the waterfall shows older rows at the newest one's noise level). */
  pushLine(db: Float32Array, firstPxHz: number, hzPerPx: number, rbw: number): void {
    this.wf.push(db, firstPxHz, hzPerPx, rbw);
    this.keyHead = (this.keyHead + 1) % KEY_ROWS;
    this.keyRows[this.keyHead] = this.tx?.keyed ? 1 : 0;
    const now = Date.now();
    this.timeRows[this.keyHead] = now;
    // (Not while the receiver hears the transmitter: the peaks would be our own signal.)
    if (!this.tx?.keyed && performance.now() >= this.holdUntil) this.peak.push(db, firstPxHz, hzPerPx, now);
    this.rbw = rbw;
    this.last = db;
    this.lastF0 = firstPxHz;
    this.lastHzpp = hzPerPx;
    this.updateRange(db);
    this.dirty = true;
  }

  private updateRange(db: Float32Array): void {
    // While transmitting (and the lines still in flight after), the receiver hears the transmitter: hold the
    // automatic levels where the band had them, so they are right the moment the over ends.
    const now = performance.now();
    if (this.tx?.keyed) this.holdUntil = now + 800;
    if (this.seen && now < this.holdUntil) return;
    const s = Float32Array.from(db).sort();
    const floor = s[Math.floor(s.length * 0.2)]!;
    const peak = s[Math.floor(s.length * 0.995)]!;
    const first = !this.seen;
    this.seen = true;
    const a = first ? 1 : 0.15;
    const ease = (r: Range, lo: number, hi: number): Range => ({ lo: r.lo + a * (lo - r.lo), hi: r.hi + a * (hi - r.hi) });
    // The spectrum: the floor near the bottom, the strongest signals near the top. The waterfall: the floor
    // just above black, ~40 dB of colour above it, so weak signals show.
    this.autoSpec = ease(this.autoSpec, floor - 16, Math.max(floor + 50, peak + 13));
    this.autoWf = ease(this.autoWf, floor - 3, floor + 40);
    this.floor += a * (floor - this.floor);
  }
  private seen = false;
  /** Whether each waterfall row came while transmitting (newest at keyHead): the overlay marks key-down spans. */
  private keyRows = new Uint8Array(KEY_ROWS);
  private keyHead = 0;
  /** When each waterfall row came (ms since the epoch; 0: none): the time marks. */
  private timeRows = new Float64Array(KEY_ROWS);
  /** The time marks' spacing in use, s (0: none yet). */
  private markEveryS = 0;
  /** The spectrum's peak-hold trace. */
  readonly peak = new PeakHold();
  /** Time marks down the waterfall's right edge. */
  timeMarks = true;
  private holdUntil = 0;
  /** The waterfall: the heat map, the 3D view or both; the 3D view's depth (s) and height (%). */
  wfView: W3.WfView = '2d';
  depthS = W3.DEFAULT_DEPTH_S;
  height = W3.DEFAULT_HEIGHT;
  /** The noise floor (dB, eased as the levels are): the 3D view's ground. */
  private floor = -130;

  /** The levels in use: auto's or the user's. */
  specRange(): Range {
    return this.spec.auto ? this.autoSpec : { lo: this.spec.lo, hi: this.spec.hi };
  }
  wfRange(): Range {
    return this.wfLevels.auto ? this.autoWf : { lo: this.wfLevels.lo, hi: this.wfLevels.hi };
  }

  /** The x (CSS px) whose frequency a pointer is on: on the 3D view through its perspective (null beside it), elsewhere
   * where it is. */
  private fx(e: MouseEvent): number | null {
    if (e.target !== this.wfCanvas || this.wfView === '2d') return e.offsetX;
    const w = this.width;
    const u = W3.unitAt(e.offsetX, e.offsetY, w, sizeOf(this.wfCanvas).h, this.wfView);
    return u === null ? null : u * w;
  }

  /** Hz per pixel where a pointer is, over the scale's: on the 3D view's surface, more the farther back (a drag there
   * keeps the frequency under the pointer). */
  private dragScale(e: MouseEvent): number {
    if (e.target !== this.wfCanvas || this.wfView === '2d') return 1;
    const { surf } = W3.wfSplit(this.wfView, sizeOf(this.wfCanvas).h);
    return e.offsetY < surf ? 1 / W3.depthScale(W3.unproject(0.5, e.offsetY / surf).depth) : 1;
  }

  private hzAt(xCss: number): number {
    const [f0, hzpp] = this.disp();
    return f0 + (xCss - 0.5) * hzpp;
  }

  private dbAt(hz: number): number | null {
    if (!this.last) return null;
    const i = Math.round((hz - this.lastF0) / this.lastHzpp);
    return i >= 0 && i < this.last.length ? this.last[i]! : null;
  }

  /** The selected receiver's notch under pixel x, if any. */
  private notchUnder(x: number, slop = 6): { id: number; index: number } | null {
    const sel = this.rxs.find((r) => r.selected);
    if (!sel?.notches?.length) return null;
    const [f0, hzpp] = this.disp();
    const i = notchAt(x, f0, hzpp, sel.notches, slop);
    return i >= 0 ? { id: sel.id, index: i } : null;
  }

  /** Inside the selected receiver's passband: it, else null. */
  private selectedAt(hz: number): RxMark | null {
    const sel = this.rxs.find((r) => r.selected);
    return sel && hz >= sel.lo && hz <= sel.hi ? sel : null;
  }

  private dbl = (e: MouseEvent) => {
    const x = this.fx(e);
    const n = x === null ? null : this.notchUnder(x);
    if (n) {
      e.preventDefault();
      this.onNotchRemove(n.id, n.index);
    }
  };

  private context = (e: MouseEvent) => {
    e.preventDefault();
    // (a finger held: some browsers send this besides, before or after the hold is counted here)
    if (performance.now() - this.heldAt > 1000) this.menu(e, (e as PointerEvent).pointerType === 'touch' || this.hold !== null);
  };

  /** The menu for what's at a point: anything the press had begun (a drag, a passband grabbed, a tap) isn't done. */
  private menu(e: MouseEvent, touch: boolean): void {
    this.letGo();
    const x = this.fx(e);
    if (x === null) return;
    const hz = this.hzAt(x);
    const spot = e.target === this.traceCanvas ? hit(this.placed, e.offsetX, e.offsetY, this.markTop, SPOT_ROW) : null;
    const sel = this.selectedAt(hz);
    this.onMenu({
      hz,
      hzpp: this.disp()[1],
      x: e.clientX,
      y: e.clientY,
      doc: this.wfCanvas.ownerDocument,
      touch,
      marks: spot ? [] : this.marksUnder(e.target, x, e.offsetX, e.offsetY, touch),
      spot: spot ? (this.spotOrig.get(spot) ?? spot) : null,
      passband: sel && !this.overview ? { id: sel.id, notch: this.notchUnder(x)?.index ?? null } : null,
    });
  }

  private unhold(): void {
    if (this.hold !== null) clearTimeout(this.hold);
    this.hold = null;
  }

  /** Nothing pressed, dragged or grabbed any more (the view where a drag of a few pixels found it). */
  private letGo(): void {
    this.unhold();
    if (this.drag && this.downAt) this.setGeometry({ center: this.drag.center, span: this.geom.span });
    this.pointers.clear();
    this.tapped = null;
    this.grab = null;
    this.grabDown = null;
    this.drag = null;
    this.downAt = null;
    this.pinch = null;
  }

  /** The bookmarks' markers at a point of a canvas, the nearest first (`x`: the frequency's, `px`, `y`: the pointer's). */
  private marksUnder(el: EventTarget | null, x: number, px: number, y: number, touch: boolean): Mark[] {
    const r = this.marked;
    if (!r || el !== (r.over === 'trace' ? this.traceCanvas : this.wfCanvas)) return [];
    const far = touch ? 10 : 0;
    // (on the row itself, along the 3D view's front edge, a pixel is a pixel)
    return marksAt(r.placed, r.over === 'wf' ? px : x, y, r.rowTop, MARK_ROW, r.foot - 8 - far, r.foot + 2 + far, touch ? 14 : 5);
  }

  private wheel = (e: WheelEvent) => {
    e.preventDefault();
    const x = this.fx(e) ?? e.offsetX;
    // Over a notch: its width (a step per wheel notch, or per 50 px of a trackpad's scroll).
    const n = this.notchUnder(x);
    if (n) {
      this.wheelAcc += e.deltaMode === 1 ? Math.sign(e.deltaY) * 50 : e.deltaY;
      while (Math.abs(this.wheelAcc) >= 50) {
        const dir = this.wheelAcc < 0 ? 1 : -1;
        this.wheelAcc += dir * 50;
        this.onNotchWidth(n.id, n.index, dir);
      }
      return;
    }
    this.wheelAcc = 0;
    // Over a passband (not ctrl, which is also a trackpad's pinch): tune that receiver by its step.
    if (!e.ctrlKey && !this.overview) {
      const [f0, hzpp] = this.disp();
      const g = grabAt(x, f0, hzpp, this.rxs, null, 0, false);
      // (the wheel set to tune: the selected receiver, wherever the pointer is)
      const id = g && g.kind === 'rxBody' ? g.id : this.wheelMode() === 'tune' ? this.rxs.find((r) => r.selected)?.id : undefined;
      if (id !== undefined) {
        const n = this.tuneWheel.feed(e.deltaY, e.deltaMode, performance.now());
        if (n) this.onTuneSteps(id, n);
        return;
      }
    }
    const f = this.hzAt(x);
    const k = Math.exp((e.deltaMode === 1 ? e.deltaY * 16 : e.deltaY) * 0.0025);
    const span = Math.min(BAND_HI - BAND_LO, Math.max(MIN_SPAN, this.geom.span * k));
    // Keep the frequency under the cursor where it is.
    const center = f - (x / this.width - 0.5) * span;
    this.setGeometry({ center, span });
  };

  /** What a click on the label at a point does (an FT call's on the waterfall, answered; a spot's or a bookmark's,
   * tuned to), or null: there's none. */
  private labelAt(e: PointerEvent): (() => void) | null {
    if (this.pointers.size > 0) return null;
    const c = e.target === this.wfCanvas ? hitLabel(this.ftPlaced, e.offsetX, e.offsetY) : null;
    if (c) return () => this.onFtCall(c);
    const s = e.target === this.traceCanvas ? hit(this.placed, e.offsetX, e.offsetY, this.markTop, SPOT_ROW) : null;
    if (s) return () => this.onSpot(this.spotOrig.get(s) ?? s);
    const m = this.marksUnder(e.target, this.fx(e) ?? -1, e.offsetX, e.offsetY, e.pointerType !== 'mouse')[0];
    // (a receiver's tag by it goes first: it's that receiver)
    return m && (e.target !== this.traceCanvas || tagAt(this.tags, e.offsetX, e.offsetY) === null) ? () => this.onMark(m) : null;
  }

  private down = (e: PointerEvent) => {
    // (a Mac's ctrl-click is its right-click: the menu's, which follows)
    if (e.button !== 0 || (e.ctrlKey && MAC)) return;
    const label = this.labelAt(e);
    const mouse = e.pointerType === 'mouse';
    if (label && mouse) return label();
    (e.target as HTMLElement).setPointerCapture(e.pointerId);
    this.pointers.set(e.pointerId, e.offsetX);
    this.tapped = label;
    this.unhold();
    if (!mouse && this.pointers.size === 1)
      this.hold = setTimeout(() => {
        this.heldAt = performance.now();
        this.menu(e, true);
      }, HOLD_MS);
    if (this.pointers.size === 2) {
      // A second finger: a pinch, not a drag or a tap.
      const [[i1, x1], [i2, x2]] = [...this.pointers.entries()] as [[number, number], [number, number]];
      this.pinch = { geom: { ...this.geom }, ids: [i1, i2], xs: [x1, x2] };
      this.grab = null;
      if (this.drag) this.setGeometry({ center: this.drag.center, span: this.geom.span });
      this.drag = null;
      this.downAt = null;
      return;
    }
    if (this.pointers.size > 2 || this.pinch) return;
    // Shift-press in the selected passband: a notch there (not a grab of the passband, which the press would be).
    const x = this.fx(e);
    if (e.shiftKey && this.pointers.size === 1 && x !== null) {
      const hz = this.hzAt(x);
      const sel = this.selectedAt(hz);
      if (sel) {
        this.pointers.delete(e.pointerId);
        if (!this.notchUnder(x)) this.onNotchAdd(sel.id, hz);
        return;
      }
    }
    const [f0, hzpp] = this.disp();
    const g = this.overview || x === null || label ? null : grabAt(x, f0, hzpp, this.rxs, this.tx, e.pointerType === 'touch' ? 14 : 6, this.txEdges);
    if (g) {
      this.grab = g;
      this.grabDown = { x: e.clientX, y: e.clientY };
      this.downAt = null;
      return;
    }
    this.drag = { x: e.clientX, center: this.geom.center, k: this.dragScale(e) };
    this.downAt = { x: e.clientX, y: e.clientY };
  };

  private move = (e: PointerEvent) => {
    const x = this.fx(e);
    this.cursorX = x;
    this.cursorPx = e.offsetX;
    this.cursorOn = { el: e.target as HTMLElement, y: e.offsetY, touch: e.pointerType === 'touch' };
    this.dirty = true;
    if (this.pointers.has(e.pointerId)) this.pointers.set(e.pointerId, e.offsetX);
    const from = this.downAt ?? this.grabDown;
    if (this.hold !== null && (!from || Math.hypot(e.clientX - from.x, e.clientY - from.y) >= HOLD_SLOP)) this.unhold();
    if (this.pinch) {
      const p = this.pinch;
      const a = this.pointers.get(p.ids[0]);
      const b = this.pointers.get(p.ids[1]);
      if (a !== undefined && b !== undefined) this.setGeometry(pinchGeometry(p.geom, this.width, p.xs, [a, b]));
      return;
    }
    if (this.grab) {
      if (x === null) return;
      const hz = this.hzAt(x);
      const g = this.grab;
      // (Nothing moves until the pointer has, 4 px: a tap is a tap, for a notch's double-tap that removes it, and a
      // touch's jitter doesn't retune.)
      if (this.grabDown && Math.hypot(e.clientX - this.grabDown.x, e.clientY - this.grabDown.y) < 4) return;
      this.grabDown = null;
      this.onGrab(g, 'offset' in g ? hz - g.offset : hz);
      return;
    }
    if (!this.drag && this.pointers.size === 0 && !this.overview) {
      const [f0, hzpp] = this.disp();
      const g = x === null ? null : grabAt(x, f0, hzpp, this.rxs, this.tx, 6, this.txEdges);
      const call = e.target === this.wfCanvas && hitLabel(this.ftPlaced, e.offsetX, e.offsetY);
      // (a spot's label, or a bookmark's: a click tunes to it, said by the hand and the tooltip)
      const spot = this.spotUnder() ?? this.markUnder();
      const el = e.target as HTMLElement;
      el.style.cursor = call || spot ? 'pointer' : !g ? '' : g.kind === 'rxBody' || g.kind === 'notch' ? 'grab' : 'ew-resize';
    }
    if (this.drag) {
      const hzpp = this.geom.span / this.width;
      this.setGeometry({ center: this.drag.center - (e.clientX - this.drag.x) * hzpp * this.drag.k, span: this.geom.span });
    }
  };

  private up = (e: PointerEvent) => {
    this.pointers.delete(e.pointerId);
    this.unhold();
    const label = this.tapped;
    this.tapped = null;
    // A tap on a notch (it didn't move): two within 400 ms remove it (touch has no double-click).
    const g = this.grab;
    if (g?.kind === 'notch' && this.grabDown && e.pointerType !== 'mouse') {
      const now = performance.now();
      const t = this.lastTap;
      if (t && t.id === g.id && t.index === g.index && now - t.t < 400) {
        this.lastTap = null;
        this.onNotchRemove(g.id, g.index);
      } else this.lastTap = { id: g.id, index: g.index, t: now };
    }
    // A press on another receiver's edge that didn't move (a narrow passband is all edge): select it.
    if (g && g.kind !== 'notch' && 'id' in g && this.grabDown && !this.rxs.find((r) => r.id === g.id)?.selected) this.onSelect(g.id);
    this.grabDown = null;
    this.grab = null;
    if (this.pinch) {
      if (this.pointers.size === 0) this.pinch = null;
      return;
    }
    // (a finger on a label may move a little more: it's a small thing to hit)
    if (this.downAt && Math.hypot(e.clientX - this.downAt.x, e.clientY - this.downAt.y) < (label ? HOLD_SLOP : 4) && this.drag) {
      // A click: put the view back where the press found it; then on another receiver, select it, else tune (beside
      // the 3D view's surface: nothing).
      this.setGeometry({ center: this.drag.center, span: this.geom.span });
      const [f0, hzpp] = this.disp();
      const x = label ? null : this.fx(e);
      if (label && e.type === 'pointerup') label();
      // (its tag: that receiver, the selected one's included: a click on a label isn't a frequency)
      const tag = e.target === this.traceCanvas && !label ? tagAt(this.tags, e.offsetX, e.offsetY) : null;
      const other = tag ?? (x === null ? null : rxHitAt(x, f0, hzpp, this.rxs, e.pointerType === 'touch' ? 10 : 4));
      if (other !== null) this.onSelect(other);
      else if (x !== null) this.onClick(this.hzAt(x));
    }
    this.drag = null;
    this.downAt = null;
  };

  private leave = () => {
    this.cursorX = null;
    this.cursorPx = null;
    this.cursorOn = null;
    this.dirty = true;
  };

  private drawWf(f0: number, hzpp: number, w: number): void {
    const { lo, hi } = this.wfRange();
    const surface = this.wfView === '2d' ? null : { view: this.wfView, depthS: this.depthS, ridge: W3.ridgeOf(this.height), ground: this.floor + W3.GROUND_DB };
    this.wf.draw(f0, hzpp, w, [lo, hi], this.colors.nodata, this.rbw, surface);
  }

  /** Smooth: lines slide into the waterfall and the trace eases to each over the time to the next. */
  get smooth(): boolean {
    return this.wf.smooth;
  }
  set smooth(on: boolean) {
    this.wf.smooth = on;
    this.shown = null;
    this.dirty = true;
  }
  /** The trace as drawn (eased towards the newest line, at its geometry), and when it was last eased. */
  private shown: Float32Array | null = null;
  private shownF0 = 0;
  private shownHzpp = 0;
  private easedAt = 0;

  /** The trace eased towards the newest line for the time since the last frame (a time constant of half the time
   * between lines); another geometry, or smoothing off, takes the line at once. Whether it's still moving. */
  private ease(now: number): boolean {
    const target = this.last;
    const dt = now - this.easedAt;
    this.easedAt = now;
    if (!target) {
      this.shown = null;
      return false;
    }
    const s = this.shown;
    if (!this.wf.smooth || !s || s.length !== target.length || this.shownF0 !== this.lastF0 || this.shownHzpp !== this.lastHzpp) {
      // (a copy: the newest line itself is never eased)
      this.shown = Float32Array.from(target);
      this.shownF0 = this.lastF0;
      this.shownHzpp = this.lastHzpp;
      return false;
    }
    const a = 1 - Math.exp(-dt / Math.max(20, this.wf.interval() / 2));
    let moving = false;
    for (let i = 0; i < s.length; i++) {
      const d = target[i]! - s[i]!;
      if (Math.abs(d) > 0.05) {
        s[i]! += a * d;
        moving = true;
      } else s[i] = target[i]!;
    }
    return moving;
  }

  private draw(): void {
    const [f0, hzpp] = this.disp();
    const w = this.width;
    this.drawWf(f0, hzpp, w);
    this.drawTrace(f0, hzpp, w);
    this.drawScale(f0, hzpp, w);
    this.drawOverlay(f0, hzpp, w);
    this.drawTip(hzpp);
  }

  /** The spot whose label the pointer is on, if any. */
  private spotUnder(): Spot | null {
    const c = this.cursorOn;
    if (this.cursorX === null || c?.el !== this.traceCanvas || !this.placed.length) return null;
    return hit(this.placed, this.cursorX, c.y, this.markTop, SPOT_ROW);
  }

  /** The bookmark whose marker the pointer is on, if any. */
  private markUnder(): Mark | null {
    const c = this.cursorOn;
    if (this.cursorX === null || !c) return null;
    return this.marksUnder(c.el, this.cursorX, this.cursorPx ?? this.cursorX, c.y, false)[0] ?? null;
  }

  /** The tooltip at the pointer. Drawn with every frame the view is (each new line, each pan or zoom), so its level
   * and frequency are the present ones with the pointer still. */
  private drawTip(hzpp: number): void {
    const tip = this.tip;
    if (!tip) return;
    const c = this.cursorOn;
    const hide = this.cursorX === null || this.cursorPx === null || !c || !!this.pinch;
    if (tip.hidden !== hide) tip.hidden = hide;
    if (hide) return;
    const hz = this.hzAt(this.cursorX!);
    const spot = this.drag || this.grab ? null : this.spotUnder();
    // (a bookmark's: every one there, where they're on one another)
    const marks = this.drag || this.grab || spot ? [] : this.marksUnder(c!.el, this.cursorX!, this.cursorPx!, c!.y, c!.touch).slice(0, 4);
    const said = spot ? `\n${this.spotTitle(this.spotOrig.get(spot) ?? spot)}` : marks.map((m) => `\n${m.title}`).join('');
    const text = `${tipHz(hz + this.offsetAt(hz), hzpp)}\n${tipLevel(this.dbAt(hz))}${said}`;
    if (tip.textContent !== text) tip.textContent = text;
    const box = tip.offsetParent as HTMLElement | null;
    if (!box) return;
    const [x, y] = tipPlace(c!.el.offsetLeft + this.cursorPx!, c!.el.offsetTop + c!.y, tip.offsetWidth, tip.offsetHeight, box.clientWidth, box.clientHeight, c!.touch);
    tip.style.transform = `translate(${x}px, ${y}px)`;
  }

  private fit(c: HTMLCanvasElement, ctx: CanvasRenderingContext2D): [number, number] {
    const dpr = this.win.devicePixelRatio;
    const { w, h } = sizeOf(c);
    if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
      c.width = Math.round(w * dpr);
      c.height = Math.round(h * dpr);
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    return [w, h];
  }

  private drawTrace(f0: number, hzpp: number, w: number): void {
    const ctx = this.trace;
    const [, h] = this.fit(this.traceCanvas, ctx);
    const sr = this.specRange();
    const top = sr.hi;
    const bottom = sr.lo;
    const y = (db: number) => ((top - db) / (top - bottom)) * h;
    // dB grid every 10 dB.
    ctx.font = `500 11px "IBM Plex Mono", ui-monospace, monospace`;
    ctx.textBaseline = 'middle';
    ctx.lineWidth = 1;
    for (let d = Math.ceil(bottom / 10) * 10; d <= top; d += 10) {
      const yy = Math.round(y(d)) + 0.5;
      ctx.strokeStyle = this.colors.grid;
      ctx.beginPath();
      ctx.moveTo(0, yy);
      ctx.lineTo(w, yy);
      ctx.stroke();
      ctx.fillStyle = this.colors.text;
      ctx.fillText(`${d}`, 4, yy - 7);
    }
    // DDC windows: a bar along the top edge.
    for (const m of this.ddc) {
      const x0 = (m.lo - f0) / hzpp;
      const x1 = (m.hi - f0) / hzpp;
      if (x1 < 0 || x0 > w) continue;
      ctx.fillStyle = m.active ? this.colors.accent : this.colors.text;
      ctx.globalAlpha = 0.8;
      ctx.fillRect(Math.max(0, x0), 0, Math.min(w, x1) - Math.max(0, x0), 2);
      ctx.globalAlpha = 1;
    }
    // The peak-hold trace, under the live one.
    const pk = this.peak.values;
    if (pk) {
      ctx.beginPath();
      this.tracePath(ctx, pk, this.peak.f0, this.peak.hzpp, f0, hzpp, w, y);
      ctx.strokeStyle = this.css('--warn') || '#f5a524';
      ctx.globalAlpha = 0.75;
      ctx.stroke();
      ctx.globalAlpha = 1;
    }
    const line = this.shown ?? this.last;
    if (line) {
      ctx.beginPath();
      this.tracePath(ctx, line, this.lastF0, this.lastHzpp, f0, hzpp, w, y);
      ctx.strokeStyle = this.colors.trace;
      ctx.lineWidth = 1;
      ctx.stroke();
      ctx.lineTo(w, h);
      ctx.lineTo(0, h);
      ctx.closePath();
      ctx.fillStyle = this.colors.fill;
      ctx.fill();
    }
    // Receivers: the passband (fill and edges), the carrier line and a tag with its name, mode and width; on the
    // overview, the other panes' spans and a flag per receiver.
    this.tags = [];
    if (this.overview) this.overviewMarks(ctx, f0, hzpp, w, h);
    else for (const r of this.rxs) this.passband(ctx, r, f0, hzpp, w, h, true);
    // The transmitter: its band as a bar along the top, its edges dashed and its dial solid, as a receiver's; red on air, amber where it can't.
    if (this.tx) {
      const t = this.tx;
      const x0 = (t.lo - f0) / hzpp + 0.5;
      const x1 = (t.hi - f0) / hzpp + 0.5;
      const xc = Math.round((t.freq - f0) / hzpp + 0.5) + 0.5;
      if (x1 >= 0 && x0 <= w) {
        const col = t.keyed ? this.css('--tx') || '#e5484d' : t.refused ? this.css('--warn') || '#f5a524' : this.css('--text-2');
        this.fillFromDial(ctx, x0, x1, xc, h, col, t.keyed ? 0.22 : 0.1);
        ctx.fillStyle = col;
        ctx.fillRect(x0, 0, Math.max(2, x1 - x0), 3);
        ctx.strokeStyle = col;
        // (off the air, not over the dial of the receiver it goes with)
        if (t.keyed || !this.rxs.some((r) => Math.abs(r.freq - t.freq) < hzpp)) this.upright(ctx, xc, h, 1, []);
        // Its edges, so the transmitted bandwidth reads at a glance.
        ctx.globalAlpha = 0.9;
        for (const x of [x0, x1]) this.upright(ctx, Math.round(x) + 0.5, h, 1, EDGE_DASH);
        ctx.globalAlpha = 1;
        ctx.font = `600 10px "IBM Plex Mono", ui-monospace, monospace`;
        const bw = t.hi - t.lo;
        const tag = `TX ${bw >= 1000 ? `${+(bw / 1000).toFixed(1)}k` : `${Math.round(bw)}`}`;
        if (!this.overview) ctx.fillText(tag, Math.min(w - ctx.measureText(tag).width - 2, Math.max(2, x1 + 3)), 14);
      }
    }
    this.drawSpots(ctx, f0, hzpp, w, h);
    if (this.marked?.over === 'trace') this.marked = null;
    if (this.marks.length && h > 40) {
      // (over the receivers' tags at the foot, in the room the spots leave; the overview has its flags: ticks alone)
      const foot = h - 19;
      const spotFoot = this.placed.reduce((y, p) => Math.max(y, this.markTop + (p.row + 1) * SPOT_ROW), this.markTop);
      const rows = this.overview ? 0 : Math.max(0, Math.min(3, Math.floor((h * 0.3) / MARK_ROW), Math.floor((foot - 6 - spotFoot) / MARK_ROW)));
      this.drawMarks(ctx, f0, hzpp, w, 'trace', foot, rows, -1, [0, h]);
    }
    if (this.cursorX !== null) {
      ctx.strokeStyle = this.colors.text;
      ctx.setLineDash([2, 3]);
      ctx.beginPath();
      ctx.moveTo(Math.round(this.cursorX) + 0.5, 0);
      ctx.lineTo(Math.round(this.cursorX) + 0.5, h);
      ctx.stroke();
      ctx.setLineDash([]);
    }
  }

  /** Spots: a label (the call, and its split) in the first free row from the top, a tick from it down to the spot's frequency's
   * place on the row's foot. Rows: as many as a third of the spectrum's height holds (at least one). */
  private drawSpots(ctx: CanvasRenderingContext2D, f0: number, hzpp: number, w: number, h: number): void {
    if (!this.spots.length) {
      this.placed = [];
      return;
    }
    ctx.font = `600 10px "IBM Plex Mono", ui-monospace, monospace`;
    const rows = Math.max(1, Math.floor((h / 3 - SPOT_OVER) / SPOT_ROW));
    const here: Spot[] = [];
    this.spotOrig.clear();
    for (const s of this.spots) {
      const f = this.spotAt(s.hz);
      if (f === null) continue;
      const c = f === s.hz ? s : { ...s, hz: f };
      this.spotOrig.set(c, s);
      here.push(c);
    }
    this.placed = layout(here, f0, hzpp, w, rows, (s) => this.callWidth(ctx, labelOf(this.spotOrig.get(s) ?? s)) + 8);
    const now = Date.now();
    ctx.textBaseline = 'middle';
    const cols: Record<string, string> = {};
    for (const p of this.placed) {
      const s = p.spot;
      const y = this.markTop + p.row * SPOT_ROW;
      const col = this.spotColour(this.spotOrig.get(s) ?? s) ?? argbCss(s.argb) ?? (cols[s.source] ??= this.css(`--spot-${s.source}`) || this.colors.accent);
      // (older spots fade, to a floor)
      const fade = Math.max(0.45, 1 - (now - s.timeMs) / (30 * 60_000)) * this.spotAlpha(this.spotOrig.get(s) ?? s);
      if (fade <= 0) continue;
      ctx.globalAlpha = fade;
      ctx.fillStyle = col;
      ctx.fillRect(Math.round(p.at) - 0.5, y + SPOT_ROW - 3, 1, 3 + (rows - 1 - p.row) * SPOT_ROW + 4);
      ctx.fillStyle = 'rgba(10,12,14,0.78)';
      ctx.fillRect(p.x, y, p.w, SPOT_ROW - 3);
      ctx.strokeStyle = col;
      ctx.strokeRect(p.x + 0.5, y + 0.5, p.w - 1, SPOT_ROW - 4);
      const mark = this.spotMark(this.spotOrig.get(s) ?? s);
      if (mark) {
        ctx.fillStyle = mark;
        ctx.fillRect(p.x + 1, y + 1, 2, SPOT_ROW - 5);
      }
      ctx.fillStyle = col;
      ctx.fillText(labelOf(this.spotOrig.get(s) ?? s), p.x + 4, y + (SPOT_ROW - 3) / 2 + 0.5);
    }
    ctx.globalAlpha = 1;
  }

  /** The bookmarks' markers: a tick at each one's frequency along a line at `foot`, a label over it (`dir` −1; under
   * it 1) in up to `rows` rows, those with no room for one a tick alone; the one under the pointer with its filter's
   * width shaded over `span` (y). */
  private drawMarks(ctx: CanvasRenderingContext2D, f0: number, hzpp: number, w: number, over: 'trace' | 'wf', foot: number, rows: number, dir: 1 | -1, span: [number, number]): void {
    ctx.font = `600 10px "IBM Plex Sans", system-ui, sans-serif`;
    ctx.textBaseline = 'middle';
    const rowTop = (r: number) => (dir < 0 ? foot - 6 - (r + 1) * MARK_ROW : foot + 6 + r * MARK_ROW);
    const placed = layoutMarks(this.marks, f0, hzpp, w, rows, (m) => this.markWidth(ctx, m.name));
    this.marked = { placed, over, foot, rowTop };
    const under = this.drag || this.grab ? null : this.markUnder();
    const on = under && placed.find((p) => p.mark === under);
    if (on?.mark.band) this.markBand(ctx, on.mark, f0, hzpp, span);
    // (the one pointed at last, over the rest)
    for (const p of on ? [...placed.filter((q) => q !== on), on] : placed) {
      const x = Math.round(p.at);
      ctx.fillStyle = p.mark.colour;
      ctx.globalAlpha = p === on ? 1 : 0.9;
      // the tick: a small flag on the line, and a stalk to its label
      ctx.beginPath();
      ctx.moveTo(x - 4, foot + 5 * dir);
      ctx.lineTo(x + 4, foot + 5 * dir);
      ctx.lineTo(x, foot);
      ctx.closePath();
      ctx.fill();
      if (!p.label) continue;
      const y = rowTop(p.label.row);
      const [a, b] = dir < 0 ? [y + MARK_ROW - 2, foot - 5] : [foot + 5, y];
      ctx.fillRect(x - 0.5, a, 1, Math.max(0, b - a));
      ctx.fillStyle = p === on ? '#1d2329' : 'rgba(10,12,14,0.82)';
      ctx.fillRect(p.label.x, y, p.label.w, MARK_ROW - 2);
      ctx.strokeStyle = p.mark.colour;
      ctx.strokeRect(Math.round(p.label.x) + 0.5, y + 0.5, Math.round(p.label.w) - 1, MARK_ROW - 3);
      // (the ribbon: a bookmark's, not a spot's, whatever its colour)
      const rx = Math.round(p.label.x) + 4;
      ctx.fillStyle = p.mark.colour;
      ctx.beginPath();
      ctx.moveTo(rx, y + 3);
      ctx.lineTo(rx + 5, y + 3);
      ctx.lineTo(rx + 5, y + 10);
      ctx.lineTo(rx + 2.5, y + 7.5);
      ctx.lineTo(rx, y + 10);
      ctx.closePath();
      ctx.fill();
      ctx.fillStyle = '#e6e9ec';
      ctx.fillText(bookmarkLabel(p.mark.name), rx + 8, y + (MARK_ROW - 2) / 2 + 0.5);
    }
    ctx.globalAlpha = 1;
  }

  /** A bookmark's filter: its width shaded in its colour, its edges dashed. */
  private markBand(ctx: CanvasRenderingContext2D, m: Mark, f0: number, hzpp: number, [y0, y1]: [number, number]): void {
    if (!m.band) return;
    const [a, b] = m.band.map((hz) => (hz - f0) / hzpp + 0.5) as [number, number];
    ctx.fillStyle = m.colour;
    ctx.globalAlpha = 0.18;
    ctx.fillRect(a, y0, Math.max(1, b - a), y1 - y0);
    ctx.globalAlpha = 0.9;
    for (const x of [a, b]) for (let y = y0; y < y1; y += 6) ctx.fillRect(Math.round(x), y, 1, 3);
    ctx.globalAlpha = 1;
  }

  private markWidths = new Map<string, number>();
  private markWidth(ctx: CanvasRenderingContext2D, name: string): number {
    let v = this.markWidths.get(name);
    if (v === undefined) {
      if (this.markWidths.size > 5000) this.markWidths.clear();
      this.markWidths.set(name, (v = Math.ceil(ctx.measureText(bookmarkLabel(name)).width) + 16));
    }
    return v;
  }

  /** A line (first pixel at `lf0`, `lhzpp` apart) as a path across the display: each display pixel its line pixels'
   * peak. */
  private tracePath(ctx: CanvasRenderingContext2D, line: Float32Array, lf0: number, lhzpp: number, f0: number, hzpp: number, w: number, y: (db: number) => number): void {
    let started = false;
    for (let x = 0; x < w; x++) {
      // The display pixel covers [a, b) in line pixels.
      const a = (f0 + (x - 0.5) * hzpp - lf0) / lhzpp;
      const b = (f0 + (x + 0.5) * hzpp - lf0) / lhzpp;
      let i0 = Math.max(0, Math.round(a));
      const i1 = Math.min(line.length - 1, Math.max(i0, Math.round(b) - 1));
      if (i0 >= line.length || b < -0.5) continue;
      let v = line[i0]!;
      for (i0++; i0 <= i1; i0++) v = Math.max(v, line[i0]!);
      const yy = y(v);
      if (started) ctx.lineTo(x + 0.5, yy);
      else {
        ctx.moveTo(x + 0.5, yy);
        started = true;
      }
    }
  }

  /** The overview's marks: each other pane's span shaded and labelled along the top (the focused one brighter),
   * then each receiver as a line and a flag (its letter and frequency), the flags stacked so none hides another. */
  private overviewMarks(ctx: CanvasRenderingContext2D, f0: number, hzpp: number, w: number, h: number): void {
    const accent = this.colors.accent;
    ctx.font = `600 10px "IBM Plex Mono", ui-monospace, monospace`;
    ctx.textBaseline = 'middle';
    for (const g of this.regionsOf()) {
      const x0 = Math.max(0, (g.lo - f0) / hzpp);
      const x1 = Math.min(w, (g.hi - f0) / hzpp);
      if (x1 < 0 || x0 > w) continue;
      const pw = Math.max(2, x1 - x0);
      ctx.fillStyle = accent;
      ctx.globalAlpha = g.focused ? 0.16 : 0.08;
      ctx.fillRect(x0, 0, pw, h);
      ctx.globalAlpha = g.focused ? 0.9 : 0.5;
      ctx.fillRect(x0, 0, pw, 2);
      ctx.fillRect(x0, h - 2, pw, 2);
      ctx.globalAlpha = g.focused ? 1 : 0.7;
      ctx.fillText(g.label, Math.min(w - ctx.measureText(g.label).width - 2, x0 + 3), 9);
    }
    ctx.globalAlpha = 1;
    const rows: number[] = [];
    const mhz = (hz: number) => ((hz + this.offsetAt(hz)) / 1e6).toFixed(3);
    const flags: { x: number | null; text: string; col: string; strong: boolean; id?: number }[] = this.rxs.map((r) => {
      // (its tag reads "A USB 2.7k", or "USB 2.7k" with one receiver: the letter, then the mode)
      const t = (r.label ?? '').split(' ');
      const letter = t[0]?.length === 1 ? t[0] : '';
      const mode = (letter ? t[1] : t[0]) ?? '';
      return { x: markX(Math.round((r.freq - f0) / hzpp + 0.5) + 0.5, w), text: [letter, mhz(r.freq), mode].filter(Boolean).join(' '), col: r.selected ? accent : this.css('--text-2'), strong: r.selected, id: r.id };
    });
    // The transmitter too (red on air, amber where it can't): its own flag.
    if (this.tx) {
      const t = this.tx;
      flags.push({ x: markX(Math.round((t.freq - f0) / hzpp + 0.5) + 0.5, w), text: `TX ${mhz(t.freq)}`, col: t.keyed ? this.css('--tx') || '#e5484d' : t.refused ? this.css('--warn') || '#f5a524' : this.css('--text-2'), strong: t.keyed });
    }
    const shown = flags.filter((f): f is (typeof flags)[number] & { x: number } => f.x !== null).sort((a, b) => a.x - b.x);
    for (const { x, text, col, strong, id } of shown) {
      const tw = ctx.measureText(text).width + 8;
      const fx = Math.min(w - tw, x);
      let row = rows.findIndex((end) => end < fx);
      if (row < 0) row = rows.length;
      rows[row] = fx + tw + 2;
      const y = this.markTop + row * 15;
      if (id !== undefined) this.tags.push({ id, x0: fx, x1: fx + tw, y0: y, y1: y + 14 });
      ctx.strokeStyle = col;
      ctx.globalAlpha = strong ? 1 : 0.7;
      ctx.beginPath();
      ctx.moveTo(x, y);
      ctx.lineTo(x, h);
      ctx.stroke();
      ctx.globalAlpha = 1;
      ctx.fillStyle = this.css('--bg-1');
      ctx.fillRect(fx, y, tw, 14);
      ctx.strokeRect(Math.round(fx) + 0.5, y + 0.5, Math.round(tw) - 1, 13);
      ctx.fillStyle = col;
      ctx.fillText(text, fx + 4, y + 7.5);
    }
  }

  /** A passband's fill, between its edges' pixels: strongest at the dial and fading away from it, so the side of the
   * dial it's on shows (LSB to the left, USB to the right, both for the symmetric modes). */
  private fillFromDial(ctx: CanvasRenderingContext2D, x0: number, x1: number, xc: number, h: number, col: string, alpha: number): void {
    const w = Math.max(1, x1 - x0);
    const [cr, cg, cb] = hexRgb(col).map((v) => Math.round(v * 255));
    const g = ctx.createLinearGradient(x0, 0, x0 + w, 0);
    for (const [at, k] of dialFade(x0, x1, xc)) g.addColorStop(at, `rgba(${cr},${cg},${cb},${(alpha * k).toFixed(3)})`);
    ctx.fillStyle = g;
    ctx.fillRect(x0, 0, w, h);
  }

  /** A line down the canvas at pixel `x`: an edge's dashed, a dial's solid. */
  private upright(ctx: CanvasRenderingContext2D, x: number, h: number, width: number, dash: number[]): void {
    ctx.setLineDash(dash);
    ctx.beginPath();
    ctx.moveTo(x, 0);
    ctx.lineTo(x, h);
    if (this.edged && ctx !== this.trace) {
      const col = ctx.strokeStyle;
      ctx.strokeStyle = '#000';
      ctx.lineWidth = width + 2;
      ctx.stroke();
      ctx.strokeStyle = col;
    }
    ctx.lineWidth = width;
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.lineWidth = 1;
  }

  /** A receiver's passband: a fill, its edges dashed, and its dial solid (so the sideband reads from the lines); on
   * the spectrum also its tag. */
  private passband(ctx: CanvasRenderingContext2D, r: RxMark, f0: number, hzpp: number, w: number, h: number, trace: boolean): void {
    const x0 = (r.lo - f0) / hzpp + 0.5;
    const x1 = (r.hi - f0) / hzpp + 0.5;
    if (x1 < 0 || x0 > w) return;
    const col = r.selected ? this.colors.accent : this.css('--text-2');
    const xc = Math.round((r.freq - f0) / hzpp + 0.5) + 0.5;
    this.fillFromDial(ctx, x0, x1, xc, h, col, r.selected ? (trace ? 0.16 : 0.1) : trace ? 0.08 : 0.05);
    ctx.strokeStyle = col;
    ctx.globalAlpha = r.selected ? 0.8 : 0.5;
    for (const x of [x0, x1]) this.upright(ctx, Math.round(x) + 0.5, h, 1, EDGE_DASH);
    ctx.globalAlpha = 1;
    this.notchMarks(ctx, r, f0, hzpp, h, trace);
    ctx.strokeStyle = col;
    // (down the waterfall thinner, and for CW dotted: the signal it's on is a trace under it)
    ctx.globalAlpha = (r.selected ? 1 : 0.6) * (trace ? 1 : 0.7);
    if (trace) this.upright(ctx, r.selected ? Math.round(xc) : xc, h, r.selected ? 2 : 1, []);
    else this.upright(ctx, xc, h, 1, r.zero ? [2, 4] : []);
    ctx.globalAlpha = 1;
    if (!trace) return;
    if (r.label) {
      ctx.font = `600 10px "IBM Plex Mono", ui-monospace, monospace`;
      const tw = ctx.measureText(r.label).width + 8;
      const x = Math.min(w - tw - 1, Math.max(1, (x0 + x1) / 2 - tw / 2));
      this.tags.push({ id: r.id, x0: x, x1: x + tw, y0: h - 16, y1: h - 2 });
      ctx.fillStyle = this.css('--bg-1');
      ctx.globalAlpha = 0.85;
      ctx.fillRect(x, h - 16, tw, 14);
      ctx.globalAlpha = 1;
      ctx.strokeStyle = col;
      ctx.strokeRect(Math.round(x) + 0.5, h - 15.5, Math.round(tw) - 1, 13);
      ctx.fillStyle = col;
      ctx.textBaseline = 'middle';
      ctx.fillText(r.label, x + 4, h - 9);
    }
  }

  /** A receiver's notches: a dark cut through its passband as wide as the notch (3 px at least), an amber line at
   * the centre (dashed while it, or the notches as a whole, are off) and, on the trace, a tab at the top to aim at. */
  private notchMarks(ctx: CanvasRenderingContext2D, r: RxMark, f0: number, hzpp: number, h: number, trace: boolean): void {
    if (!r.notches?.length) return;
    const amber = this.css('--warn');
    for (const n of r.notches) {
      if (n.hz < r.lo - n.width || n.hz > r.hi + n.width) continue;
      const active = n.on && !!r.notchesOn;
      const xc = (n.hz - f0) / hzpp + 0.5;
      const wpx = Math.max(3, n.width / hzpp);
      ctx.globalAlpha = (active ? 0.5 : 0.2) * (r.selected ? 1 : 0.6);
      ctx.fillStyle = this.css('--bg-0');
      ctx.fillRect(xc - wpx / 2, 0, wpx, h);
      ctx.globalAlpha = r.selected ? 0.95 : 0.5;
      ctx.strokeStyle = amber;
      ctx.setLineDash(active ? [] : [2, 3]);
      ctx.beginPath();
      ctx.moveTo(Math.round(xc) + 0.5, trace ? 8 : 0);
      ctx.lineTo(Math.round(xc) + 0.5, h);
      ctx.stroke();
      ctx.setLineDash([]);
      if (trace) {
        // The tab: a small downward triangle, the handle.
        ctx.fillStyle = amber;
        ctx.beginPath();
        ctx.moveTo(xc - 5, 0);
        ctx.lineTo(xc + 5, 0);
        ctx.lineTo(xc, 8);
        ctx.closePath();
        ctx.fill();
      }
      ctx.globalAlpha = 1;
    }
  }

  /** Over the waterfall: the receivers' and the transmitter's passbands, so the bandwidths read there too (on the 3D
   * view, along its surface; on the heat map below it in 2D+3D, from the seam down). */
  private drawOverlay(f0: number, hzpp: number, w: number): void {
    const c = this.ovCanvas;
    if (!c) return;
    const ctx = (this.ov ??= c.getContext('2d')!);
    const [, all] = this.fit(c, ctx);
    const { surf, ruler, heat: h } = W3.wfSplit(this.wfView, all);
    if (surf > 0) this.surfaceMarks(ctx, f0, hzpp, w, surf);
    this.ftPlaced = [];
    // (the waterfall alone: the bookmarks' markers on it, along the 3D view's front edge or down from the heat map's top)
    const alone = this.marks.length > 0 && sizeOf(this.traceCanvas).h < 2;
    if (!alone && this.marked?.over === 'wf') this.marked = null;
    if (alone && surf > 0) this.drawMarks(ctx, f0, hzpp, w, 'wf', surf - 1, 2, -1, [0, all]);
    if (ruler > 0) {
      // The frequency scale where the surface's front edge (as wide as the scale) meets the heat map, or at its foot.
      ctx.save();
      ctx.translate(0, surf);
      ctx.fillStyle = this.css('--bg-1');
      ctx.fillRect(0, 0, w, ruler);
      ctx.strokeStyle = this.colors.grid;
      ctx.beginPath();
      ctx.moveTo(0, 0.5);
      ctx.lineTo(w, 0.5);
      ctx.stroke();
      this.scaleTicks(ctx, f0, hzpp, w);
      ctx.restore();
    }
    if (h <= 0) return;
    const top = surf + ruler;
    ctx.save();
    if (top > 0) {
      ctx.translate(0, top);
      ctx.beginPath();
      ctx.rect(0, 0, w, h);
      ctx.clip();
    }
    this.drawHeatMarks(ctx, f0, hzpp, w, h);
    ctx.restore();
    if (alone && surf <= 0) this.drawMarks(ctx, f0, hzpp, w, 'wf', 1, 2, 1, [0, all]);
    // (a marker over the spectrum pointed at: its filter down the waterfall too)
    const on = this.marked?.over === 'trace' && !this.drag && !this.grab ? this.markUnder() : null;
    if (on) this.markBand(ctx, on, f0, hzpp, [top, all]);
    if (top > 0) for (const p of this.ftPlaced) p.y += top;
  }

  private drawHeatMarks(ctx: CanvasRenderingContext2D, f0: number, hzpp: number, w: number, h: number): void {
    for (const r of this.rxs) this.passband(ctx, r, f0, hzpp, w, h, false);
    // Key-down spans (the receiver heard the transmitter then): a bar down the left edge, lines at key-on and -off.
    ctx.fillStyle = this.css('--tx');
    let run = -1;
    for (let age = 0; age <= Math.min(h, KEY_ROWS - 1); age++) {
      const k = age < Math.min(h, KEY_ROWS - 1) && this.keyRows[(this.keyHead - age + KEY_ROWS) % KEY_ROWS] === 1;
      if (k && run < 0) run = age;
      if (!k && run >= 0) {
        ctx.globalAlpha = 0.9;
        ctx.fillRect(0, run, 4, age - run);
        ctx.globalAlpha = 0.55;
        if (run > 0) ctx.fillRect(0, run, w, 1);
        ctx.fillRect(0, age - 1, w, 1);
        run = -1;
      }
    }
    ctx.globalAlpha = 1;
    if (this.timeMarks) this.drawTimeMarks(ctx, w, h);
    this.drawFtCalls(ctx, f0, hzpp, w, h);
    const t = this.tx;
    if (t) {
      const x0 = (t.lo - f0) / hzpp + 0.5;
      const x1 = (t.hi - f0) / hzpp + 0.5;
      if (x1 >= 0 && x0 <= w) {
        ctx.fillStyle = t.keyed ? this.css('--tx') : t.refused ? this.css('--warn') : this.css('--text-2');
        ctx.globalAlpha = t.keyed ? 0.9 : 0.45;
        ctx.setLineDash([]);
        for (const x of [x0, x1]) {
          if (this.edged) {
            const col: string | CanvasGradient | CanvasPattern = ctx.fillStyle;
            ctx.fillStyle = '#000';
            for (let y = 0; y < h; y += 8) ctx.fillRect(Math.round(x) - 1.5, y, 3, 4);
            ctx.fillStyle = col;
          }
          for (let y = 0; y < h; y += 8) ctx.fillRect(Math.round(x) - 0.5, y, 1, 4);
        }
        ctx.globalAlpha = 1;
      }
    }
  }
  private ov: CanvasRenderingContext2D | null = null;

  /** On the 3D view (`h` high): the receivers' and the transmitter's passbands along the surface, each line at the
   * ground and at a full ridge's crest (a signal inside the passband is drawn between them); over the surface, not
   * behind its ridges, so a dial isn't hidden by the signal it's on. The time marks down the right edge, key-down spans
   * down the left. */
  private surfaceMarks(ctx: CanvasRenderingContext2D, f0: number, hzpp: number, w: number, h: number): void {
    const ridge = W3.ridgeOf(this.height);
    const unit = (hz: number) => ((hz - f0) / hzpp + 0.5) / w;
    const at = (u: number, d: number): [number, number] => {
      const p = W3.project(u, d);
      return [p.x * w, p.y * h];
    };
    const line = (u: number, col: string, alpha: number, dash: number[]) => {
      if (!(u >= 0 && u <= 1)) return;
      ctx.beginPath();
      for (const lift of [0, 1]) {
        const e = W3.edgeLine(u, lift, ridge);
        ctx.moveTo(e.x0 * w, e.y0 * h);
        ctx.lineTo(e.x1 * w, e.y1 * h);
      }
      ctx.setLineDash(dash);
      // (a dark halo under it: readable over bright ridges)
      ctx.globalAlpha = alpha * 0.6;
      ctx.lineWidth = 3;
      ctx.strokeStyle = '#000';
      ctx.stroke();
      ctx.globalAlpha = alpha;
      ctx.lineWidth = 1;
      ctx.strokeStyle = col;
      ctx.stroke();
      ctx.setLineDash([]);
    };
    const ground = (u0: number, u1: number, col: string, alpha: number) => {
      const a = Math.max(0, u0);
      const b = Math.min(1, u1);
      if (b <= a) return;
      ctx.beginPath();
      ctx.moveTo(...at(a, 0));
      ctx.lineTo(...at(b, 0));
      ctx.lineTo(...at(b, 1));
      ctx.lineTo(...at(a, 1));
      ctx.closePath();
      ctx.fillStyle = col;
      ctx.globalAlpha = alpha;
      ctx.fill();
    };
    for (const r of this.rxs) {
      const u0 = unit(r.lo);
      const u1 = unit(r.hi);
      if (u1 < 0 || u0 > 1) continue;
      const col = r.selected ? this.colors.accent : this.css('--text-2');
      ground(u0, u1, col, r.selected ? 0.1 : 0.05);
      for (const u of [u0, u1]) line(u, col, r.selected ? 0.8 : 0.5, EDGE_DASH);
      line(unit(r.freq), col, r.selected ? 0.9 : 0.5, r.zero ? [2, 4] : []);
    }
    const t = this.tx;
    if (t) {
      const col = t.keyed ? this.css('--tx') : t.refused ? this.css('--warn') : this.css('--text-2');
      for (const hz of [t.lo, t.hi]) line(unit(hz), col, t.keyed ? 0.9 : 0.45, [4, 4]);
    }
    ctx.globalAlpha = 1;
    // When each line came (ms since the epoch, newest first) and its depth.
    const span = this.depthS * 1000;
    const when = (age: number) => this.timeRows[(this.keyHead - age + KEY_ROWS) % KEY_ROWS]!;
    const now = when(0);
    const rows = Math.min(KEY_ROWS - 1, this.wf.filled);
    if (!now || rows < 2) return;
    let last = 1;
    while (last < rows - 1 && when(last + 1) && now - when(last + 1) <= span) last++;
    const depth = (age: number) => (now - when(age)) / span;
    // Key-down spans: a bar along the left edge.
    ctx.strokeStyle = this.css('--tx');
    ctx.lineWidth = 3;
    ctx.globalAlpha = 0.9;
    let run = -1;
    for (let age = 0; age <= last + 1; age++) {
      const k = age <= last && this.keyRows[(this.keyHead - age + KEY_ROWS) % KEY_ROWS] === 1;
      if (k && run < 0) run = age;
      if (!k && run >= 0) {
        ctx.beginPath();
        ctx.moveTo(...at(0, depth(run)));
        ctx.lineTo(...at(0, depth(age - 1)));
        ctx.stroke();
        run = -1;
      }
    }
    ctx.lineWidth = 1;
    ctx.globalAlpha = 1;
    if (!this.timeMarks) return;
    const every = W3.surfaceMarkStep(this.depthS);
    const ms = every * 1000;
    ctx.font = `500 10px "IBM Plex Mono", ui-monospace, monospace`;
    ctx.textBaseline = 'bottom';
    ctx.textAlign = 'right';
    for (let age = 1; age <= last; age++) {
      const newer = when(age - 1);
      const t0 = when(age);
      if (Math.floor(newer / ms) === Math.floor(t0 / ms)) continue;
      const [x, y] = at(1, depth(age));
      const label = markLabel(Math.floor(newer / ms) * ms, every);
      const tw = ctx.measureText(label).width;
      ctx.globalAlpha = 0.65;
      ctx.fillStyle = this.css('--bg-0') || '#000';
      ctx.fillRect(x - tw - 14, y - 12, tw + 8, 12);
      ctx.globalAlpha = 0.85;
      ctx.fillStyle = this.css('--text-2') || '#aaa';
      ctx.fillRect(x - 6, y, 8, 1);
      ctx.fillText(label, x - 10, y);
    }
    ctx.globalAlpha = 1;
    ctx.textAlign = 'left';
    ctx.textBaseline = 'alphabetic';
  }

  /** FT calls: each slot's decodes labelled at the top of the slot's rows, at their frequencies, in up to three rows
   * (the weakest left out where they'd overlap); a CQ green, a call to this station red. */
  private drawFtCalls(ctx: CanvasRenderingContext2D, f0: number, hzpp: number, w: number, h: number): void {
    this.ftPlaced = [];
    if (!this.ftCalls.length) return;
    const rows = Math.min(h, KEY_ROWS - 1, this.wf.filled);
    const at = (age: number) => this.timeRows[(this.keyHead - age + KEY_ROWS) % KEY_ROWS]!;
    const slots = new Map<string, FtCall[]>();
    for (const c of this.ftCalls) {
      const k = `${c.periodMs}|${c.periodLen}`;
      const g = slots.get(k);
      if (g) g.push(c);
      else slots.set(k, [c]);
    }
    ctx.font = `600 10px "IBM Plex Mono", ui-monospace, monospace`;
    ctx.textBaseline = 'middle';
    const width = (c: FtCall) => {
      let v = this.ftWidths.get(c.call);
      if (v === undefined) {
        v = Math.ceil(ctx.measureText(c.call).width) + 6;
        this.ftWidths.set(c.call, v);
      }
      return v;
    };
    const colours = { me: [this.css('--tx') || '#d0453a', '#fff'], cq: [this.css('--ok') || '#4cb860', '#08130b'], other: ['rgba(10, 14, 18, 0.72)', this.css('--text-1') || '#ddd'] };
    for (const group of slots.values()) {
      const span = slotRows(group[0]!.periodMs, group[0]!.periodLen, rows, at);
      if (!span) continue;
      const [top, bottom] = span;
      const placed = layoutSlot(group, (c) => (c.rf - f0) / hzpp, width, top + 2, layersFor(bottom - top - 2), w);
      for (const p of placed) {
        if (p.y > h) continue;
        const [bg, fg] = colours[p.c.kind];
        ctx.globalAlpha = 0.92;
        ctx.fillStyle = bg!;
        ctx.fillRect(p.x, p.y, p.w, p.h);
        ctx.globalAlpha = 1;
        ctx.fillStyle = fg!;
        ctx.fillText(p.c.call, p.x + 3, p.y + p.h / 2 + 0.5);
        this.ftPlaced.push(p);
      }
    }
    ctx.textBaseline = 'alphabetic';
  }

  /** Down the waterfall's right edge: a tick and the local time where each mark's minute (or second) begins. */
  private drawTimeMarks(ctx: CanvasRenderingContext2D, w: number, h: number): void {
    // (only over rows the waterfall still shows: it starts again on a new line width)
    const rows = Math.min(h, KEY_ROWS - 1, this.wf.filled);
    const at = (age: number) => this.timeRows[(this.keyHead - age + KEY_ROWS) % KEY_ROWS]!;
    let last = rows - 1;
    while (last > 0 && at(last) === 0) last--;
    if (last < 2 || at(0) === 0) return;
    // The line rate over the newest rows (up to 10 s of them: an old pause doesn't count), the spacing held
    // against jitter.
    let n = 1;
    while (n < last && at(0) - at(n + 1) <= 10_000) n++;
    this.markEveryS = markStep((n * 1000) / Math.max(1, at(0) - at(n)), this.markEveryS);
    const every = this.markEveryS;
    ctx.font = `500 10px "IBM Plex Mono", ui-monospace, monospace`;
    ctx.textBaseline = 'bottom';
    ctx.textAlign = 'right';
    const ms = every * 1000;
    for (let age = 1; age <= last; age++) {
      const newer = at(age - 1);
      const t = at(age);
      if (t === 0 || Math.floor(newer / ms) === Math.floor(t / ms)) continue;
      // The mark is where the newer row crossed it (rows grow downward with age).
      const yy = age - 0.5;
      const label = markLabel(Math.floor(newer / ms) * ms, every);
      const tw = ctx.measureText(label).width;
      ctx.globalAlpha = 0.65;
      ctx.fillStyle = this.css('--bg-0') || '#000';
      ctx.fillRect(w - tw - 12, yy - 12, tw + 8, 12);
      ctx.globalAlpha = 0.85;
      ctx.fillStyle = this.css('--text-2') || '#aaa';
      ctx.fillRect(w - 10, yy, 10, 1);
      ctx.fillText(label, w - 8, yy);
    }
    ctx.globalAlpha = 1;
    ctx.textAlign = 'left';
    ctx.textBaseline = 'alphabetic';
  }

  /** The scale's ticks and frequencies across `w`, down from the top (the pane's scale, and the one on the 3D waterfall);
   * its first and last frequency. */
  private scaleTicks(ctx: CanvasRenderingContext2D, f0: number, hzpp: number, w: number): { first: number; last: number } {
    const first = f0 - hzpp / 2;
    Scale.drawFreqTicks(ctx, first, hzpp, w, this.colors.grid, this.offsetAt);
    return { first, last: first + w * hzpp };
  }

  private drawScale(f0: number, hzpp: number, w: number): void {
    const ctx = this.scale;
    const [, h] = this.fit(this.scaleCanvas, ctx);
    const { first, last } = this.scaleTicks(ctx, f0, hzpp, w);
    ctx.strokeStyle = this.colors.grid;
    ctx.beginPath();
    ctx.moveTo(0, h - 0.5);
    ctx.lineTo(w, h - 0.5);
    ctx.stroke();
    // The band plan: each segment's kind in colour, dimmed where this radio may not transmit.
    // (not under a transverter's RF: the IF's band plan isn't the RF's)
    const xv = this.offsetAt((first + last) / 2) !== 0;
    Scale.drawStrip(ctx, Scale.segmentStrip(xv ? [] : this.segments, this.txBands, first, hzpp, w), h - 1);
  }
}
