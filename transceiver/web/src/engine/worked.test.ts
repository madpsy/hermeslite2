import { describe, expect, it } from 'vitest';
import type { Index } from './logfields';
import { CQ_ANSWER_MS, cqNow, grid4, gridBounds, neededOf, workedOn, type PlaceOf } from './worked';

const PLACES: Record<string, { name: string; continent: string; iso2: string }> = {
  G: { name: 'England', continent: 'EU', iso2: 'GB' },
  F: { name: 'France', continent: 'EU', iso2: 'FR' },
  K: { name: 'United States', continent: 'NA', iso2: 'US' },
  JA: { name: 'Japan', continent: 'AS', iso2: 'JP' },
};
const placeOf: PlaceOf = (call) => PLACES[call.slice(0, 2)] ?? PLACES[call[0]!] ?? null;

function index(rows: [number, number, string, number, string, string, string][]): Index {
  return {
    version: 1,
    id: rows.map((r) => r[0]),
    book: rows.map((r) => r[1]),
    call: rows.map((r) => r[2]),
    at: rows.map((r) => r[3]),
    band: rows.map((r) => r[4]),
    mode: rows.map((r) => r[5]),
    grid: rows.map((r) => r[6]),
  };
}

const IDX = index([
  [1, 1, 'G4ABC', 1000, '20m', 'FT8', 'IO91wm'],
  [2, 1, 'F6ARS', 2000, '20m', 'FT4', 'jn38'],
  [3, 1, 'K1ABC', 3000, '40m', 'FT8', 'FN42'],
  [4, 1, 'G4XYZ', 4000, '20m', 'SSB', 'IO92'],
  [5, 2, 'JA1ABC', 5000, '20m', 'FT8', 'PM95'],
  [6, 1, 'G4ABC', 6000, '20m', 'FT8', ''],
  [7, 1, 'F5ZZZ', 7000, '20m', 'FT8', ''],
]);

describe('worked on a band', () => {
  it('reads 4-character squares, and their corners', () => {
    expect(grid4(' io91wm ')).toBe('IO91');
    expect(grid4('RR73')).toBe('');
    expect(grid4('IO9')).toBe('');
    expect(gridBounds('IO91')).toEqual([
      [51, -2],
      [52, 0],
    ]);
    expect(gridBounds('AA00')).toEqual([
      [-90, -180],
      [-89, -178],
    ]);
    expect(gridBounds('')).toBeNull();
  });

  it('counts the logbook’s FT8 and FT4 QSOs on the band: countries, squares, continents', () => {
    const w = workedOn(IDX, 1, '20m', 'ft', placeOf, (c) => (c === 'F5ZZZ' ? 'JN18' : ''));
    expect(w.qsos).toBe(4);
    expect([...w.countries.keys()].sort()).toEqual(['England', 'France']);
    expect(w.countries.get('France')!.calls).toEqual(['F5ZZZ', 'F6ARS']);
    expect(w.countries.get('England')).toMatchObject({ n: 2, calls: ['G4ABC'] });
    // (a square logged; else the one heard from the call)
    expect([...w.grids.keys()].sort()).toEqual(['IO91', 'JN18', 'JN38']);
    expect([...w.continents]).toEqual(['EU']);
  });

  it('any mode, any band; another logbook’s QSOs never count', () => {
    expect(workedOn(IDX, 1, '20m', 'any', placeOf, () => '').grids.has('IO92')).toBe(true);
    const all = workedOn(IDX, 1, '', 'ft', placeOf, () => '');
    expect([...all.continents].sort()).toEqual(['EU', 'NA']);
    expect(all.countries.has('Japan')).toBe(false);
    expect(workedOn(IDX, 2, '20m', 'ft', placeOf, () => '').countries.has('Japan')).toBe(true);
  });

  it('heard and new: a country first, then a square; the strongest first; unknowns never new', () => {
    const w = workedOn(IDX, 1, '20m', 'ft', placeOf, () => '');
    const heard = [
      { call: 'G4NEW', grid: 'IO83', snr: -3, lastMs: 1 },
      { call: 'G4OLD', grid: 'IO91', snr: 5, lastMs: 1 },
      { call: 'K9AAA', grid: '', snr: -15, lastMs: 1 },
      { call: 'JA2BBB', grid: 'PM85', snr: -5, lastMs: 1 },
      { call: 'G4QRP', grid: '', snr: 0, lastMs: 1 },
      { call: 'ZZ9ZZZ', grid: '', snr: 0, lastMs: 1 },
    ];
    const n = neededOf(heard, w, placeOf, (c) => (c === 'K9AAA' ? 'EN52' : ''));
    expect(n.map((x) => [x.heard.call, x.need, x.grid, x.newContinent])).toEqual([
      ['JA2BBB', 'dxcc', 'PM85', true],
      ['K9AAA', 'dxcc', 'EN52', true],
      ['G4NEW', 'grid', 'IO83', false],
    ]);
  });

  it('a CQ answerable: the station’s newest decode, a CQ, in the last 2 minutes', () => {
    const sender = (m: string) => (m.startsWith('CQ') ? m.split(' ').slice(-2, -1)[0]! : m.split(' ')[1]!);
    const d = (periodMs: number, message: string) => ({ periodMs, message });
    const heard = [d(0, 'CQ JA1XYZ PM95'), d(15_000, 'CQ DX K1ABC FN42'), d(30_000, 'G4AAA JA1XYZ -12'), d(45_000, 'CQ ZS6AB KG44')];
    const now = 60_000;
    expect(cqNow(heard, 'K1ABC', now, CQ_ANSWER_MS, sender)).toBe(heard[1]);
    // (gone on to a QSO since)
    expect(cqNow(heard, 'JA1XYZ', now, CQ_ANSWER_MS, sender)).toBeNull();
    // (too old)
    expect(cqNow(heard, 'K1ABC', 15_000 + CQ_ANSWER_MS + 1, CQ_ANSWER_MS, sender)).toBeNull();
    expect(cqNow(heard, 'ZS6AB', 45_000 + CQ_ANSWER_MS, CQ_ANSWER_MS, sender)).toBe(heard[3]);
    expect(cqNow(heard, 'VK2ABC', now, CQ_ANSWER_MS, sender)).toBeNull();
  });
});
