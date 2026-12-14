import { describe, expect, it } from 'vitest';
import * as v from './vfo';

describe('vfo', () => {
  const p = (on: boolean, hz: number) => ({ freqMhz: 14_225_000_000n, rit: { on, hz } });

  it('listens at the dial plus the RIT, only while it is on', () => {
    expect(v.rxHz(p(true, 120))).toBe(14_225_120);
    expect(v.rxHz(p(false, 120))).toBe(14_225_000);
    expect(v.dialHz(p(true, 120))).toBe(14_225_000);
    expect(v.ritHz(undefined)).toBe(0);
    expect(v.rxHz({ freqMhz: 7_074_000_000n })).toBe(7_074_000);
  });

  it('steps onto the grid: 10 Hz, 1 Hz fine, 100 Hz coarse, both ways', () => {
    expect(v.stepOffset(0, 1)).toBe(10);
    expect(v.stepOffset(14, 1)).toBe(20);
    expect(v.stepOffset(14, -1)).toBe(10);
    expect(v.stepOffset(-14, -1)).toBe(-20);
    expect(v.stepOffset(5, 1, 'fine')).toBe(6);
    expect(v.stepOffset(150, 1, 'coarse')).toBe(200);
    expect(v.stepOffset(150, -1, 'coarse')).toBe(100);
    expect(v.stepOffset(9_995, 1)).toBe(9_999);
    expect(v.stepOffset(-9_999, -1, 'coarse')).toBe(-9_999);
  });

  it('formats and parses what the operator sees and types', () => {
    expect(v.fmtOffset(0)).toBe('0');
    expect(v.fmtOffset(1250)).toBe('+1,250');
    expect(v.fmtOffset(-300)).toBe('−300');
    expect(v.parseOffset('120')).toBe(120);
    expect(v.parseOffset('−300')).toBe(-300);
    expect(v.parseOffset('-1.2k')).toBe(-1200);
    expect(v.parseOffset('+1,250 Hz')).toBe(1250);
    expect(v.parseOffset('25k')).toBe(9999);
    expect(v.parseOffset('abc')).toBeNull();
    expect(v.parseOffset('')).toBeNull();
    // Round trip.
    for (const hz of [0, 7, -7, 1250, -9999]) expect(v.parseOffset(v.fmtOffset(hz))).toBe(hz);
  });

  it('builds fast steps on each other, not on a late echo, then follows the server', () => {
    const p = new v.Pending<number>(800);
    // Five steps 20 ms apart; the server's echo lags (still 0, then 10).
    let server = 0;
    let hz = p.get(server, 0);
    for (let i = 0; i < 5; i++) {
      hz = v.stepOffset(p.get(server, i * 20), 1);
      p.set(hz, i * 20);
      if (i === 2) server = 10;
    }
    expect(hz).toBe(50);
    expect(p.get(server, 200)).toBe(50);
    // Once the hold is over, the server's value (here it caught up).
    expect(p.get(50, 1200)).toBe(50);
    expect(p.get(30, 1200)).toBe(30);
  });
});
