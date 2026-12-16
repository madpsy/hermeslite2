// WSJT-X's WSPR band hopping (WSPR/WSPRBandHopping.cpp, with lib/grayline.f90, lib/sun.f90, lib/grid2deg.f90 and
// WsprTxScheduler.cpp's next_hopping_band), ported as it is. The ten coordinated bands are visited in a schedule
// every station shares: in each 20 minutes, the n-th two-minute period is on the n-th band (160 m, 80 m, 60 m, 40 m,
// 30 m, 20 m, 17 m, 15 m, 12 m, 10 m). Which bands this station takes part on depends on the time of day where it is
// (from its locator: Sunrise grayline, Day, Sunset grayline, Night, by the sun's elevation an hour either side by
// default): a table of bands for each, and two more rows: bands that want a short tune-up before use, and bands
// that only receive. When the coordinated band isn't one of this period's, another of its bands is taken from a
// random order of them (transmit bands for a transmission, receive-only bands otherwise), so each comes up in turn.
//
// Derived from WSJT-X, copyright Joe Taylor, K1JT, Bill Somerville, G4WJS, and the WSJT-X developers, under the GNU
// GPL v3; and so is this.

/** WSJT-X's names for the table's rows. */
export const PERIODS = ['Sunrise grayline', 'Day', 'Sunset grayline', 'Night', 'Tune', 'Rx only'] as const;
export const TUNE = 4;
export const RX_ONLY = 5;
/** The coordinated bands, in the schedule's order (WSPR_DIALS' order). */
export const BANDS = ['160 m', '80 m', '60 m', '40 m', '30 m', '20 m', '17 m', '15 m', '12 m', '10 m'] as const;

/** The table: for each of PERIODS, which of BANDS (by index) are ticked. */
export type Table = boolean[][];

export function emptyTable(): Table {
  return PERIODS.map(() => BANDS.map(() => false));
}

/** grid2deg: a locator's middle, degrees West longitude and North latitude (a 4-character one: its middle, 'mm'). */
export function grid2deg(grid0: string): { west: number; lat: number } {
  let g = (grid0 + '      ').slice(0, 6);
  const c5 = g.charCodeAt(4);
  if (g[4] === ' ' || c5 <= 64 || c5 >= 128) g = g.slice(0, 4) + 'mm';
  g = g.slice(0, 2).toUpperCase() + g.slice(2, 4) + g.slice(4, 6).toLowerCase();
  const o = (i: number, base: string) => g.charCodeAt(i) - base.charCodeAt(0);
  const nlong = 180 - 20 * o(0, 'A');
  const n20d = 2 * o(2, '0');
  const xminlong = 5 * (o(4, 'a') + 0.5);
  const west = nlong - n20d - xminlong / 60;
  const nlat = -90 + 10 * o(1, 'A') + o(3, '0');
  const xminlat = 2.5 * (o(5, 'a') + 0.5);
  return { west, lat: nlat + xminlat / 60 };
}

const RAD = 57.2957795;
const idiv = (a: number, b: number) => Math.trunc(a / b);
const fmod = (a: number, b: number) => a - b * Math.trunc(a / b);

/** The sun at `ut` hours on y-m-d (sun.f90's): its right ascension and declination, and GMST0 (hours). */
function sunPos(y: number, m: number, dd: number, ut: number): { RA: number; Dec: number; GMST0: number } {
  const d = 367 * y - idiv(7 * (y + idiv(m + 9, 12)), 4) + idiv(275 * m, 9) + dd - 730530 + ut / 24;
  const ecl = 23.4393 - 3.563e-7 * d;
  const w = 282.9404 + 4.70935e-5 * d;
  const e = 0.016709 - 1.151e-9 * d;
  const MM = fmod(356.047 + 0.9856002585 * d + 360000, 360);
  const Ls = fmod(w + MM + 720, 360);
  let EE = MM + e * RAD * Math.sin(MM / RAD) * (1 + e * Math.cos(MM / RAD));
  EE = EE - (EE - e * RAD * Math.sin(EE / RAD) - MM) / (1 - e * Math.cos(EE / RAD));
  const xv = Math.cos(EE / RAD) - e;
  const yv = Math.sqrt(1 - e * e) * Math.sin(EE / RAD);
  const v = RAD * Math.atan2(yv, xv);
  const r = Math.sqrt(xv * xv + yv * yv);
  const lonsun = fmod(v + w + 720, 360);
  const xs = r * Math.cos(lonsun / RAD);
  const ys = r * Math.sin(lonsun / RAD);
  const xe = xs;
  const ye = ys * Math.cos(ecl / RAD);
  const ze = ys * Math.sin(ecl / RAD);
  const RA = RAD * Math.atan2(ye, xe);
  const Dec = RAD * Math.atan2(ze, Math.sqrt(xe * xe + ye * ye));
  const GMST0 = (Ls + 180) / 15;
  return { RA, Dec, GMST0 };
}

