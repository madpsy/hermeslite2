// The waterfall in 3D: the same history drawn as a perspective surface, recent lines receding into the distance. The
// newest line spans the full width at the front; older ones recede up and inward into a narrower trapezoid, each filled
// down to the floor so nearer lines hide farther ones (the occlusion is what reads as depth, and why it doesn't replace
// the heat map: a strong recent signal hides what was behind it). A line's depth is how long ago it came over how far
// back the view reaches, both in seconds: no line rate to measure. The GPU draws it (waterfall.ts); here is the
// geometry, shared with the overlay (passbands on the surface) and the pointer (a click on the surface tunes to the
// frequency under it).

export type WfView = '2d' | '3d' | 'both';

/** The back line's width, a fraction of the front's. */
export const BACK_WIDTH = 0.6;
/** How far up the view the back line recedes, a fraction of its height. */
export const DEPTH_SPAN = 0.58;
/** The tallest front ridge at height 100 %, a fraction of the view's height. */
export const FRONT_RIDGE = 0.46;
/** How far a line fades toward the background with depth. */
export const HAZE = 0.16;
/** The back lines' brightness (before the haze): the far ones are lit less. */
export const MIN_DIM = 0.45;
/** How much brighter a ridge's crest is than its body. */
export const CREST_GAIN = 1.18;
/** dB above the ground that make a full-height ridge. Not the waterfall's colour range: on a busy band that's 70 dB
 * and a carrier 10 dB up would read flat. Only a line's ridge is really seen (the nearer lines hide its body), so the
 * height has to carry a weak signal: ~45 dB is a receiver's useful span on a quiet band. */
export const HEIGHT_SPAN_DB = 45;
/** The ground, dB above the measured noise floor (its 20th percentile): the noise stands on a flat plain, not on a
 * raised one. */
export const GROUND_DB = 3;
/** In 2D+3D, the surface's share of the height (above the heat map, the two newest lines meeting in the middle). Less
 * than half: the surface spends its top on the far, squashed lines; the heat map uses every pixel. */
export const BOTH_SPLIT = 0.45;

/** The depth setting: seconds of history from front to back. */
export const MIN_DEPTH_S = 1;
export const MAX_DEPTH_S = 30;
export const DEFAULT_DEPTH_S = 10;
/** The height setting, % of FRONT_RIDGE. */
export const MIN_HEIGHT = 25;
export const MAX_HEIGHT = 200;
export const DEFAULT_HEIGHT = 100;

/** Columns drawn across a view `pxW` device pixels wide: one a pixel, so a one-pixel carrier is a one-column ridge. */
export const MAX_COLS = 1024;
export function surfaceCols(pxW: number): number {
  const w = Math.round(Number(pxW) || 0);
  return Math.max(64, Math.min(MAX_COLS, w));
}

const clamp01 = (v: number) => (v < 0 ? 0 : v > 1 ? 1 : v);

/** The tallest front ridge for a height setting (%), a fraction of the view's height. */
export function ridgeOf(heightPct: number): number {
  const p = Number.isFinite(heightPct) ? Math.min(MAX_HEIGHT, Math.max(MIN_HEIGHT, heightPct)) : DEFAULT_HEIGHT;
  return (FRONT_RIDGE * p) / 100;
}

/** The narrowing with depth (0 front, newest; 1 back). The only thing that places a frequency: every overlay that
 * stays on the surface goes through it. */
export function depthScale(depth: number): number {
  return 1 - clamp01(depth) * (1 - BACK_WIDTH);
}

/** A line's depth: its age over the depth setting, 0 (newest) to beyond 1 (older than the view reaches). */
export function depthOf(now: number, at: number, spanS: number): number {
  if (!(spanS > 0)) return 0;
  return Math.max(0, (now - at) / spanS);
}

/** Frequency (0..1 across the view) and depth onto the view, y 0 at the top and 1 at the floor. */
export function project(freqUnit: number, depth: number): { x: number; y: number } {
  const d = clamp01(depth);
  return { x: 0.5 + (freqUnit - 0.5) * depthScale(d), y: 1 - d * DEPTH_SPAN };
}

