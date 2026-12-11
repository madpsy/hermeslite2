import { describe, expect, it } from 'vitest';
import { callHash, COUNTRY_SPREAD, spread } from './mapplace';

describe('placing calls on a map apart', () => {
  it('moves each call by its own amount, always the same', () => {
    expect(callHash('G4XYZ')).toEqual(callHash('G4XYZ'));
    expect(callHash('G4XYZ')).not.toEqual(callHash('G4XYY'));
    for (const c of ['G4XYZ', 'K1ABC', 'JA1ABC', 'VK2XX']) for (const x of callHash(c)) expect(x >= 0 && x < 1).toBe(true);
  });

  it('keeps a 4-character grid square\'s calls inside it; a 6-character one where it is', () => {
    // IO91's centre: 51.5 N, 1 W (the square 51–52 N, 2 W–0)
    const at = { lat: 51.5, lon: -1 };
    const ps = ['G4XYZ', 'G3ABC', 'M0AAA', 'G8ZZZ', '2E0XXX'].map((c) => spread(c, at, 'IO91', true));
    for (const p of ps) {
      expect(p.lat).toBeGreaterThan(51);
      expect(p.lat).toBeLessThan(52);
      expect(p.lon).toBeGreaterThan(-2);
      expect(p.lon).toBeLessThan(0);
    }
    expect(new Set(ps.map((p) => `${p.lat},${p.lon}`)).size).toBe(ps.length);
    expect(spread('G4XYZ', at, 'IO91wm', true)).toEqual(at);
  });

  it('scatters a country\'s calls around its middle, within the spread', () => {
    const mid = { lat: 40, lon: -100 };
    const calls = Array.from({ length: 200 }, (_, i) => `K${i}ABC`);
    const ps = calls.map((c) => spread(c, mid, '', false));
    for (const p of ps) {
      const dLat = p.lat - mid.lat;
      const dLon = (p.lon - mid.lon) * Math.cos((40 * Math.PI) / 180);
      expect(Math.hypot(dLat, dLon)).toBeLessThanOrEqual(COUNTRY_SPREAD + 1e-9);
    }
    // all apart, and spread over the disc (not bunched at the middle)
    expect(new Set(ps.map((p) => `${p.lat.toFixed(3)},${p.lon.toFixed(3)}`)).size).toBe(200);
    const far = ps.filter((p) => Math.hypot(p.lat - mid.lat, (p.lon - mid.lon) * Math.cos((40 * Math.PI) / 180)) > COUNTRY_SPREAD / 2).length;
    expect(far).toBeGreaterThan(110);
  });
});
