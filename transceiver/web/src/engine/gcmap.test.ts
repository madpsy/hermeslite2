import { describe, expect, it } from 'vitest';
import * as G from './gcmap';
import * as MH from './maidenhead';
import type { Entity } from './cty';

const ent = (name: string, iso2: string, prefix: string, lat: number, lon: number): Entity => ({ name, iso2, prefix, continent: 'EU', cq: 14, itu: 27, lat, lon, utc: 0, wae: false });
const ENT = [
  ent('England', 'GB', 'G', 52.77, -1.47),
  ent('Japan', 'JP', 'JA', 36.4, 138.38),
  ent('United States', 'US', 'K', 37.53, -91.67),
  ent('Australia', 'AU', 'VK', -23.7, 132.33),
  ent('Germany', 'DE', 'DL', 51, 10),
  ent('South Africa', 'ZA', 'ZS', -29.07, 22.63),
];
const ME = MH.toLatLon('IO91wm')!; // near London

describe('great-circle map arithmetic', () => {
  it('bearings, the beam across north, the long path', () => {
    expect(G.norm(-10)).toBe(350);
    expect(G.norm(725)).toBe(5);
    expect(G.diff(350, 10)).toBe(20);
    expect(G.diff(10, 350)).toBe(-20);
    expect(G.inBeam(355, 10, 40)).toBe(true);
    expect(G.inBeam(345, 10, 40)).toBe(false);
    expect(G.inBeam(30, 10, 40)).toBe(true);
    const p = G.paths(ME, { lat: 35.68, lon: 139.69 }); // Tokyo
    expect(Math.round(p.sp.deg)).toBeGreaterThan(25);
    expect(Math.round(p.sp.deg)).toBeLessThan(40);
    expect(Math.round(p.sp.km)).toBeGreaterThan(9400);
    expect(Math.round(p.sp.km)).toBeLessThan(9700);
    expect(G.norm(p.lp.deg - p.sp.deg)).toBeCloseTo(180, 6);
    expect(p.sp.km + p.lp.km).toBeCloseTo(2 * G.HALF_KM, 3);
  });

  it("the rotator's reach: stops, a −180–180 rotator, an overlap past 360", () => {
    expect(G.reaches(200, 0, 360)).toBe(true);
    expect(G.deadArc(0, 360)).toBeNull();
    expect(G.deadArc(0, 450)).toBeNull();
    expect(G.reaches(200, -180, 180)).toBe(true);
    // (a rotator stopping at 10° and 350°: north's 20° out of reach)
    expect(G.reaches(5, 10, 350)).toBe(false);
    expect(G.reaches(355, 10, 350)).toBe(false);
    expect(G.reaches(20, 10, 350)).toBe(true);
    expect(G.deadArc(10, 350)).toEqual([350, 370]);
    expect(G.deadArc(-170, 170)).toEqual([170, 190]);
  });

  it('a place as a locator, back again', () => {
    expect(G.locatorOf(MH.toLatLon('IO91wm')!)).toBe('IO91wm');
    expect(G.locatorOf(MH.toLatLon('PM95vq')!, 4)).toBe('PM95');
    expect(G.locatorOf(MH.toLatLon('FN31pr45')!, 8)).toBe('FN31pr45');
    expect(G.locatorOf({ lat: -33.86, lon: 151.21 })).toBe('QF56od');
    expect(G.locatorOf({ lat: 90, lon: 180 })).toMatch(/^RR99/);
  });

  it('countries in the beam, nearest first, our own left out; the long path; labels per band', () => {
    const east = G.countriesInBeam(ENT, ME, 40, 60, false, 'England');
    expect(east.map((c) => c.entity.name)).toEqual(['Japan']);
    const west = G.countriesInBeam(ENT, ME, 290, 60);
    expect(west.map((c) => c.entity.name)).toEqual(['United States']);
    // (the long path pointed east: what's west of us comes round the other way)
    const lpEast = G.countriesInBeam(ENT, ME, 110, 60, true);
    expect(lpEast.map((c) => c.entity.name)).toContain('United States');
    expect(lpEast[0]!.km).toBeGreaterThan(30000);
    // (north-west: England's centre, nearer than 1,000 km, in the list but not labelled on the map)
    const nw = G.countriesInBeam(ENT, ME, 320, 30);
    expect(nw[0]!.entity.name).toBe('England');
    expect(nw[0]!.km).toBeLessThan(1000);
    expect(G.labelled(nw, 3).map((c) => c.entity.name)).not.toContain('England');
    const wide = G.countriesInBeam(ENT, ME, 90, 180);
    expect(wide.map((c) => c.entity.name)).toEqual(['Germany', 'South Africa', 'Japan', 'Australia']);
    expect(wide.every((c, i) => i === 0 || c.km >= wide[i - 1]!.km)).toBe(true);
  });

  it('spots in the beam: one a call (the newest), by the locator heard, else the country', () => {
    const spots = [
      { call: 'JA1XYZ', hz: 14074000, mode: 'FT8', source: 'psk', timeMs: 1 },
      { call: 'JA1XYZ', hz: 21074000, mode: 'FT8', source: 'psk', timeMs: 5 },
      { call: 'K1ABC', hz: 14025000, mode: 'CW', source: 'rbn', timeMs: 2 },
      { call: 'VK2AAA', hz: 14200000, mode: 'SSB', source: 'cluster', timeMs: 3 },
    ];
    const country = (c: string) => (c.startsWith('JA') ? ENT[1]! : c.startsWith('K') ? ENT[2]! : c.startsWith('VK') ? ENT[3]! : null);
    const heard = (c: string) => (c === 'JA1XYZ' ? 'PM95vq' : '');
    const r = G.spotsInBeam(spots, ME, 35, 40, false, heard, country);
    expect(r.map((s) => [s.call, s.hz, s.placed])).toEqual([['JA1XYZ', 21074000, 'locator']]);
    const w = G.spotsInBeam(spots, ME, 290, 60, false, heard, country);
    expect(w.map((s) => [s.call, s.placed, s.flag])).toEqual([['K1ABC', 'country', 'US']]);
  });

  it('what the Turn-to box was given', () => {
    expect(G.asked('')).toEqual({ kind: 'empty' });
    expect(G.asked('270')).toEqual({ kind: 'angle', deg: 270 });
    expect(G.asked(' 45.5° ')).toEqual({ kind: 'angle', deg: 45.5 });
    expect(G.asked('io91wm')).toEqual({ kind: 'locator', loc: 'IO91WM' });
    expect(G.asked('JN58')).toEqual({ kind: 'locator', loc: 'JN58' });
    expect(G.asked('M9PSY')).toEqual({ kind: 'call', call: 'M9PSY' });
    // (two letters is a prefix, not a locator's field)
    expect(G.asked('JA')).toEqual({ kind: 'call', call: 'JA' });
  });

  it('resolving: QRZ.com, then the locator heard, then CTY; prefixes and names by CTY; said which', async () => {
    const asked: string[] = [];
    const l: G.Lookups = {
      qrz: async (c): Promise<Record<string, string> | null> => {
        asked.push(c);
        if (c === 'W1AW') return { lat: '41.714775', lon: '-72.727260', grid: 'FN31pr' };
        if (c === 'G4GRID') return { grid: 'IO80aa' };
        return null;
      },
      heard: (c) => (c === 'JA1HRD' ? 'PM95vq' : ''),
      cty: (c) => (c.startsWith('W') || c.startsWith('K') ? ENT[2]! : c.startsWith('JA') ? ENT[1]! : c.startsWith('G') ? ENT[0]! : null),
      entities: () => ENT,
    };
    expect(await G.resolve('300', l)).toMatchObject({ deg: 300, source: 'heading' });
    expect(await G.resolve('-30', l)).toMatchObject({ deg: 330 });
    expect(await G.resolve('FN31pr', l)).toMatchObject({ label: 'FN31PR', source: 'locator' });
    const w = await G.resolve('w1aw', l);
    expect(w).toMatchObject({ label: 'W1AW', source: 'QRZ.com (FN31pr)', flag: 'US' });
    expect(w!.where!.lat).toBeCloseTo(41.714775, 5);
    expect(await G.resolve('G4GRID', l)).toMatchObject({ source: 'QRZ.com (IO80aa)' });
    expect(await G.resolve('JA1HRD', l)).toMatchObject({ source: 'heard on the air (PM95vq)' });
    expect(await G.resolve('JA1NONE', l)).toMatchObject({ source: "CTY: Japan's centre", flag: 'JP' });
    // (a prefix and a country's name: CTY, QRZ.com not asked)
    asked.length = 0;
    expect(await G.resolve('JA', l)).toMatchObject({ source: "CTY: Japan's centre" });
    expect(await G.resolve('japan', l)).toMatchObject({ label: 'Japan', source: "CTY: Japan's centre" });
    expect(asked).toEqual([]);
    // (QRZ.com failing: on to the rest)
    const failing = { ...l, qrz: async () => Promise.reject(new Error('down')) };
    expect(await G.resolve('W1AW', failing)).toMatchObject({ source: "CTY: United States's centre" });
    expect(await G.resolve('ZZZZ', { ...l, cty: () => null })).toBeNull();
  });

  it('the turning rate, smoothed, and the arrival', () => {
    const m = new G.Motion();
    expect(m.push(0, 100, 130, false)).toEqual({ rate: 0, eta: null });
    const a = m.push(1000, 103, 130, true);
    expect(a.rate).toBeCloseTo(3, 6);
    expect(a.eta).toBeCloseTo(9, 6);
    const b = m.push(2000, 106, 130, true);
    expect(b.rate).toBeCloseTo(3, 6);
    expect(b.eta).toBeCloseTo(8, 6);
    // (stopped: no rate, no arrival)
    expect(m.push(3000, 106, 130, false)).toEqual({ rate: 0, eta: null });
  });

  it('range rings for the zoom, short of the antipode', () => {
    expect(G.rings(1)).toEqual([5000, 10000, 15000]);
    expect(G.rings(2)[0]).toBe(2500);
    // (none on the rim: the antipode's 20,015 km)
    expect(G.rings(4).at(-1)).toBe(19000);
    expect(G.rings(1).at(-1)).toBe(20000 - 5000);
  });
});
