// The Voice scan panel's Scan: the selected receiver stepped through the voice the panel lists, one station after
// another, a dwell on each, round again from the first after the last. The list is read again at each step (stations
// come and go); a station gone carries on with the next one up in frequency. It stops on its own when there is nothing
// left to scan, no receiver to tune, the radio transmits, or the receiver is tuned somewhere the scan didn't put it.

/** How long the scan stays on each station (s). */
export const DWELL_MIN_S = 5;
export const DWELL_MAX_S = 30;
export const DWELL_DEFAULT_S = 8;

/** A tune of the scan's own not yet back from the server for this long after it is sent (ms) isn't taken for the
 * operator's: the dial read meanwhile may still be the one before. */
export const TUNE_GRACE_MS = 2000;

/** A dwell made whole and in range (whole seconds). */
export function cleanDwell(v: unknown): number {
  const n = Math.round(Number(v));
  return v !== null && v !== '' && Number.isFinite(n) ? Math.max(DWELL_MIN_S, Math.min(DWELL_MAX_S, n)) : DWELL_DEFAULT_S;
}

/** A station as the scan follows it: its track's id (the server's) and its dial (Hz). */
export interface Station {
  id: number;
  hz: number;
}

/** The stations in the order the scan takes them: the panel's (by band, the bands low to high, then by frequency
 * within each), which is by frequency all through, the bands not overlapping. */
export function scanOrder<T extends Station>(list: T[]): T[] {
  return [...list].sort((a, b) => a.hz - b.hz || a.id - b.id);
}

/** The station to tune next from `list` (in scan order): the first when there is none yet; the one after `cur`,
 * round to the first after the last; `cur` no longer listed, the first above its frequency (round to the first
 * again). None when the list is empty. */
export function nextStation<T extends Station>(list: T[], cur: Station | null): T | null {
  const first = list[0] ?? null;
  if (!cur) return first;
  const i = list.findIndex((s) => s.id === cur.id);
  if (i >= 0) return list[(i + 1) % list.length] ?? first;
  return list.find((s) => s.hz > cur.hz) ?? first;
}

/** What the scan sees at a moment. */
export interface Now {
  /** The stations listed. */
  stations: number;
  /** The selected receiver, and the one the scan tunes (the one selected when it started). */
  selected: number | null;
  rx: number;
  /** The radio transmitting. */
  keyed: boolean;
  /** The receiver's dial locked. */
  locked: boolean;
  /** The receiver's dial (Hz), what the scan last set it to, and how long ago it did (ms). */
  dialHz: number;
  setHz: number;
  sinceSetMs: number;
}

export type Stop = 'tx' | 'no-rx' | 'other-rx' | 'locked' | 'tuned' | 'empty';

/** Why the scan stops now, or null to go on. Transmitting first: nothing is retuned while the radio is keyed. A dial
 * away from where the scan put it (by more than a hertz's rounding) is the operator tuning, once the scan's own tune
 * has had time to come back. */
export function stopReason(n: Now): Stop | null {
  if (n.keyed) return 'tx';
  if (n.selected === null) return 'no-rx';
  if (n.selected !== n.rx) return 'other-rx';
  if (n.locked) return 'locked';
  if (Math.abs(n.dialHz - n.setHz) > 1 && n.sinceSetMs >= TUNE_GRACE_MS) return 'tuned';
  if (!n.stations) return 'empty';
  return null;
}

const STOP_TEXT: Record<Stop, string> = {
  tx: 'transmitting',
  'no-rx': 'no receiver selected',
  'other-rx': 'another receiver selected',
  locked: 'the receiver is locked',
  tuned: 'tuned elsewhere',
  empty: 'nothing heard',
};
/** A stop's reason, to read: "transmitting". */
export const stopText = (r: Stop) => STOP_TEXT[r];

/** Whether a step is due: the dwell over since the scan last tuned. */
export const stepDue = (sinceSetMs: number, dwellS: number) => sinceSetMs >= dwellS * 1000;
