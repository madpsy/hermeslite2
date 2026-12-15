/** The decode last clicked in a decoder window (marked in both panes); `n` counts double-clicks, each one flashing
 * the row. */
export interface Picked {
  id: number;
  n: number;
}

/** The row's classes for the pick: marked, and flashing after a double-click (two names, so each one restarts it). */
export const pickedClass = (p: Picked | null, id: number): string => (p?.id !== id ? '' : ` dec-picked${p.n ? ` dec-fired${p.n % 2}` : ''}`);
