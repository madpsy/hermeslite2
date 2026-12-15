// The Heard and Hearing maps' coverage looks (ui/coverage.ts draws them), beside their markers: grid squares (each 4-character square with a
// station in it, coloured by the best report there) and a heat map (the reports smoothed over the map: coloured by
// the nearby reports, weighted by distance; solid where there are stations, fading out where there are none). Only
// stations with a locator count: one placed by its country isn't anywhere in particular.


export type MapLook = 'markers' | 'squares' | 'heat';
export const LOOKS: [MapLook, string, string][] = [
  ['markers', 'Markers', 'A marker for each station'],
  ['squares', 'Squares', 'Each grid square with a station in it, coloured by the best report there'],
  ['heat', 'Heat map', 'The reports smoothed over the map: coloured by those nearby, solid where stations are, fading where none are'],
];

/** A station on a coverage look: its locator, and its report (dB; null: none). */
export interface CovPoint {
  call: string;
  grid: string;
  snr: number | null;
}

/** The colour scale's ends, dB: FT8's reports run from about −24 to +10 (stronger ones are the top colour). */
export const SNR_LO = -24;
export const SNR_HI = 10;
/** A perceptual scale (plasma's upper part: violet to yellow), bright enough on the dark map at its weak end. */
const STOPS: [number, number, number][] = [
  [84, 2, 163],
  [139, 10, 165],
  [185, 50, 137],
  [219, 92, 104],
  [244, 136, 73],
  [254, 188, 43],
  [240, 249, 33],
];
/** No report: grey. */
export const NO_REPORT = '#9aa0a6';

/** The colour for a report, [r, g, b]. */
export function covRgb(snr: number): [number, number, number] {
  const t = Math.max(0, Math.min(1, (snr - SNR_LO) / (SNR_HI - SNR_LO))) * (STOPS.length - 1);
  const i = Math.min(STOPS.length - 2, Math.floor(t));
  const f = t - i;
  const a = STOPS[i]!;
  const b = STOPS[i + 1]!;
  return [Math.round(a[0] + (b[0] - a[0]) * f), Math.round(a[1] + (b[1] - a[1]) * f), Math.round(a[2] + (b[2] - a[2]) * f)];
}
export const covColour = (snr: number | null) => (snr === null ? NO_REPORT : `rgb(${covRgb(snr).join(',')})`);
/** The key's gradient (CSS). */
export const COV_GRADIENT = `linear-gradient(90deg, ${STOPS.map((c, i) => `rgb(${c.join(',')}) ${Math.round((i / (STOPS.length - 1)) * 100)}%`).join(', ')})`;

/** The 4-character square of a locator, or ''. */
export function square(grid: string): string {
  const g = grid.trim().toUpperCase();
  return /^[A-R]{2}[0-9]{2}/.test(g) ? g.slice(0, 4) : '';
}

export interface Square {
  sq: string;
  /** Its stations, the best heard first. */
  calls: { call: string; snr: number | null }[];
  best: number | null;
}

/** The squares with stations in them (the best first), and how many stations had no locator. */
export function squaresOf(pts: readonly CovPoint[]): { squares: Square[]; unplaced: number } {
  const m = new Map<string, Square>();
  let unplaced = 0;
  for (const p of pts) {
    const sq = square(p.grid);
    if (!sq) {
      unplaced += 1;
      continue;
    }
    let s = m.get(sq);
    if (!s) m.set(sq, (s = { sq, calls: [], best: null }));
    s.calls.push({ call: p.call, snr: p.snr });
    if (p.snr !== null && (s.best === null || p.snr > s.best)) s.best = p.snr;
  }
  const by = (v: number | null) => v ?? -999;
  for (const s of m.values()) s.calls.sort((a, b) => by(b.snr) - by(a.snr));
  return { squares: [...m.values()].sort((a, b) => by(b.best) - by(a.best)), unplaced };
}

/** A station placed on the heat map: where (px), its spread (px) and its report. */
export interface HeatSpot {
  x: number;
  y: number;
  sigma: number;
  snr: number | null;
}

/** The heat field on a grid of `gw` × `gh` cells, `cell` px each: per cell, the stations' weights summed (`w`: each
 *  a Gaussian of its spread, 1 at its centre, nothing past 2.5 spreads), and the reports' weighted sum and the weight
 *  of those with one (`s`, `c`: their weighted mean is s / c). */
export function heatField(spots: readonly HeatSpot[], gw: number, gh: number, cell: number): { w: Float32Array; s: Float32Array; c: Float32Array } {
  const w = new Float32Array(gw * gh);
  const s = new Float32Array(gw * gh);
  const c = new Float32Array(gw * gh);
  for (const p of spots) {
    const cx = p.x / cell - 0.5;
    const cy = p.y / cell - 0.5;
    const sg = p.sigma / cell;
    const reach = 2.5 * sg;
    const k2 = 1 / (2 * sg * sg);
    const i0 = Math.max(0, Math.floor(cx - reach));
    const i1 = Math.min(gw - 1, Math.ceil(cx + reach));
    const j0 = Math.max(0, Math.floor(cy - reach));
    const j1 = Math.min(gh - 1, Math.ceil(cy + reach));
    for (let j = j0; j <= j1; j++) {
      const dy = j - cy;
      for (let i = i0; i <= i1; i++) {
        const dx = i - cx;
        const d2 = dx * dx + dy * dy;
        if (d2 > reach * reach) continue;
        const k = Math.exp(-d2 * k2);
        const n = j * gw + i;
        w[n] = w[n]! + k;
        if (p.snr !== null) {
          s[n] = s[n]! + k * p.snr;
          c[n] = c[n]! + k;
        }
      }
    }
  }
  return { w, s, c };
}

/** A cell's opacity for its summed weight: a station's centre about 0.7, more stations near more solid (0.85 at
 *  most), fading to nothing at its edge. */
export const heatAlpha = (w: number) => 0.85 * (1 - Math.exp(-1.4 * w));

/** The heat map's spread of a station: this far each way (a standard deviation), at least and at most so many px. */
export const SPREAD_KM = 150;
export const SPREAD_MIN_PX = 6;
export const SPREAD_MAX_PX = 48;
export const CELL = 3;

/** The key for a coverage look: the scale in dB, and what it shows. */
export function covKeyText(look: MapLook, unplaced: number): string {
  const what = look === 'squares' ? 'Each grid square: its best report' : `Reports smoothed over about ${SPREAD_KM} km, weighted by distance; solid where stations are`;
  return `${what}${unplaced ? ` · ${unplaced} without a locator not shown` : ''}`;
}
