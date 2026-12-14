import { describe, expect, it } from 'vitest';
import { BANDS, coordinatedBand, emptyTable, grayline, grid2deg, Hopper, RX_ONLY, TUNE } from './wsprhop';

/** The minutes (UTC) of a day where grayline() gives `p`, as [first, last]. */
function span(y: number, m: number, d: number, grid: string, gray: number, p: number): [number, number] {
  const day = Date.UTC(y, m - 1, d);
  const hits: number[] = [];
  for (let min = 0; min < 1440; min++) if (grayline(day + min * 60000, grid, gray) === p) hits.push(min);
  return [hits[0]!, hits.at(-1)!];
}
const hm = (min: number) => min / 60;

describe("WSJT-X's band hopping", () => {
  it('grid2deg: a locator to its middle (West longitude, North latitude)', () => {
    const a = grid2deg('FN42');
    expect(a.west).toBeCloseTo(70.958, 2);
    expect(a.lat).toBeCloseTo(42.521, 2);
    const b = grid2deg('IO91wm');
    expect(b.west).toBeCloseTo(0.125, 3);
    expect(b.lat).toBeCloseTo(51.521, 3);
  });

  it('grayline: sunrise and sunset where the almanac has them (London, the solstices)', () => {
    // Published: 21 June 2026 sunrise 03:43, sunset 20:21 UTC; 21 December 2026 08:04 and 15:54 UTC.
    // With a 2-minute grayline the sunrise and sunset periods are the minute or two around each.
    const [r0] = span(2026, 6, 21, 'IO91wm', 2, 0);
    const [s0] = span(2026, 6, 21, 'IO91wm', 2, 2);
    expect(Math.abs(hm(r0) - (3 + 43 / 60))).toBeLessThan(3 / 60);
    expect(Math.abs(hm(s0) - (20 + 21 / 60))).toBeLessThan(3 / 60);
    const [w0] = span(2026, 12, 21, 'IO91wm', 2, 0);
    const [v0] = span(2026, 12, 21, 'IO91wm', 2, 2);
    expect(Math.abs(hm(w0) - (8 + 4 / 60))).toBeLessThan(3 / 60);
    expect(Math.abs(hm(v0) - (15 + 54 / 60))).toBeLessThan(3 / 60);
    // The default hour: half an hour either side of sunrise.
    const [a, b] = span(2026, 6, 21, 'IO91wm', 60, 0);
    expect(b - a).toBeGreaterThanOrEqual(58);
    expect(b - a).toBeLessThanOrEqual(61);
    expect(grayline(Date.UTC(2026, 5, 21, 12), 'IO91wm', 60)).toBe(1);
    expect(grayline(Date.UTC(2026, 5, 21, 0), 'IO91wm', 60)).toBe(3);
  });

  it('the coordinated schedule: the n-th two minutes of each 20 on the n-th band (read 30 s ahead)', () => {
    expect(coordinatedBand(Date.UTC(2026, 11, 10, 18, 9, 54))).toBe(5); // the 18:10 period: 20 m
    expect(BANDS[coordinatedBand(Date.UTC(2026, 11, 10, 18, 19, 54))]).toBe('160 m'); // 18:20
    expect(BANDS[coordinatedBand(Date.UTC(2026, 11, 10, 18, 17, 54))]).toBe('10 m'); // 18:18
  });

  const at = (min: number) => Date.UTC(2026, 5, 21, 12, min - 1, 54); // (12:00 in London: Day)

  it('goes to the coordinated band when it is one of the period’s', () => {
    const t = emptyTable();
    t[1] = t[1]!.map(() => true);
    const h = new Hopper();
    const got = [0, 2, 4, 6, 8, 10, 12, 14, 16, 18].map((m) => h.next({ nowMs: at(m), grid: 'IO91wm', grayMin: 60, table: t, txEnabled: false, isTx: () => false }));
    expect(got.map((g) => g.band)).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    expect(got.every((g) => g.period === 'Day' && !g.tune && !g.txNext)).toBe(true);
  });

  it('otherwise takes the period’s bands in a random order, each once before any again', () => {
    const t = emptyTable();
    for (const b of [3, 5, 7]) t[1]![b] = true; // 40, 20, 15 m
    const h = new Hopper();
    // periods on 160 m, 80 m, 60 m, 30 m, 17 m, 12 m: none of them ticked
    const seen: number[] = [];
    for (const m of [0, 2, 4, 8, 12, 16]) seen.push(h.next({ nowMs: at(m), grid: 'IO91wm', grayMin: 60, table: t, txEnabled: false, isTx: () => false }).band);
    expect([...seen.slice(0, 3)].sort()).toEqual([3, 5, 7]);
    expect([...seen.slice(3, 6)].sort()).toEqual([3, 5, 7]);
    // none ticked at all: stays (-1)
    expect(new Hopper().next({ nowMs: at(0), grid: 'IO91wm', grayMin: 60, table: emptyTable(), txEnabled: true, isTx: () => true }).band).toBe(-1);
  });

  it('transmits only with Tx enabled and not on a receive-only band; tunes first where asked', () => {
    const t = emptyTable();
    t[1]![5] = true;
    t[1]![3] = true;
    t[TUNE]![5] = true;
    t[RX_ONLY]![3] = true;
    const h = new Hopper();
    const on20 = (txEnabled: boolean) => h.next({ nowMs: at(10), grid: 'IO91wm', grayMin: 60, table: t, txEnabled, isTx: () => true });
    expect(on20(true)).toEqual({ period: 'Day', band: 5, tune: true, txNext: true });
    expect(on20(false)).toEqual({ period: 'Day', band: 5, tune: false, txNext: false });
    const on40 = h.next({ nowMs: at(6), grid: 'IO91wm', grayMin: 60, table: t, txEnabled: true, isTx: () => true });
    expect(on40).toEqual({ period: 'Day', band: 3, tune: false, txNext: false });
    // (the scheduler is asked even when Tx is off, as WSJT-X does: its table moves on either way)
    let asked = 0;
    h.next({ nowMs: at(10), grid: 'IO91wm', grayMin: 60, table: t, txEnabled: false, isTx: () => (asked++, true) });
    expect(asked).toBe(1);
  });
});
