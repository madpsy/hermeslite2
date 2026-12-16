// Day and night on the maps: the night side shaded, softly across the terminator (the greyline), from where the sun is
// overhead (wsprhop.ts's sun). As a picture of the whole Web Mercator world (rows by projected latitude), laid over a
// map's tiles; drawn again every minute.

import { subsolar } from './wsprhop';

/** The picture's size: a pixel a quarter of a degree of longitude. */
export const WIDTH = 1440;
export const HEIGHT = 720;
/** Web Mercator's edge of the world (degrees of latitude). */
export const MAX_LAT = 85.0511287798;
/** The night's shade at its darkest (of 255), and how wide the terminator's fade is (in the sun's elevation's sine). */
export const NIGHT_ALPHA = 150;
export const TRANSITION = 0.006;

const RAD = Math.PI / 180;

/** The sine of the sun's elevation at a place, the sun overhead at `sun`. */
export function elevationDot(lat: number, lon: number, sun: { lat: number; lon: number }): number {
  return Math.sin(lat * RAD) * Math.sin(sun.lat * RAD) + Math.cos(lat * RAD) * Math.cos(sun.lat * RAD) * Math.cos((lon - sun.lon) * RAD);
}

export const isNight = (lat: number, lon: number, sun: { lat: number; lon: number }): boolean => elevationDot(lat, lon, sun) < 0;

/** A row's latitude: rows evenly spaced in Web Mercator's y, the top at MAX_LAT. */
export function rowLat(y: number, h: number): number {
  const merc = Math.PI * (1 - (2 * (y + 0.5)) / h);
  return (2 * Math.atan(Math.exp(merc)) - Math.PI / 2) / RAD;
}

/** The night's shade, pixel by pixel (alpha, 0..NIGHT_ALPHA), across the terminator from dark to clear. */
export function nightAlpha(sun: { lat: number; lon: number }, w = WIDTH, h = HEIGHT): Uint8ClampedArray {
  const out = new Uint8ClampedArray(w * h);
  const cosHa = new Float64Array(w);
  for (let x = 0; x < w; x++) cosHa[x] = Math.cos((-180 + ((x + 0.5) * 360) / w - sun.lon) * RAD);
  const ss = Math.sin(sun.lat * RAD);
  const sc = Math.cos(sun.lat * RAD);
  for (let y = 0; y < h; y++) {
    const lat = rowLat(y, h) * RAD;
    const ls = Math.sin(lat) * ss;
    const lc = Math.cos(lat) * sc;
    for (let x = 0; x < w; x++) {
      const dot = ls + lc * cosHa[x]!;
      const cover = Math.min(1, Math.max(0, 0.5 - dot / (2 * TRANSITION)));
      if (cover > 0) out[y * w + x] = Math.round(NIGHT_ALPHA * cover);
    }
  }
  return out;
}

/** The night at `ms` as RGBA (the shade in `rgb`). */
export function nightImage(ms: number, rgb: [number, number, number] = [0, 4, 16], w = WIDTH, h = HEIGHT): Uint8ClampedArray {
  const a = nightAlpha(subsolar(ms), w, h);
  const out = new Uint8ClampedArray(w * h * 4);
  for (let i = 0; i < a.length; i++) {
    if (!a[i]) continue;
    out[i * 4] = rgb[0];
    out[i * 4 + 1] = rgb[1];
    out[i * 4 + 2] = rgb[2];
    out[i * 4 + 3] = a[i]!;
  }
  return out;
}
