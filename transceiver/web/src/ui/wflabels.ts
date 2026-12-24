// Where the calls over a small waterfall go (JS8's and JTTY's): each at its frequency, on the first row with room for
// it. One with no room on any is left out (a phone's waterfall is narrow): labels over one another can't be read, or
// tapped.

const CHAR_PX = 6.7; // (11 px mono)
const GAP_PX = 3;

export interface Rows {
  n: number;
  pitchPx: number;
  /** A label's sides: its padding and border, both together. */
  sidePx: number;
}
const MOUSE: Rows = { n: 4, pitchPx: 18, sidePx: 10 };
/** Taller, to tap. */
const TOUCH: Rows = { n: 3, pitchPx: 26, sidePx: 14 };

/** The first of `items` get a place first; those that have one take their rows from left to right, so that they stay
 * where they are as the order changes. `at`: where along the waterfall, 0 to 1. */
export function placeLabels<T>(items: readonly T[], at: (t: T) => number, text: (t: T) => string, widthPx: number, rows: Rows = MOUSE): { item: T; left: number; top: number }[] {
  type Placed = { item: T; left: number; end: number; row: number };
  const put = (on: Placed[], p: Placed) => {
    for (p.row = 0; p.row < rows.n; p.row++) if (!on.some((q) => q.row === p.row && p.left < q.end && q.left < p.end)) return on.push(p);
    return 0;
  };
  const first: Placed[] = [];
  for (const item of items) {
    const w = text(item).length * CHAR_PX + rows.sidePx;
    // (whole at the right edge)
    const left = Math.max(0, Math.min(at(item) * widthPx - 2, widthPx - w));
    put(first, { item, left, end: left + w + GAP_PX, row: 0 });
  }
  // (from the left, those that fitted in any order all fit)
  const out: Placed[] = [];
  for (const p of first.map((q) => ({ ...q })).sort((a, b) => a.left - b.left || (text(a.item) < text(b.item) ? -1 : 1))) put(out, p);
  return out.map((p) => ({ item: p.item, left: p.left, top: 4 + p.row * rows.pitchPx }));
}

/** The waterfall's width and rows, as it is now (before it's drawn: a window's usual). */
export function roomOf(el: HTMLElement | null): [number, Rows] {
  return [el?.clientWidth || 800, el?.closest('.digi-win') ? TOUCH : MOUSE];
}
