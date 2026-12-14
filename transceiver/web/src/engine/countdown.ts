/** The transmit time-out's countdown in the TX status panel. */

/** Seconds as m:ss (whole seconds, down). */
export function fmtMS(s: number): string {
  const n = Math.max(0, Math.floor(Number.isFinite(s) ? s : 0));
  return `${Math.floor(n / 60)}:${String(n % 60).padStart(2, '0')}`;
}

/** Its colour for the seconds left: orange from 20 s, red from 10 s. */
export function countdownClass(left: number): '' | 'soon' | 'now' {
  return left <= 10 ? 'now' : left <= 20 ? 'soon' : '';
}
