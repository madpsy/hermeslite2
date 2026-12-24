import { afterEach, describe, expect, it, vi } from 'vitest';
import * as M from './propmap';
import type { ReachAnswer } from './openings';

const px = (pic: Uint8ClampedArray, lat: number, lon: number) => {
  const x = Math.floor(((lon + 180) / 360) * M.W);
  const m = Math.log(Math.tan(Math.PI / 4 + (lat * Math.PI) / 360));
  const y = Math.floor(((1 - m / Math.PI) / 2) * M.H);
  return [...pic.slice((y * M.W + x) * 4, (y * M.W + x) * 4 + 4)];
};

describe('the pictures', () => {
  it('how far a band reaches: a ring round the station, the skip zone clear', () => {
    const km = [500, 1000, 1500, 2000, 2500, 3000];
    const r: ReachAnswer = { month: 1, sunspots: { r12: 1, from: 'flux' }, bands: [], hour: 0, bearings: 8, km, open: [] };
    // (good from 1,500 to 2,000 km)
    const open = new Uint8Array(8 * 6).map((_, i) => ([0, 0, 100, 100, 30, 0] as number[])[i % 6]!);
    const at = M.polar({ lat: 50, lon: 0 });
    const pic = M.reachImage(r, open, at);
    expect(px(pic, 50, 0)[3]).toBe(0);
    expect(px(pic, 34, 0).slice(0, 3)).toEqual(M.REACH_RGB.good);
    expect(px(pic, 50 - 2500 / 111.2, 0).slice(0, 3)).toEqual(M.REACH_RGB.poor);
    expect(px(pic, -40, 0)[3]).toBe(0);
    // (over the date line, from Fiji)
    const fiji = M.reachImage(r, open, M.polar({ lat: -18, lon: 178 }));
    expect(px(fiji, -18, 178 + 16 - 360).slice(0, 3)).toEqual(M.REACH_RGB.good);
  });

  it('the aurora: its grid from the Greenwich meridian eastward, from the South Pole up', () => {
    const grid = new Uint8Array(180 * 181);
    // (60° N, 100° W: 260° E)
    grid[130 * 181 + 150] = 60;
    expect(M.auroraAt(grid, { lat: 60, lon: -100 })).toBe(60);
    expect(M.auroraAt(grid, { lat: 60, lon: 100 })).toBe(0);
    expect(M.auroraAt(grid, { lat: 90, lon: 180 })).toBe(0);
    const pic = M.auroraImage(grid);
    expect(px(pic, 60, -99.9)).toEqual([...M.AURORA_RGB, 210]);
    expect(px(pic, 60, 100)[3]).toBe(0);
  });

  it('the absorption: from the band chosen up', () => {
    const lats = Array.from({ length: 90 }, (_, i) => 89 - 2 * i);
    const lons = Array.from({ length: 90 }, (_, i) => -178 + 4 * i);
    const a = { lats, lons, most: 20, mhz: lats.map((la) => lons.map((lo) => (Math.hypot(la - 10, lo - 30) < 20 ? 20 : 0))) };
    expect(M.absorptionAt(a, { lat: 10, lon: 30 })).toBe(20);
    expect(M.absorptionAt(a, { lat: -89.9, lon: -180 })).toBe(0);
    expect(px(M.absorptionImage(a, 14), 10, 30)[3]).toBeGreaterThan(60);
    expect(px(M.absorptionImage(a, 28), 10, 30)[3]).toBe(0);
  });
});

describe('the layers', () => {
  afterEach(() => vi.unstubAllGlobals());
  const d = M.LAYERS[0]!;
  const now = Date.UTC(2026, 11, 24, 12);
  it('say their age, or why there is nothing', () => {
    expect(M.layerText(d, null, '', now).text).toBe('Measured MUF: asking…');
    expect(M.layerText(d, null, 'Failed to fetch', now)).toEqual({ text: 'Measured MUF: this server can’t be reached', bad: true });
    expect(M.layerText(d, { data: { atMs: now - 600_000 }, fetchedMs: now, error: null }, '', now)).toEqual({ text: 'Measured MUF: 10 min old', bad: false });
    expect(M.layerText(d, { data: null, fetchedMs: 0, error: 'timed out' }, '', now)).toEqual({ text: 'Measured MUF: no news from prop.kc2g.com (timed out)', bad: true });
    expect(M.layerText(d, { data: { atMs: now - 7_200_000 }, fetchedMs: now, error: 'said 503' }, '', now).text).toBe('Measured MUF: no news from prop.kc2g.com (said 503); the last known shown, 2 h old');
  });
  it('kept by name, a wrong one dropped', () => {
    expect(M.cleanLayers(['aurora', 'x', 'muf'])).toEqual(['muf', 'aurora']);
    expect(M.cleanLayers('muf')).toBeUndefined();
  });
  it('asked of the server; its refusal is a failure', async () => {
    vi.stubGlobal('fetch', async (u: string) => (u === '/api/prop/layer/muf' ? new Response('{"data":null,"fetchedMs":0,"error":"x"}') : new Response('', { status: 404 })));
    expect((await M.fetchLayer('muf')).error).toBe('x');
    await expect(M.fetchLayer('aurora')).rejects.toThrow('404');
  });
});
