import { describe, expect, it } from 'vitest';
import { BEACON_BANDS, BEACONS, left, nextOn, sending, whereOf } from './beacons';
import { between } from './maidenhead';

/** The project's published schedule: the start of each beacon's first turn of the hour on 14.100, 18.110, 21.150,
 * 24.930 and 28.200 MHz. */
const PUBLISHED = `
4U1UN  00:00 00:10 00:20 00:30 00:40
VE8AT  00:10 00:20 00:30 00:40 00:50
W6WX   00:20 00:30 00:40 00:50 01:00
KH6RS  00:30 00:40 00:50 01:00 01:10
ZL6B   00:40 00:50 01:00 01:10 01:20
VK6RBP 00:50 01:00 01:10 01:20 01:30
JA2IGY 01:00 01:10 01:20 01:30 01:40
RR9O   01:10 01:20 01:30 01:40 01:50
VR2B   01:20 01:30 01:40 01:50 02:00
4S7B   01:30 01:40 01:50 02:00 02:10
ZS6DN  01:40 01:50 02:00 02:10 02:20
5Z4B   01:50 02:00 02:10 02:20 02:30
4X6TU  02:00 02:10 02:20 02:30 02:40
OH2B   02:10 02:20 02:30 02:40 02:50
CS3B   02:20 02:30 02:40 02:50 00:00
LU4AA  02:30 02:40 02:50 00:00 00:10
OA4B   02:40 02:50 00:00 00:10 00:20
YV5B   02:50 00:00 00:10 00:20 00:30`
  .trim()
  .split('\n')
  .map((l) => l.split(/\s+/));

const hour = Date.UTC(2026, 11, 24, 13);

describe('the beacons', () => {
  it('send when the published schedule says, all 18 on all five bands, through the whole cycle', () => {
    expect(PUBLISHED.map((r) => r[0])).toEqual(BEACONS.map((b) => b.call));
    for (const [n, row] of PUBLISHED.entries())
      for (const band of BEACON_BANDS.keys()) {
        const [m, s] = row[band + 1]!.split(':').map(Number);
        const start = hour + (m! * 60 + s!) * 1000;
        for (const cycle of [0, 180_000, 19 * 180_000]) {
          const t = start + cycle;
          expect([sending(band, t), sending(band, t + 9_999)], `${row[0]} on ${band}`).toEqual([n, n]);
          expect([sending(band, t - 1), sending(band, t + 10_000)]).not.toContain(n);
          expect(nextOn(n, band, t + 5_000)).toBe(t);
          expect(nextOn(n, band, t + 10_000)).toBe(t + 180_000);
          expect(nextOn(n, band, t - 1)).toBe(t);
        }
      }
  });

  it('never has two on a band, nor one on two, at any second', () => {
    for (let t = 0; t < 180; t++) {
      const on = BEACON_BANDS.map((_, b) => sending(b, hour + t * 1000));
      expect(new Set(on).size).toBe(5);
    }
    expect([left(hour), left(hour + 9_000)]).toEqual([10_000, 1_000]);
  });

  it('are where they are', () => {
    const km = (call: string) => between({ lat: 51.5, lon: -0.1 }, whereOf(BEACONS.find((b) => b.call === call)!)).km;
    expect(km('OH2B')).toBeGreaterThan(1700);
    expect(km('OH2B')).toBeLessThan(1900);
    expect(km('ZL6B')).toBeGreaterThan(18_000);
    expect(km('4U1UN')).toBeGreaterThan(5400);
    expect(km('4U1UN')).toBeLessThan(5700);
    // (each in the country it's said to be in: its square's middle is north or south as it should be)
    expect(BEACONS.filter((b) => whereOf(b).lat < 0).map((b) => b.call)).toEqual(['ZL6B', 'VK6RBP', 'ZS6DN', '5Z4B', 'LU4AA', 'OA4B']);
  });
});
