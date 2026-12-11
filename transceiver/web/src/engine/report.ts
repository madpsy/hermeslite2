// A signal report (RST) from what a receiver heard: S from its S-meter, R (readability) from its SNR in the passband,
// T 9. Held: a report goes out after the other station stops, when the meter reads only noise, so it's the strongest
// heard on that receiver in the last HOLD_MS (readings while we transmit aren't kept).
import { sUnits } from './calib';

export const HOLD_MS = 10_000;

interface Sample {
  t: number;
  dbm: number;
  snr: number;
}
const heard = new Map<number, Sample[]>();

/** A receiver's reading (dBm in the passband, SNR in dB; NaN unknown). */
export function feed(id: number, dbm: number, snr: number, t = Date.now()): void {
  if (!Number.isFinite(dbm)) return;
  const l = heard.get(id) ?? [];
  l.push({ t, dbm, snr });
  while (l.length && l[0]!.t < t - HOLD_MS) l.shift();
  heard.set(id, l);
}

export function forget(id?: number): void {
  if (id === undefined) heard.clear();
  else heard.delete(id);
}

/** Readability from the SNR in the passband: 5 perfectly readable (12 dB or more) down to 1 (below 0 dB). Unknown: 5. */
export function readability(snr: number): number {
  if (!Number.isFinite(snr)) return 5;
  return snr >= 12 ? 5 : snr >= 6 ? 4 : snr >= 3 ? 3 : snr >= 0 ? 2 : 1;
}

/** The report for a level and SNR at `hz` (the S9 level is lower above 30 MHz): "579". S1 at the least. */
export function rst(dbm: number, snr: number, hz: number): string {
  const s = Math.max(1, sUnits(dbm, hz).s);
  return `${readability(snr)}${s}9`;
}

export interface Heard {
  rst: string;
  dbm: number;
  snr: number;
}

/** The report for what receiver `id` heard in the last HOLD_MS: its strongest level and best SNR; null for nothing. */
export function heardReport(id: number | null, hz: number, t = Date.now()): Heard | null {
  if (id === null) return null;
  const l = (heard.get(id) ?? []).filter((x) => x.t >= t - HOLD_MS);
  if (!l.length) return null;
  const dbm = Math.max(...l.map((x) => x.dbm));
  const snrs = l.map((x) => x.snr).filter(Number.isFinite);
  const snr = snrs.length ? Math.max(...snrs) : NaN;
  return { rst: rst(dbm, snr, hz), dbm, snr };
}
