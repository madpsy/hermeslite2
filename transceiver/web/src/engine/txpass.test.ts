import { describe, expect, it } from 'vitest';
import { dragValue, dy, fx, hzText, passesAt, shapeOf, slopeText, withShape, xf } from './txpass';

describe('the passband graph', () => {
  it('maps frequency and level both ways', () => {
    expect(fx(20, 6000)).toBe(0);
    expect(fx(6000, 6000)).toBeCloseTo(1);
    expect(xf(fx(1234, 6000), 6000)).toBeCloseTo(1234);
    expect(xf(2, 6000)).toBe(6000);
    expect(dy(0)).toBe(0);
    expect(dy(-30)).toBe(0.5);
    expect(dy(-90)).toBe(1);
    expect(dy(3)).toBe(0);
  });
  it('knows its shape, and gives a filter turned back on its corner', () => {
    expect(shapeOf({ hp: 70, hpo: 4, lp: 3000, lpo: 4 })).toBe('band');
    expect(shapeOf({ hp: 70, hpo: 4, lp: 0, lpo: 4 })).toBe('high');
    expect(shapeOf({ hp: 0, hpo: 4, lp: 3000, lpo: 4 })).toBe('low');
    expect(shapeOf({ hp: 0, hpo: 4, lp: 0, lpo: 4 })).toBe('off');
    const p = { hp: 70, hpo: 2, lp: 3000, lpo: 6 };
    expect(withShape('low', p, { hp: 0, lp: 0 }, [100, 2900])).toEqual({ hp: 0, hpo: 2, lp: 3000, lpo: 6 });
    expect(withShape('band', { ...p, hp: 0 }, { hp: 90, lp: 0 }, [100, 2900])).toEqual({ hp: 90, hpo: 2, lp: 3000, lpo: 6 });
    expect(withShape('band', { hp: 0, hpo: 4, lp: 0, lpo: 4 }, { hp: 0, lp: 0 }, [100, 2900])).toEqual({ hp: 70, hpo: 4, lp: 2900, lpo: 4 });
    expect(withShape('off', p, { hp: 0, lp: 0 }, [100, 2900])).toEqual({ hp: 0, hpo: 2, lp: 0, lpo: 6 });
    expect(slopeText(4)).toBe('24 dB/oct');
  });
  it('finds what passes at −6 dB', () => {
    const c = { hz: [50, 100, 200, 400, 800, 1600, 3200, 6400], db: [-60, -20, -2, 0, 0, -1, -10, -60] };
    const [lo, hi] = passesAt(c)!;
    expect(lo).toBeGreaterThan(100);
    expect(lo).toBeLessThan(200);
    expect(hi).toBeGreaterThan(1600);
    expect(hi).toBeLessThan(3200);
    expect(passesAt({ hz: [1, 2], db: [-70, -80] })).toBeNull();
    expect(passesAt({ hz: [100, 200], db: [0, 0] })).toEqual([100, 200]);
  });
  it('keeps a dragged line in its range', () => {
    expect(dragValue('lo', 5, 100, 3000, false)).toBe(30);
    expect(dragValue('lo', 2950, 100, 3000, false)).toBe(1000);
    expect(dragValue('lo', 2850, 100, 2900, false)).toBe(1000);
    expect(dragValue('hi', 900, 300, 3000, false)).toBe(1500);
    expect(dragValue('hi', 9000, 300, 3000, false)).toBe(6000);
    expect(dragValue('hi', 9000, 0, 3000, true)).toBe(9000);
    expect(dragValue('hp', 73, 0, 0, false)).toBe(75);
    expect(dragValue('lp', 3020, 0, 0, false)).toBe(3000);
    expect(hzText(2870)).toBe('2.87 kHz');
    expect(hzText(3000)).toBe('3 kHz');
    expect(hzText(112.4)).toBe('112 Hz');
  });
});
