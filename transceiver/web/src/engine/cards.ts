// Cards of different heights in columns, read down each column and then the next: how many columns fit, and which card
// goes in which, so that the tallest column is as short as it can be.

export const GAP = 10;
const MIN = 250;

export const columnsFor = (width: number): number => Math.max(1, Math.floor((width + GAP) / (MIN + GAP)));

/** Each card's column (cards keep their order), for at most `n` columns. */
export function columnsOf(heights: number[], n: number): number[] {
  const fill = (most: number): number[] => {
    let col = 0;
    let y = 0;
    return heights.map((h) => {
      if (y > 0 && y + GAP + h > most) {
        col++;
        y = 0;
      }
      y += (y > 0 ? GAP : 0) + h;
      return col;
    });
  };
  // (the shortest that works is some run of cards' height: found by halving, to the pixel)
  let lo = Math.max(0, ...heights);
  let hi = heights.reduce((a, h) => a + h + GAP, 0);
  while (hi - lo > 0.5) {
    const mid = (lo + hi) / 2;
    if ((fill(mid).at(-1) ?? 0) < n) hi = mid;
    else lo = mid;
  }
  const at = fill(lo);
  return (at.at(-1) ?? 0) < n ? at : fill(hi);
}

export interface Placed {
  x: number;
  y: number;
}

/** Where each card goes, and how tall it all is. `w`: the cards' width (columnWidth). */
export function place(heights: number[], n: number, w: number): { at: Placed[]; height: number } {
  const cols = columnsOf(heights, n);
  const ys: number[] = [];
  const at = heights.map((h, i) => {
    const c = cols[i]!;
    const y = ys[c] ?? 0;
    ys[c] = y + h + GAP;
    return { x: c * (w + GAP), y };
  });
  return { at, height: Math.max(0, ...ys) };
}

export const columnWidth = (width: number, n: number): number => Math.floor((width - GAP * (n - 1)) / n);
