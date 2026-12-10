// The locators heard on the air, by call: every decoder tells this what it hears (`learn`), so a station that sent
// its locator once (a CQ, an answer) is placed on every later line (its report, its RR73) and in every decoder.
// Kept for the page (the newest 5,000 calls).

import { fromStation, isLocator, type Path } from './maidenhead';

const MAX = 5000;
const grids = new Map<string, string>();

const base = (call: string) => call.replace(/[<>]/g, '').toUpperCase();

/** `call` was heard sending `grid` (ignored unless a 4- to 8-character locator; a longer one isn't replaced by a
 * shorter one of the same square). */
export function learn(call: string, grid: string): void {
  const c = base(call);
  const g = grid.toUpperCase();
  if (!c || c === '...' || g.length < 4 || !isLocator(g)) return;
  const had = grids.get(c);
  if (had && had.length > g.length && had.startsWith(g)) return;
  grids.delete(c);
  grids.set(c, g);
  if (grids.size > MAX) grids.delete(grids.keys().next().value!);
}

/** The locator heard from `call`, or ''. */
export function gridOf(call: string): string {
  return grids.get(base(call)) ?? '';
}

/** Distance and bearing from this station to `call` (as last heard), or null. */
export function pathTo(call: string): Path | null {
  const g = gridOf(call);
  return g ? fromStation(g) : null;
}

/** Forget everything (tests). */
export function clear(): void {
  grids.clear();
}