/** sun: the sun's elevation, degrees, at `ut` hours on y-m-d, from `lon` (degrees East) and `lat`. */
export function sunEl(y: number, m: number, dd: number, ut: number, lon: number, lat: number): number {
  const { RA, Dec, GMST0 } = sunPos(y, m, dd, ut);
  const LST = fmod(GMST0 + ut + lon / 15 + 48, 24);
  const HA = 15 * LST - RA;
  const xx = Math.cos(HA / RAD) * Math.cos(Dec / RAD);
  const zz = Math.sin(Dec / RAD);
  const zhor = xx * Math.cos(lat / RAD) + zz * Math.sin(lat / RAD);
  return RAD * Math.asin(zhor);
}

/** Where the sun is overhead at `ms` (UTC): its declination (the latitude) and the longitude (degrees, East, -180..180). */
export function subsolar(ms: number): { lat: number; lon: number } {
  const t = new Date(ms);
  const ut = t.getUTCHours() + t.getUTCMinutes() / 60 + (t.getUTCSeconds() + 0.001 * t.getUTCMilliseconds()) / 3600;
  const { RA, Dec, GMST0 } = sunPos(t.getUTCFullYear(), t.getUTCMonth() + 1, t.getUTCDate(), ut);
  // (the hour angle, 15 (GMST0 + ut) + lon - RA, is 0 there)
  const lon = (((RA - 15 * (GMST0 + ut) + 180) % 360) + 360) % 360 - 180;
  return { lat: Dec, lon };
}

/** grayline: which part of the day it is at `ms` (UTC) at the locator, `durationMin` the grayline's width: 0
 * sunrise grayline, 1 day, 2 sunset grayline, 3 night. */
export function grayline(ms: number, grid: string, durationMin: number): number {
  const t = new Date(ms);
  const y = t.getUTCFullYear();
  const mo = t.getUTCMonth() + 1;
  const dd = t.getUTCDate();
  const uth = t.getUTCHours() + t.getUTCMinutes() / 60 + (t.getUTCSeconds() + 0.001 * t.getUTCMilliseconds()) / 3600;
  const { west, lat } = grid2deg(grid);
  const lon = -west;
  const el0 = sunEl(y, mo, dd, uth - (0.5 * durationMin) / 60, lon, lat);
  const el1 = sunEl(y, mo, dd, uth + (0.5 * durationMin) / 60, lon, lat);
  const chk = -0.8333;
  if (el0 < chk && el1 >= chk) return 0;
  if (el0 > chk && el1 <= chk) return 2;
  if (el1 > chk) return 1;
  return 3;
}

/** next_hopping_band: the coordinated band of the period starting about now (read 30 s ahead), 0–9. */
export function coordinatedBand(nowMs: number): number {
  const minute = new Date(nowMs + 30000).getUTCMinutes();
  return Math.floor((minute % 20) / 2);
}

export interface Hop {
  /** PERIODS' name for the time of day. */
  period: string;
  /** The band to go to (an index of BANDS), or -1: none of this period's (stay). */
  band: number;
  /** A short tune-up first. */
  tune: boolean;
  /** Transmit in the next period. */
  txNext: boolean;
}

export class Hopper {
  private rxPerm: number[] = [];
  private txPerm: number[] = [];

  /** `rand()`: [0, 1) (Math.random), for the random orders. */
  constructor(private readonly rand: () => number = Math.random) {}

  private shuffled(v: number[]): number[] {
    const a = [...v];
    for (let i = a.length - 1; i > 0; i--) {
      const j = Math.floor(this.rand() * (i + 1));
      [a[i], a[j]] = [a[j]!, a[i]!];
    }
    return a;
  }

  /** next_hop: where the next period goes. `isTx()`: the transmit scheduler's choice for it (asked once, always). */
  next(o: { nowMs: number; grid: string; grayMin: number; table: Table; txEnabled: boolean; isTx: () => boolean }): Hop {
    const p = grayline(o.nowMs, o.grid, o.grayMin);
    let band = coordinatedBand(o.nowMs);
    const txNext = o.isTx() && o.txEnabled;
    const row = o.table[p]!;
    const rxOnly = o.table[RX_ONLY]!;
    let chosen = -1;
    if (row[band]) {
      chosen = band;
      // (out of the random orders: the coordinated bands would otherwise come up too often)
      this.rxPerm = this.rxPerm.filter((b) => b !== band);
      this.txPerm = this.txPerm.filter((b) => b !== band);
    } else {
      const all = BANDS.map((_, i) => i).filter((i) => row[i]);
      const targetRx = all.filter((i) => rxOnly[i]);
      const targetTx = all.filter((i) => !rxOnly[i]);
      if (targetRx.length + targetTx.length) {
        if (
          !(this.rxPerm.length + this.txPerm.length) ||
          !this.rxPerm.every((b) => targetRx.includes(b)) ||
          !this.txPerm.every((b) => targetTx.includes(b))
        ) {
          this.rxPerm = this.shuffled(targetRx);
          this.txPerm = this.shuffled(targetTx);
        }
        if ((txNext && this.txPerm.length) || !this.rxPerm.length) band = this.txPerm.shift()!;
        else band = this.rxPerm.shift()!;
        chosen = band;
      }
    }
    return {
      period: PERIODS[p]!,
      band: chosen,
      tune: chosen >= 0 && o.txEnabled && o.table[TUNE]![chosen]! && !rxOnly[chosen]!,
      txNext: chosen >= 0 && txNext && !rxOnly[chosen]!,
    };
  }
}