/** A point on the view back to the frequency under it (freqUnit outside 0..1: beside the trapezoid). Resolved on the
 * ground plane, not the ridge tops: a ridge stands above its own baseline, and reading a tall signal as a nearer line
 * would make the frequency come out narrower; depth from y alone is exact on the plane and a line out at most on a peak.
 */
export function unproject(x: number, y: number): { freqUnit: number; depth: number } {
  const d = clamp01((1 - clamp01(y)) / DEPTH_SPAN);
  return { freqUnit: 0.5 + (x - 0.5) / depthScale(d), depth: d };
}

/** A constant frequency across the surface (front to back): `lift` 0 is the ground, 1 the crest of a full-height
 * ridge (`ridge`, a fraction of the height). Both straight and to the same vanishing point; a ridge at this frequency
 * is drawn between them, so a passband's edges drawn at both contain what's inside it. */
export function edgeLine(freqUnit: number, lift: number, ridge = FRONT_RIDGE): { x0: number; y0: number; x1: number; y1: number } {
  const f = project(freqUnit, 0);
  const b = project(freqUnit, 1);
  const l = clamp01(lift);
  return { x0: f.x, y0: f.y - l * ridge * depthScale(0), x1: b.x, y1: b.y - l * ridge * depthScale(1) };
}

/** A ridge's height above its baseline (0..1 of the view's height): from the ground, HEIGHT_SPAN_DB to full height,
 * linear (a curve that lifts weak signals lifts the noise too), shrinking with depth so the surface keeps one vanishing
 * point. */
export function ridgeHeight(db: number, ground: number, depth: number, ridge = FRONT_RIDGE): number {
  if (!Number.isFinite(db)) return 0;
  return clamp01((db - ground) / HEIGHT_SPAN_DB) * ridge * depthScale(depth);
}

/** The middle of three: a line's level against the lines either side of it, so a burst one line long (a crash, a
 * click) doesn't stand up as a wall across the surface. The shader's rule, here to be tested. */
export function median3(a: number, b: number, c: number): number {
  return Math.max(Math.min(a, b), Math.min(Math.max(a, b), c));
}

/** How many lines (newest first) are within `spanS` of the newest: what's drawn. `ageAt(age)` is when each came
 * (seconds), `count` how many there are. */
export function linesWithin(ageAt: (age: number) => number, count: number, spanS: number): number {
  if (count <= 0) return 0;
  const now = ageAt(0);
  let n = 1;
  while (n < count && now - ageAt(n) <= spanS) n++;
  return n;
}

/** The frequency scale's height (CSS px) where the 3D view meets the heat map (2D+3D) or the waterfall's foot (3D): the
 * pane's own scale's (.pan-scale), so the surface's front edge, as wide as the scale, reads against it. */
export const RULER_PX = 22;

/** Where each view is in a waterfall `h` high: the surface at the top (`surf` high), then a frequency scale (`ruler`
 * high: in 3D at the foot, in 2D+3D between the two), the heat map below it from there. */
export function wfSplit(view: WfView, h: number): { surf: number; ruler: number; heat: number } {
  if (view === '2d') return { surf: 0, ruler: 0, heat: h };
  const ruler = Math.max(0, Math.min(RULER_PX, h));
  if (view === '3d') return { surf: h - ruler, ruler, heat: 0 };
  const surf = Math.round((h - ruler) * BOTH_SPLIT);
  return { surf, ruler, heat: h - ruler - surf };
}

/** The frequency (0..1 across) under a point of a waterfall w x h: on the surface through its perspective, on the heat
 * map straight down; null beside the surface's trapezoid (no frequency there: a click does nothing, rather than tune to
 * the band's edge). */
export function unitAt(x: number, y: number, w: number, h: number, view: WfView): number | null {
  if (!(w > 0)) return null;
  const { surf } = wfSplit(view, h);
  if (surf > 0 && y < surf) {
    const u = unproject(x / w, y / surf).freqUnit;
    return u < 0 || u > 1 ? null : u;
  }
  return x / w;
}

/** The time marks' spacing on the surface (s): no more than six front to back. */
export function surfaceMarkStep(depthS: number): number {
  for (const s of [1, 2, 5, 10]) if (depthS / s <= 6) return s;
  return 10;
}
