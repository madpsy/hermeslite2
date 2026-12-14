import { beforeEach, describe, expect, it } from 'vitest';
import { feed, forget, heardReport, HOLD_MS, readability, rst } from './report';

const HF = 14_025_000;

describe('a signal report from what was heard', () => {
  beforeEach(() => forget());

  it('S from the meter (S9 = -73 dBm on HF, -93 above 30 MHz), R from the SNR, T 9', () => {
    expect(rst(-73, 20, HF)).toBe('599');
    expect(rst(-50, 20, HF)).toBe('599'); // (S9+20 is still 9)
    expect(rst(-85, 8, HF)).toBe('479');
    expect(rst(-130, -3, HF)).toBe('119'); // (S1 at the least)
    expect(rst(-93, 20, 50_100_000)).toBe('599');
    expect([readability(15), readability(6), readability(3), readability(0), readability(-1), readability(NaN)]).toEqual([5, 4, 3, 2, 1, 5]);
  });

  it('holds the strongest heard in the last ten seconds: the other station has stopped when the report goes', () => {
    feed(1, -79, 10, 0); // their over: S8, SNR 10
    feed(1, -110, 1, 1000); // then only noise
    expect(heardReport(1, HF, 2000)).toEqual({ rst: '489', dbm: -79, snr: 10 });
    // after the hold, the noise has gone too: nothing heard
    expect(heardReport(1, HF, 1000 + HOLD_MS + 1)).toBeNull();
    feed(1, -110, 1, 20_000);
    expect(heardReport(1, HF, 20_000)!.rst).toBe('229');
  });

  it('nothing for a receiver not heard, or none', () => {
    feed(1, -73, 20, 0);
    feed(2, NaN, 20, 0); // (no reading)
    expect([heardReport(2, HF, 0), heardReport(null, HF, 0), heardReport(1, HF, 0)?.rst]).toEqual([null, null, '599']);
  });
});
