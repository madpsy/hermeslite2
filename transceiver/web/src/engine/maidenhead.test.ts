import { describe, expect, it } from 'vitest';
import { between, isLocator, path, toLatLon } from './maidenhead';
import * as grids from './grids';
import { senderOf } from './ftseq';

describe('Maidenhead locators', () => {
  it('puts a locator at its square’s centre', () => {
    expect(toLatLon('JJ00')).toEqual({ lat: 0.5, lon: 1 });
    const io = toLatLon('IO91wm')!;
    expect(io.lat).toBeCloseTo(51.521, 2);
    expect(io.lon).toBeCloseTo(-0.125, 2);
    expect(toLatLon('io91WM')).toEqual(io);
    const ext = toLatLon('IO91wm48')!;
    expect(Math.abs(ext.lat - io.lat)).toBeLessThan(1 / 24);
    expect(toLatLon('RR73')).toEqual({ lat: 83.5, lon: 175 }); // (a real square: only a message's RR73 isn't one)
    expect(toLatLon('SS00')).toBeNull();
    expect(toLatLon('ZZ00')).toBeNull();
    expect(isLocator('FN42')).toBe(true);
    expect(isLocator('-12')).toBe(false);
  });

  it('measures the great circle and the bearing from the first', () => {
    // London (IO91wm) to New York (FN30as): about 5,570 km, setting off a little north of west
    const p = path('IO91wm', 'FN30as')!;
    expect(p.km).toBeGreaterThan(5520);
    expect(p.km).toBeLessThan(5620);
    expect(p.deg).toBeGreaterThan(285);
    expect(p.deg).toBeLessThan(292);
    // a quarter of the equator, due east
    const q = between({ lat: 0, lon: 0 }, { lat: 0, lon: 90 });
    expect(q.km).toBeCloseTo(10007.5, 0);
    expect(q.deg).toBeCloseTo(90, 6);
    // due north and due south
    expect(between({ lat: 10, lon: 5 }, { lat: 20, lon: 5 }).deg).toBeCloseTo(0, 6);
    expect(between({ lat: 20, lon: 5 }, { lat: 10, lon: 5 }).deg).toBeCloseTo(180, 6);
    expect(path('FN42', 'FN42')!.km).toBe(0);
    expect(path('', 'FN42')).toBeNull();
  });
});

describe('the locators heard', () => {
  it('takes a sender’s locator from its messages and keeps the most precise', () => {
    grids.clear();
    for (const m of ['CQ K1ABC FN42', 'W9XYZ G4ABC IO91', 'CQ DX JA1XYZ PM95', '<W9XYZ> PJ4/K1ABC', 'W9XYZ K1ABC RR73', 'W9XYZ K1ABC -12']) {
      const s = senderOf(m);
      if (s.grid) grids.learn(s.call, s.grid);
    }
    expect(grids.gridOf('K1ABC')).toBe('FN42');
    expect(grids.gridOf('G4ABC')).toBe('IO91');
    expect(grids.gridOf('JA1XYZ')).toBe('PM95');
    expect(grids.gridOf('PJ4/K1ABC')).toBe('');
    expect(senderOf('W9XYZ K1ABC R FN42')).toEqual({ call: 'K1ABC', grid: 'FN42' });
    expect(senderOf('W9XYZ K1ABC RR73').grid).toBe('');
    grids.learn('G4ABC', 'IO91wm');
    grids.learn('G4ABC', 'IO91');
    expect(grids.gridOf('G4ABC')).toBe('IO91WM');
    grids.learn('G4ABC', 'JO01');
    expect(grids.gridOf('G4ABC')).toBe('JO01');
  });
});
