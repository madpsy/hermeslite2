// Maidenhead locators: where a locator is, and the distance and bearing between two (great circle, from the first).
// For every decoder and anything else that has a locator: `fromStation` measures from this station's own.

import { loadStation } from './station';

export interface LatLon {
  lat: number;
  lon: number;
}

export interface Path {
  /** Great-circle distance, km. */
  km: number;
  /** Initial bearing from the first, degrees from true north (0–359). */
  deg: number;
}

const LOC_RE = /^[A-R]{2}(?:[0-9]{2}(?:[A-X]{2}(?:[0-9]{2})?)?)?$/;

/** Whether `s` is a locator (2, 4, 6 or 8 characters; any case). */
export function isLocator(s: string): boolean {
  return LOC_RE.test(s.toUpperCase());
}

/** The centre of a locator's square, or null. */
export function toLatLon(loc: string): LatLon | null {
  const s = loc.trim().toUpperCase();
  if (!LOC_RE.test(s)) return null;
  // Field (20° × 10°), square (2° × 1°), subsquare (5' × 2.5'), extended square (30" × 15").
  let lon = -180 + (s.charCodeAt(0) - 65) * 20;
  let lat = -90 + (s.charCodeAt(1) - 65) * 10;
  let w = 20;
  let h = 10;
  if (s.length >= 4) {
    lon += Number(s[2]) * 2;
    lat += Number(s[3]);
    w = 2;
    h = 1;
  }
  if (s.length >= 6) {
    lon += ((s.charCodeAt(4) - 65) * 2) / 24;
    lat += (s.charCodeAt(5) - 65) / 24;
    w = 2 / 24;
    h = 1 / 24;
  }
  if (s.length >= 8) {
    lon += (Number(s[6]) * w) / 10;
    lat += (Number(s[7]) * h) / 10;
    w /= 10;
    h /= 10;
  }
  return { lat: lat + h / 2, lon: lon + w / 2 };
}

const R_KM = 6371.0088;
const rad = (d: number) => (d * Math.PI) / 180;

/** Distance and bearing from `a` to `b`. */
export function between(a: LatLon, b: LatLon): Path {
  const f1 = rad(a.lat);
  const f2 = rad(b.lat);
  const dl = rad(b.lon - a.lon);
  const h = Math.sin((f2 - f1) / 2) ** 2 + Math.cos(f1) * Math.cos(f2) * Math.sin(dl / 2) ** 2;
  const km = 2 * R_KM * Math.asin(Math.min(1, Math.sqrt(h)));
  const y = Math.sin(dl) * Math.cos(f2);
  const x = Math.cos(f1) * Math.sin(f2) - Math.sin(f1) * Math.cos(f2) * Math.cos(dl);
  const deg = ((Math.atan2(y, x) * 180) / Math.PI + 360) % 360;
  return { km, deg };
}

/** Distance and bearing from locator `from` to locator `to`, or null (either not a locator). */
export function path(from: string, to: string): Path | null {
  const a = toLatLon(from);
  const b = toLatLon(to);
  return a && b ? between(a, b) : null;
}

/** Distance and bearing from this station (its locator, as set for the session) to locator `to`, or null. */
export function fromStation(to: string): Path | null {
  return path(loadStation().locator, to);
}
