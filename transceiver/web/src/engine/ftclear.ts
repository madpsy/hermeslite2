// A clear Tx frequency for calling CQ: from the stations heard in my own cycle (the even or odd periods I transmit
// in, as Tx even/1st is set: the other cycle's signals don't overlap mine in time), checked at each of its decodes,
// transmitting or not; moved only when the frequency is no longer clear, to the middle of the widest gap, and not
// at all when there's no gap. Not while answering someone (WSJT-X's rule: the Tx frequency moves to theirs, unless
// Hold Tx Freq). While calling, my cycle is my own transmission, unheard: the frequency stays.

import type { FtMode } from './decoders/spec';

/** A signal's width, Hz (8 tones of 6.25 Hz; 4 of 20.8; 4 of 41.7; FST4's 4, from 16.7 Hz apart to 0.56). */
export const SIGNAL_HZ: Record<FtMode, number> = { ft8: 50, ft4: 83.3, ft2: 166.7, 'fst4-15': 66.7, 'fst4-30': 28.6, 'fst4-60': 12.3, 'fst4-120': 5.9, 'fst4-300': 2.2 };

/** The audio a CQ goes in, Hz (away from the passband's edges). */
export const LO_HZ = 300;
export const HI_HZ = 2700;
/** Room either side of a signal, Hz. */
export const GUARD_HZ = 10;

const busyOf = (heard: readonly number[], width: number, lo: number, hi: number) =>
  heard
    .map((f) => [f - GUARD_HZ, f + width + GUARD_HZ] as const)
    .filter(([a, b]) => b > lo && a < hi)
    .sort((x, y) => x[0] - y[0]);

/** Whether a signal at `f` (its lowest tone), `width` Hz wide, is clear of `heard` (and inside lo–hi). */
export function isClear(heard: readonly number[], width: number, f: number, lo = LO_HZ, hi = HI_HZ): boolean {
  return f >= lo && f + width <= hi && busyOf(heard, width, lo, hi).every(([a, b]) => f + width <= a || f >= b);
}

/** The middle of the widest gap between `heard` that a signal `width` Hz wide fits in (its lowest tone), or null. */
export function widestGap(heard: readonly number[], width: number, lo = LO_HZ, hi = HI_HZ): number | null {
  let best: [number, number] | null = null;
  let from = lo;
  for (const [a, b] of [...busyOf(heard, width, lo, hi), [hi, hi] as const]) {
    if (a - from >= width && (!best || a - from > best[1] - best[0])) best = [from, a];
    from = Math.max(from, b);
  }
  return best ? Math.round((best[0] + best[1]) / 2 - width / 2) : null;
}

/** Somewhere `cand` gives (one of many: hounds who hear the same shouldn't all go to the same gap) that's clear of all of
 *  `cycles` (newest first), or of the newest alone; null: nowhere found. */
export function clearSpot(cycles: readonly (readonly number[])[], width: number, cand: () => number, lo: number, hi = HI_HZ): number | null {
  for (const heard of [cycles.flat(), cycles[0] ?? []])
    for (let i = 0; i < 200; i++) {
      const f = cand();
      if (isClear(heard, width, f, lo, hi)) return f;
    }
  return null;
}

/** The Tx frequency (its lowest tone, Hz) clear of `heard` (the lowest tones of the signals heard in my cycle),
 *  each `width` Hz wide: `cur` if it's clear, else the middle of the widest gap; `cur` if there's none. */
export function clearTxFreq(heard: readonly number[], width: number, cur: number, lo = LO_HZ, hi = HI_HZ): number {
  if (isClear(heard, width, cur, lo, hi)) return cur;
  return widestGap(heard, width, lo, hi) ?? cur;
}

/** From my cycle's periods heard (newest first): `cur` while the newest leaves it clear; else the widest gap clear
 *  of all of them (a station heard in one and not the other kept clear of too), or of the newest alone; `cur` if
 *  neither has one (no move without somewhere free to go). */
export function pickTxFreq(cycles: readonly (readonly number[])[], width: number, cur: number, lo = LO_HZ, hi = HI_HZ): number {
  const newest = cycles[0];
  if (!newest || isClear(newest, width, cur, lo, hi)) return cur;
  return widestGap(cycles.flat(), width, lo, hi) ?? widestGap(newest, width, lo, hi) ?? cur;
}

/** A signal heard: its lowest tone, Hz, and its SNR, dB. */
export interface Heard {
  hz: number;
  snr: number;
}

/** What a transmission at `f` (lowest tone, `width` Hz wide) would sit under: each signal's power (linear, from its
 *  SNR) times the share of my band (and GUARD_HZ either side) it overlaps. A weak one grazing an edge costs next to nothing (FT8/FT4 decode
 *  through slight overlap); a strong one on top, its whole power. */
export function interference(heard: readonly Heard[], width: number, f: number): number {
  let sum = 0;
  for (const h of heard) {
    // (GUARD_HZ either side: next to each other isn't clear, drift and keying spread a signal a little)
    const ov = Math.min(f + width + GUARD_HZ, h.hz + width) - Math.max(f - GUARD_HZ, h.hz);
    if (ov > 0) sum += 10 ** (h.snr / 10) * Math.min(1, ov / width);
  }
  return sum;
}

/** The Tx frequency, every `step` Hz inside lo–hi and at least `away` Hz from `cur`, with the least `interference`
 *  from `heard`; of equals, the nearest to the passband's middle (where most receivers' filters are flat), or with
 *  `away` 0 the nearest to `cur`. */
export function quietestTxFreq(heard: readonly Heard[], width: number, cur: number, away = 100, step = 10, lo = LO_HZ, hi = HI_HZ): number {
  const mid = away > 0 ? (lo + hi - width) / 2 : cur;
  let best = cur;
  let cost = Infinity;
  for (let f = lo; f + width <= hi; f += step) {
    if (Math.abs(f - cur) < away) continue;
    const c = interference(heard, width, f) + Math.abs(f - mid) * 1e-6;
    if (c < cost) [best, cost] = [f, c];
  }
  return best;
}

/** Whether the period starting at `periodMs` is in my cycle (Tx even/1st: the even periods; else the odd). */
export const inMyCycle = (periodMs: number, periodLen: number, txFirst: boolean): boolean => (((Math.round(periodMs / periodLen) % 2) + 2) % 2 === 0) === txFirst;

/** The periods of my cycle heard before `slotMs` (mine to transmit in), newest first: every other period back,
 *  up to `n` of them heard (not transmitted in). */
export function myCycle(heard: ReadonlyMap<number, readonly number[]>, slotMs: number, periodMs: number, n = 2, back = 4): number[][] {
  const out: number[][] = [];
  for (let k = 1; k <= back && out.length < n; k++) {
    const f = heard.get(slotMs - 2 * k * periodMs);
    if (f) out.push([...f]);
  }
  return out;
}
