// The rotator's great-circle map and its panel, the arithmetic: bearings and the beam (across 0/360), the rotator's
// reach (its stops, an overlap past 360), what's in the beam (countries from CTY, spots placed by the locator heard
// or their country's centre), what the "Turn to" box was given (an angle, a locator, a callsign, a prefix, a
// country) and where that is (QRZ.com, the locator heard, CTY: said which), and the turning rate and arrival.

import * as MH from './maidenhead';
import type { Entity } from './cty';

/** Half the earth's circumference, km: the antipode's distance (the long path is twice this less the short). */
export const HALF_KM = Math.PI * 6371.0088;

/** Degrees as 0 ≤ d < 360. */
export function norm(d: number): number {
  return ((d % 360) + 360) % 360;
}

/** `b` from `a`, the shorter way: −180 < Δ ≤ 180 (positive clockwise). */
export function diff(a: number, b: number): number {
  const d = norm(b - a);
  return d > 180 ? d - 360 : d;
}

/** Whether `bearing` is inside a beam `beam`° wide pointing at `heading`. */
export function inBeam(bearing: number, heading: number, beam: number): boolean {
  return Math.abs(diff(heading, bearing)) <= beam / 2 + 1e-9;
}

/** Whether the rotator reaches `bearing`: the same direction (± a turn) within min..max. */
export function reaches(bearing: number, min: number, max: number): boolean {
  if (max - min >= 360 - 1e-9) return true;
  const b = norm(bearing);
  return [b - 360, b, b + 360].some((x) => x >= min - 1e-9 && x <= max + 1e-9);
}

/** Where it can't go, as a clockwise arc [from, to] of compass degrees (from < to, to perhaps past 360), or null. */
export function deadArc(min: number, max: number): [number, number] | null {
  if (max - min >= 360 - 1e-9) return null;
  const from = norm(max);
  let to = norm(min);
  if (to <= from) to += 360;
  return [from, to];
}

/** Short and long path to a place. */
export interface Paths {
  sp: MH.Path;
  lp: MH.Path;
}

export function paths(me: MH.LatLon, there: MH.LatLon): Paths {
  const sp = MH.between(me, there);
  return { sp, lp: { deg: norm(sp.deg + 180), km: 2 * HALF_KM - sp.km } };
}

/** A place's locator (6 characters; 4 or 8 if asked). */
export function locatorOf(p: MH.LatLon, chars: 4 | 6 | 8 = 6): string {
  const lon = Math.min(179.999999, Math.max(-180, p.lon)) + 180;
  const lat = Math.min(89.999999, Math.max(-90, p.lat)) + 90;
  const A = 65;
  let s = String.fromCharCode(A + Math.floor(lon / 20), A + Math.floor(lat / 10));
  s += `${Math.floor((lon % 20) / 2)}${Math.floor(lat % 10)}`;
  if (chars === 4) return s;
  const sl = ((lon % 2) * 60) / 5;
  const st = ((lat % 1) * 60) / 2.5;
  s += String.fromCharCode(A + Math.floor(sl), A + Math.floor(st)).toLowerCase();
  if (chars === 6) return s;
  return s + `${Math.floor((sl % 1) * 10)}${Math.floor((st % 1) * 10)}`;
}

// ---------------------------------------------------------------------------------------------------------------
// In the beam

export interface BeamCountry {
  entity: Entity;
  deg: number;
  km: number;
  /** How far off the beam's middle, degrees (0 on it). */
  off: number;
}

/** The CTY entities inside the beam (the long path's, `long`), nearest first; this station's own country left out
 * (`mine`: its name). */
export function countriesInBeam(all: Entity[], me: MH.LatLon, heading: number, beam: number, long = false, mine = ''): BeamCountry[] {
  const out: BeamCountry[] = [];
  for (const e of all) {
    if (e.name === mine) continue;
    const p = paths(me, { lat: e.lat, lon: e.lon });
    const w = long ? p.lp : p.sp;
    if (!inBeam(w.deg, heading, beam)) continue;
    out.push({ entity: e, deg: w.deg, km: w.km, off: Math.abs(diff(heading, w.deg)) });
  }
  return out.sort((a, b) => a.km - b.km);
}

