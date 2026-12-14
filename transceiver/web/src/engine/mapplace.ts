// Where to put a call on a map, so that calls placed alike don't sit on one another: a 4-character grid says only
// "somewhere in this 2° × 1° square", and a country (cty.dat's) only its middle. Each call is moved by an amount
// of its own (from its letters: the same call always lands in the same place, nothing jumps as the map redraws),
// within its square, or around its country's middle.

import type { LatLon } from './maidenhead';

/** Two numbers in [0, 1) from a call (FNV-1a, then a second round). */
export function callHash(call: string): [number, number] {
  let h = 0x811c9dc5;
  for (let i = 0; i < call.length; i++) {
    h ^= call.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  let g = h ^ 0x5bd1e995;
  g = Math.imul(g ^ (g >>> 15), 0x2c1b3c6d) >>> 0;
  g = Math.imul(g ^ (g >>> 12), 0x297a2d39) >>> 0;
  return [h / 2 ** 32, ((g ^ (g >>> 15)) >>> 0) / 2 ** 32];
}

/** Around a country's middle: up to this far, degrees of latitude. */
export const COUNTRY_SPREAD = 1.6;

/** `call` placed: in its grid square (`grid`: the locator its centre `at` came from; a 6- or 8-character one is
 * precise enough to leave), or around its country's middle (`exact` false), on a disc, evenly. */
export function spread(call: string, at: LatLon, grid: string, exact: boolean): LatLon {
  const [u, v] = callHash(call.toUpperCase());
  if (exact) {
    if (grid.length !== 4) return at;
    // (within the square, a margin kept: 2° of longitude, 1° of latitude)
    return { lat: at.lat + (v - 0.5) * 0.8, lon: at.lon + (u - 0.5) * 1.6 };
  }
  const r = COUNTRY_SPREAD * Math.sqrt(v);
  const a = 2 * Math.PI * u;
  const k = Math.max(0.2, Math.cos((at.lat * Math.PI) / 180));
  return { lat: Math.max(-85, Math.min(85, at.lat + r * Math.sin(a))), lon: at.lon + (r * Math.cos(a)) / k };
}
