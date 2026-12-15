// A run's record, for the Run window: what it did since it was started (or its record cleared), and what it said.

import type { New } from './candidates';

export interface RunQso {
  call: string;
  ms: number;
  band: string;
  /** New on the band to the logbook when it was logged. */
  news: New[];
  /** The hunt called it (else it called me, or was answered from the queue or by the operator). */
  hunted: boolean;
}

export interface RunEvent {
  ms: number;
  text: string;
}

export interface RunStats {
  since: number;
  qsos: RunQso[];
  /** Stations the hunt called, and given up on (by the hunt or the usual limits). */
  hunts: number;
  giveUps: number;
  /** My overs on the air, and my CQs among them. */
  overs: number;
  cqs: number;
  /** Moves between odd and even. */
  flips: number;
  /** Stations put on the ignore list. */
  ignored: number;
  /** What the run said, newest last. */
  events: RunEvent[];
}

export const EVENTS = 300;

export const newRun = (now: number): RunStats => ({ since: now, qsos: [], hunts: 0, giveUps: 0, overs: 0, cqs: 0, flips: 0, ignored: 0, events: [] });

/** Something said (the same as the last not again). */
export function said(r: RunStats, text: string, now: number): void {
  if (!text || r.events.at(-1)?.text === text) return;
  r.events.push({ ms: now, text });
  if (r.events.length > EVENTS) r.events.splice(0, r.events.length - EVENTS);
}

/** QSOs an hour: over the run's time, or the last hour's count once it's run that long. */
export function rate(r: RunStats, now: number): number {
  const span = now - r.since;
  if (span <= 0) return 0;
  if (span >= 3_600_000) return r.qsos.filter((q) => q.ms > now - 3_600_000).length;
  return (r.qsos.length * 3_600_000) / Math.max(span, 10 * 60_000);
}

/** The run's new ones: continents, countries, squares (each QSO counted once, by the newest thing about it). */
export function newCounts(r: RunStats): Record<New, number> {
  const n: Record<New, number> = { cont: 0, dxcc: 0, grid: 0 };
  for (const q of r.qsos) for (const k of q.news) n[k] += 1;
  return n;
}

/** Of the stations the hunt called, the share worked. */
export function huntRate(r: RunStats): number | null {
  return r.hunts ? r.qsos.filter((q) => q.hunted).length / r.hunts : null;
}