/** The few to label on the map: the nearest `per` in each distance band (from 1,000 km: nearer ones crowd the
 * station), the rest in the list only. */
export function labelled(list: BeamCountry[], per: number): BeamCountry[] {
  const bands = [1000, 3000, 6000, 10000, Infinity];
  const out: BeamCountry[] = [];
  for (let i = 0; i < bands.length - 1; i++) out.push(...list.filter((c) => c.km >= bands[i]! && c.km < bands[i + 1]!).slice(0, per));
  return out;
}

export interface BeamSpot {
  call: string;
  hz: number;
  mode: string;
  source: string;
  timeMs: number;
  where: MH.LatLon;
  deg: number;
  km: number;
  /** "locator heard" (placed exactly) or "country" (its CTY centre). */
  placed: 'locator' | 'country';
  flag: string;
}

/** The spots inside the beam (one a call, the newest), placed by the locator heard from them, else their country's
 * centre; nearest first. */
export function spotsInBeam(
  spots: { call: string; hz: number; mode: string; source: string; timeMs: number }[],
  me: MH.LatLon,
  heading: number,
  beam: number,
  long: boolean,
  gridOf: (call: string) => string,
  country: (call: string) => Entity | null,
): BeamSpot[] {
  const newest = new Map<string, (typeof spots)[number]>();
  for (const s of spots) {
    const k = s.call.toUpperCase();
    const had = newest.get(k);
    if (!had || s.timeMs > had.timeMs) newest.set(k, s);
  }
  const out: BeamSpot[] = [];
  for (const s of newest.values()) {
    const g = gridOf(s.call);
    const fromGrid = g ? MH.toLatLon(g) : null;
    const e = country(s.call);
    const where = fromGrid ?? (e ? { lat: e.lat, lon: e.lon } : null);
    if (!where) continue;
    const p = paths(me, where);
    const w = long ? p.lp : p.sp;
    if (!inBeam(w.deg, heading, beam)) continue;
    out.push({ call: s.call, hz: s.hz, mode: s.mode, source: s.source, timeMs: s.timeMs, where, deg: w.deg, km: w.km, placed: fromGrid ? 'locator' : 'country', flag: e?.iso2 ?? '' });
  }
  return out.sort((a, b) => a.km - b.km);
}

// ---------------------------------------------------------------------------------------------------------------
// "Turn to"

export type Asked = { kind: 'angle'; deg: number } | { kind: 'locator'; loc: string } | { kind: 'call'; call: string } | { kind: 'empty' };

/** What was typed: a number (degrees, ° allowed), a locator (4, 6 or 8 characters), else a callsign, prefix or
 * country name. */
export function asked(text: string): Asked {
  const t = text.trim();
  if (!t) return { kind: 'empty' };
  const n = t.replace(/°$/, '').trim();
  if (/^[-+]?\d+(\.\d+)?$/.test(n)) return { kind: 'angle', deg: Number(n) };
  if (t.length >= 4 && MH.isLocator(t)) return { kind: 'locator', loc: t.toUpperCase() };
  return { kind: 'call', call: t };
}

/** Where a "Turn to" leads: a bearing alone, or a place (and where it came from, said to the operator). */
export interface Resolved {
  /** A plain heading (no place). */
  deg?: number;
  where?: MH.LatLon;
  /** What it is: "M9PSY", "IO91", "Japan". */
  label: string;
  /** Where the place came from: "QRZ.com (its position)", "locator heard on the air", "CTY: England's centre". */
  source: string;
  flag?: string;
}

export interface Lookups {
  /** QRZ.com's record for a call (null: none, or no account). */
  qrz: (call: string) => Promise<Record<string, string> | null>;
  /** The locator heard from a call ('' none). */
  heard: (call: string) => string;
  /** The CTY entity of a call or prefix. */
  cty: (call: string) => Entity | null;
  /** Every CTY entity. */
  entities: () => Entity[];
}

