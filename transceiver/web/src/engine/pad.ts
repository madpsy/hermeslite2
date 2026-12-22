// The phone's pad: the values its barrels turn through, and the spots by its tuning drum (ui/Pad.tsx, ui/Drum.tsx).

/** The place in `list` (ascending) nearest `v`. */
export function placeOf(list: readonly number[], v: number): number {
  let best = 0;
  for (let i = 1; i < list.length; i++) if (Math.abs(list[i]! - v) < Math.abs(list[best]! - v)) best = i;
  return best;
}

/** `n` places along `list` from `v`, to its ends. From between two places the first step is to the next one. */
export function stepIn(list: readonly number[], v: number, n: number): number {
  if (!n || !list.length) return v;
  let i = placeOf(list, v);
  if (n > 0 && list[i]! > v) i--;
  if (n < 0 && list[i]! < v) i++;
  return list[Math.max(0, Math.min(list.length - 1, i + n))]!;
}

/** `lo` to `hi` by `step`. */
export const range = (lo: number, hi: number, step: number): number[] => Array.from({ length: Math.round((hi - lo) / step) + 1 }, (_, i) => lo + i * step);

/** The spectrum's widths the zoom turns through, Hz: narrower to the right, so kept negative (ascending). */
export const ZOOMS: readonly number[] = [38.4e6, 20e6, 10e6, 5e6, 2e6, 1e6, 500e3, 200e3, 100e3, 50e3, 20e3, 10e3, 5e3].map((x) => -x);

export const spanText = (hz: number): string => (hz >= 38e6 ? 'Full' : hz >= 1e6 ? `${+(hz / 1e6).toFixed(1)} M` : `${+(hz / 1e3).toFixed(hz < 10e3 ? 1 : 0)} k`);

/** The view `span` wide about the dial (where it is across the view kept), or about the middle if it isn't in view. */
export function zoomTo(view: { center: number; span: number }, dial: number, span: number): { center: number; span: number } {
  const inView = Math.abs(dial - view.center) <= view.span / 2;
  return { center: inView ? dial + (view.center - dial) * (span / view.span) : view.center, span };
}

export interface Mark {
  call: string;
  hz: number;
}

/** The spots by the drum's line: `x` px from it, those within `half` px. The nearer to the line first; one that would
 * lie over another is left out. */
export function marksBy<T extends Mark>(spots: readonly T[], dial: number, step: number, notch: number, half: number, width: (s: T) => number): { s: T; x: number }[] {
  const near = spots
    .map((s) => ({ s, x: ((s.hz - dial) / step) * notch }))
    .filter((m) => Math.abs(m.x) <= half)
    .sort((a, b) => Math.abs(a.x) - Math.abs(b.x));
  const out: { s: T; x: number }[] = [];
  for (const m of near) if (out.every((o) => Math.abs(o.x - m.x) >= (width(o.s) + width(m.s)) / 2 + 3)) out.push(m);
  return out;
}

/** The next spot above (`dir` 1) or below (−1) the dial, within `lo`..`hi`; one under the dial (within `gap`) isn't next. */
export function nextSpot<T extends Mark>(spots: readonly T[], dial: number, dir: 1 | -1, lo: number, hi: number, gap: number): T | null {
  let best: T | null = null;
  for (const s of spots) {
    const d = (s.hz - dial) * dir;
    if (s.hz < lo || s.hz > hi || d <= gap) continue;
    if (!best || d < (best.hz - dial) * dir) best = s;
  }
  return best;
}

export const PAGES = 3;
/** The page of buttons a swipe left at. */
export const pageAt = (left: number, width: number): number => (width > 0 ? Math.max(0, Math.min(PAGES - 1, Math.round(left / width))) : 0);
