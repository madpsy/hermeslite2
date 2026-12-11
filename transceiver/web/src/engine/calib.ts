// Levels and calibration: S-units from dBm, and the arithmetic of calibrating the radio's frequency against a
// standard-frequency station and its S-meter against a signal generator.

/** S9 in dBm: HF (IARU Region 1 Technical Recommendation R.1: −73 dBm below 30 MHz, −93 above), 6 dB a unit. */
export function s9(hz: number): number {
  return hz >= 30e6 ? -93 : -73;
}

/** The AD9866's full scale at the antenna with the LNA at 0 dB, dBm (the server's ADC_FS_DBM: before a radio's
 *  trim). */
export const ADC_FS_DBM = 3;

/** A level at the antenna (dBm) as it reaches the ADC, dB under a full-scale sine (dBFS): with the LNA's gain, less
 *  the radio's level trim (which moved the dBm reading). */
export function dbfs(dbm: number, lnaDb: number, trimDb: number): number {
  return dbm + lnaDb - ADC_FS_DBM - trimDb;
}

/** Where dBFS sits on the bar meter: −120 at the left, 0 (full scale) at the right. */
export const dbfsFraction = (v: number) => (Number.isFinite(v) ? Math.max(0, Math.min(1, (v + 120) / 120)) : 0);
/** Where an SNR sits on the bar meter: 0 to 60 dB. */
export const snrFraction = (v: number) => (Number.isFinite(v) ? Math.max(0, Math.min(1, v / 60)) : 0);

/** S-units: 0..9, then dB over S9. */
export function sUnits(dbm: number, hz: number): { s: number; over: number; label: string } {
  const top = s9(hz);
  if (!Number.isFinite(dbm)) return { s: 0, over: 0, label: 'S0' };
  if (dbm > top) {
    const over = dbm - top;
    return { s: 9, over, label: over < 0.5 ? 'S9' : `S9+${Math.round(over)}` };
  }
  const s = Math.max(0, Math.min(9, Math.floor((dbm - top) / 6 + 9 + 1e-9)));
  return { s, over: 0, label: `S${s}` };
}

/** Where a level falls on the meter's bar, 0..1: S0 (S9 − 54 dB) to S9+60, S9 at 54/114 of the way. */
export function meterFraction(dbm: number, hz: number): number {
  const lo = s9(hz) - 54;
  return Number.isFinite(dbm) ? Math.max(0, Math.min(1, (dbm - lo) / 114)) : 0;
}

/** Stations on standard frequencies (carriers good to far better than a ppb). */
export const STANDARDS: { name: string; hz: number[] }[] = [
  { name: 'WWV / WWVH', hz: [2.5e6, 5e6, 10e6, 15e6, 20e6, 25e6] },
  { name: 'CHU', hz: [3.33e6, 7.85e6, 14.67e6] },
  { name: 'RWM', hz: [4.996e6, 9.996e6, 14.996e6] },
  { name: 'BPM', hz: [2.5e6, 5e6, 10e6, 15e6] },
];

/** The standard frequency near `hz` (within 5 kHz), with the stations on it. */
export function nearestStandard(hz: number): { hz: number; names: string[] } | null {
  let best: { hz: number; names: string[] } | null = null;
  for (const s of STANDARDS)
    for (const f of s.hz)
      if (Math.abs(f - hz) <= 5e3) {
        if (!best || Math.abs(f - hz) < Math.abs(best.hz - hz)) best = { hz: f, names: [s.name] };
        else if (best.hz === f) best.names.push(s.name);
      }
  return best;
}

/** The new frequency calibration: a carrier really at `trueHz` measured at `measuredHz` with `ppb` applied.
 * (The radio's clock fast by p: a station at T reads T(1 − p); the residual error is what's left to correct.) */
export function ppbFrom(ppb: number, measuredHz: number, trueHz: number): number {
  return ppb - ((measuredHz - trueHz) / trueHz) * 1e9;
}

/** The new S-meter trim: a generator at `trueDbm` read as `measuredDbm` with `trim` applied. */
export function trimFrom(trim: number, measuredDbm: number, trueDbm: number): number {
  return trim + (trueDbm - measuredDbm);
}

/** Readings over a while: their median (steady against a stray one) and spread. */
export class Sampler {
  private v: number[] = [];
  add(x: number): void {
    if (Number.isFinite(x)) this.v.push(x);
  }
  get count(): number {
    return this.v.length;
  }
  median(): number {
    if (!this.v.length) return NaN;
    const s = [...this.v].sort((a, b) => a - b);
    const m = s.length >> 1;
    return s.length % 2 ? s[m]! : (s[m - 1]! + s[m]!) / 2;
  }
  /** Half the range of the middle half (a robust ± for the median). */
  spread(): number {
    if (this.v.length < 4) return NaN;
    const s = [...this.v].sort((a, b) => a - b);
    return (s[Math.floor((s.length * 3) / 4)]! - s[Math.floor(s.length / 4)]!) / 2;
  }
}