const CALLISH = /^[A-Z0-9]{1,3}[0-9][A-Z0-9]*(\/[A-Z0-9]+)*$|^[A-Z0-9]+\/[A-Z0-9]+$/;

/** What a "Turn to" means: an angle as it is; a locator's middle; a callsign through QRZ.com (its position, else
 * its locator), the locator heard on the air, else its country's centre (CTY); a prefix or a country's name, the
 * country's centre. Null: nothing found. */
export async function resolve(text: string, l: Lookups): Promise<Resolved | null> {
  const a = asked(text);
  if (a.kind === 'empty') return null;
  if (a.kind === 'angle') return { deg: norm(a.deg), label: `${norm(a.deg).toFixed(0)}°`, source: 'heading' };
  if (a.kind === 'locator') {
    const where = MH.toLatLon(a.loc);
    return where ? { where, label: a.loc, source: 'locator' } : null;
  }
  const up = a.call.toUpperCase();
  // (a country by name first, when it is one: "Japan", "england")
  const byName = l.entities().find((e) => e.name.toUpperCase() === up);
  if (byName) return { where: { lat: byName.lat, lon: byName.lon }, label: byName.name, source: `CTY: ${byName.name}'s centre`, flag: byName.iso2 };
  const e = l.cty(up);
  const looksLikeCall = CALLISH.test(up) && /[0-9]/.test(up) && /[A-Z]$/.test(up.split('/')[0]!);
  if (looksLikeCall) {
    const r = await l.qrz(up).catch(() => null);
    if (r) {
      const lat = Number(r.lat);
      const lon = Number(r.lon);
      if ((r.lat ?? '') !== '' && (r.lon ?? '') !== '' && Number.isFinite(lat) && Number.isFinite(lon) && (lat !== 0 || lon !== 0))
        return { where: { lat, lon }, label: up, source: `QRZ.com${r.grid ? ` (${r.grid})` : ''}`, flag: e?.iso2 };
      const g = r.grid && MH.toLatLon(r.grid);
      if (g) return { where: g, label: up, source: `QRZ.com (${r.grid})`, flag: e?.iso2 };
    }
    const h = l.heard(up);
    const hg = h ? MH.toLatLon(h) : null;
    if (hg) return { where: hg, label: up, source: `heard on the air (${h})`, flag: e?.iso2 };
  }
  if (e) return { where: { lat: e.lat, lon: e.lon }, label: up, source: `CTY: ${e.name}'s centre`, flag: e.iso2 };
  return null;
}

// ---------------------------------------------------------------------------------------------------------------
// Turning

/** The turning rate from the readings, and when it'll be there. */
export class Motion {
  private last: { t: number; az: number } | null = null;
  private rate = 0;

  /** A reading (ms, degrees). Gives the rate (°/s, smoothed; 0 when still) and the seconds to `target` (null: not
   * moving, or no target). */
  push(t: number, az: number, target: number | undefined, moving: boolean): { rate: number; eta: number | null } {
    if (this.last && t > this.last.t) {
      const r = Math.abs(az - this.last.az) / ((t - this.last.t) / 1000);
      this.rate = moving ? (this.rate > 0 ? 0.6 * this.rate + 0.4 * r : r) : 0;
    }
    this.last = { t, az };
    if (!moving || this.rate < 0.05 || target === undefined) return { rate: this.rate, eta: null };
    return { rate: this.rate, eta: Math.abs(target - az) / this.rate };
  }
}

/** Range rings for a zoom: every 5,000 km, 2,500 from 2×, 1,000 from 4× (to the antipode). */
export function rings(zoom: number): number[] {
  const step = zoom >= 4 ? 1000 : zoom >= 2 ? 2500 : 5000;
  const out: number[] = [];
  for (let d = step; d < HALF_KM - 100; d += step) out.push(d);
  return out;
}
