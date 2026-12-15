import { describe, expect, it } from 'vitest';
import { kmTile, median, mostAndFewest, perContinent, rankCountries } from './mapstats';
import type { Entity } from './cty';

const ent = (name: string, continent = 'EU'): Entity => ({ name, iso2: 'XX', prefix: '', continent, cq: 0, itu: 0, lat: 0, lon: 0 }) as Entity;
const E: Record<string, Entity> = { G: ent('England'), F: ent('France'), K: ent('United States', 'NA'), VK: ent('Australia', 'OC') };
type S = { call: string; snr: number | null; km: number | null };
const s = (call: string, snr: number | null, km: number | null = null): S => ({ call, snr, km });
const opts = { entity: (x: S) => E[x.call.replace(/\d.*/, '')] ?? null, best: (x: S) => x.snr, km: (x: S) => x.km };

describe('countries ranked', () => {
  it('counts each country, most first, equals by the best signal then by name; unknown ones left out', () => {
    const r = rankCountries([s('G1A', -10), s('F1A', -3), s('G2B', -20), s('K1A', 2), s('ZZ9', 5), s('VK2A', 2)], opts);
    expect(r.map((c) => [c.name, c.n, c.best])).toEqual([
      ['England', 2, -10],
      ['Australia', 1, 2],
      ['United States', 1, 2],
      ['France', 1, -3],
    ]);
  });
  it('picks the furthest of each to show; the first when none has a distance', () => {
    const r = rankCountries([s('G1A', 0, 100), s('G2B', 0, 900), s('G3C', 0, 300), s('F1A', 0), s('F2B', 0)], opts);
    expect(r.find((c) => c.name === 'England')!.pick.call).toBe('G2B');
    expect(r.find((c) => c.name === 'France')!.pick.call).toBe('F1A');
  });
  it('a weight counts QSOs rather than stations; no best figure is null', () => {
    const r = rankCountries([s('G1A', null), s('F1A', null)], { entity: opts.entity, weight: (x) => (x.call === 'F1A' ? 7 : 2) });
    expect(r.map((c) => [c.name, c.n, c.best])).toEqual([
      ['France', 7, null],
      ['England', 2, null],
    ]);
  });
});

describe('the most and the fewest', () => {
  const list = Array.from({ length: 13 }, (_, i) => i);
  it('five of each from the ends, none in both', () => {
    expect(mostAndFewest(list)).toEqual({ most: [0, 1, 2, 3, 4], fewest: [8, 9, 10, 11, 12] });
  });
  it('ten or fewer: all as the most', () => {
    expect(mostAndFewest(list.slice(0, 10))).toEqual({ most: list.slice(0, 10), fewest: [] });
    expect(mostAndFewest(list.slice(0, 11)).fewest).toEqual([6, 7, 8, 9, 10]);
    expect(mostAndFewest([])).toEqual({ most: [], fewest: [] });
  });
});

describe('the other figures', () => {
  it('countries per continent', () => {
    expect([...perContinent([{ continent: 'EU' }, { continent: 'NA' }, { continent: 'EU' }])]).toEqual([
      ['EU', 2],
      ['NA', 1],
    ]);
  });
  it('the median, rounded', () => {
    expect(median([])).toBeNull();
    expect(median([-5, 3, -20])).toBe(-5);
    expect(median([-4, -1])).toBe(-2); // (-2.5: Math.round goes up)
  });
  it('distances as the tiles show them', () => {
    expect(kmTile(987.4)).toBe('987');
    expect(kmTile(9876)).toBe('9,876');
    expect(kmTile(12_499)).toBe('12k');
  });
});
