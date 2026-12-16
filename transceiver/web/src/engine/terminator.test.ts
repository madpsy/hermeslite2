import { describe, expect, it } from 'vitest';
import { elevationDot, HEIGHT, isNight, MAX_LAT, NIGHT_ALPHA, nightAlpha, nightImage, rowLat, WIDTH } from './terminator';
import { subsolar, sunEl } from './wsprhop';

// Another program's sun (a compact NOAA approximation), to check ours against: the sun's declination and the longitude
// it's overhead at, radians.
function noaa(ms: number): { dec: number; lon: number } {
  const norm = (d: number) => {
    const v = (d + 180) % 360;
    return (v < 0 ? v + 360 : v) - 180;
  };
  const r = Math.PI / 180;
  const days = ms / 86400000 + 2440587.5 - 2451545.0;
  const L = norm(280.46 + 0.9856474 * days);
  const g = norm(357.528 + 0.9856003 * days) * r;
  const lam = (L + 1.915 * Math.sin(g) + 0.02 * Math.sin(2 * g)) * r;
  const eps = (23.439 - 0.0000004 * days) * r;
  const ra = Math.atan2(Math.cos(eps) * Math.sin(lam), Math.cos(lam));
  const dec = Math.asin(Math.sin(eps) * Math.sin(lam));
  const gmst = norm(280.46061837 + 360.98564736629 * days);
  return { dec, lon: norm(ra / r - gmst) * r };
}

const TIMES = [Date.UTC(2026, 11, 16, 12, 0), Date.UTC(2026, 5, 21, 0, 30), Date.UTC(2027, 2, 20, 18, 45), Date.UTC(2025, 8, 23, 6, 10)];

describe('day and night on the maps', () => {
  it('puts the sun where the other program does', () => {
    for (const t of TIMES) {
      const a = subsolar(t);
      const b = noaa(t);
      expect(Math.abs(a.lat - b.dec / (Math.PI / 180))).toBeLessThan(0.1);
      const dl = Math.abs(((a.lon - b.lon / (Math.PI / 180) + 540) % 360) - 180);
      expect(dl).toBeLessThan(0.2);
    }
  });
  it('agrees with the WSPR hopping’s sun on day and night (away from the terminator)', () => {
    for (const t of TIMES) {
      const sun = subsolar(t);
      const d = new Date(t);
      const ut = d.getUTCHours() + d.getUTCMinutes() / 60;
      for (let lat = -80; lat <= 80; lat += 20)
        for (let lon = -170; lon <= 170; lon += 20) {
          const el = sunEl(d.getUTCFullYear(), d.getUTCMonth() + 1, d.getUTCDate(), ut, lon, lat);
          if (Math.abs(el) < 1) continue;
          expect(isNight(lat, lon, sun), `${lat},${lon}`).toBe(el < 0);
          expect(Math.asin(elevationDot(lat, lon, sun)) * (180 / Math.PI)).toBeCloseTo(el, 4);
        }
    }
  });
  it('lays the rows out as Web Mercator does', () => {
    expect(rowLat(-0.5, HEIGHT)).toBeCloseTo(MAX_LAT, 6);
    expect(rowLat(HEIGHT - 0.5, HEIGHT)).toBeCloseTo(-MAX_LAT, 6);
    expect(rowLat(HEIGHT / 2 - 0.5, HEIGHT)).toBeCloseTo(0, 9);
    // (Mercator: rows closer in latitude towards the poles)
    expect(rowLat(0, HEIGHT) - rowLat(1, HEIGHT)).toBeLessThan(rowLat(359, HEIGHT) - rowLat(360, HEIGHT));
  });
  it('shades the night at its darkest, the day not at all, and fades across the terminator', () => {
    const sun = { lat: 0, lon: 0 };
    const w = 360;
    const h = 180;
    const a = nightAlpha(sun, w, h);
    const at = (lat: number, lon: number) => {
      let y = 0;
      while (y < h - 1 && rowLat(y, h) > lat) y++;
      return a[y * w + Math.floor(((lon + 180) / 360) * w)]!;
    };
    expect(at(0, 0)).toBe(0);
    expect(at(0, 179)).toBe(NIGHT_ALPHA);
    expect(at(45, -100)).toBe(NIGHT_ALPHA);
    expect(Math.max(...a)).toBe(NIGHT_ALPHA);
    // (across the terminator, a quarter of a degree a pixel: some between, rising to the night side)
    const fine = nightAlpha(sun, WIDTH, 2);
    const row = [...fine.slice(0, WIDTH)];
    const between = row.map((v, x) => [x, v]).filter(([, v]) => v! > 0 && v! < NIGHT_ALPHA);
    expect(between.length).toBeGreaterThanOrEqual(2);
    for (const [x] of between) expect(Math.abs(Math.abs(-180 + (x! + 0.5) / 4) - 90)).toBeLessThan(1);
  });
  it('makes a picture of the whole world, the shade in the colour asked for', () => {
    const img = nightImage(TIMES[0]!, [1, 2, 3], 72, 36);
    expect(img.length).toBe(72 * 36 * 4);
    const i = [...img.keys()].find((k) => k % 4 === 3 && img[k] === NIGHT_ALPHA)!;
    expect([img[i - 3], img[i - 2], img[i - 1]]).toEqual([1, 2, 3]);
    expect(WIDTH / HEIGHT).toBe(2);
  });
});
