import { describe, expect, it } from 'vitest';
import { lines, range, span, tempRange, Trend } from './trend';

describe('TX trend', () => {
  it('samples only while keyed, and starts afresh at the next key-down', () => {
    const t = new Trend();
    t.push(0, false, 5, 1.1, 30);
    expect(t.samples).toEqual([]);
    t.push(1000, true, 5, 1.1, 30);
    t.push(1500, true, 5, 1.2, 30.5);
    t.push(2000, false, 0, NaN, 31);
    expect(t.samples.map((s) => s.t)).toEqual([0, 0.5]);
    t.push(9000, true, 2, NaN, 0);
    expect(t.samples).toEqual([{ t: 0, pwr: 2, swr: NaN, temp: NaN, amp: NaN }]);
    // an amplifier's temperature, when there's one
    t.push(9100, true, 650, 1.3, 31, 42);
    expect(t.samples[1]!.amp).toBe(42);
  });

  it('goes on through a key-up shorter than 2 s (VOX between words)', () => {
    const t = new Trend();
    t.push(0, true, 5, 1.1, 30);
    t.push(1000, true, 5, 1.1, 30);
    t.push(1500, false, 0, NaN, 30);
    t.push(2900, true, 4, 1.2, 30);
    expect(t.samples.map((s) => s.t)).toEqual([0, 1, 2.9]);
    expect(t.live(2000)).toBe(true);
    t.push(3000, false, 0, NaN, 30);
    expect(t.live(5000)).toBe(false);
    t.push(5100, true, 3, 1.1, 30);
    expect(t.samples.map((s) => s.t)).toEqual([0]);
  });

  it('keeps the last 10 s (and the sample at or before their start)', () => {
    const t = new Trend();
    for (let ms = 0; ms <= 15_000; ms += 100) t.push(ms, true, 1, 1, 30);
    expect(t.samples[0]!.t).toBeCloseTo(5);
    expect(t.samples[t.samples.length - 1]!.t).toBeCloseTo(15);
    expect(span(t.samples)).toEqual([5, 15]);
  });

  it('shows [0, 10] s until 10 s have passed', () => {
    const t = new Trend();
    t.push(0, true, 1, 1, 30);
    t.push(3000, true, 1, 1, 30);
    expect(span(t.samples)).toEqual([0, 10]);
  });

  it('ranges and lines', () => {
    expect(range([], 0, 5)).toEqual([0, 5]);
    expect(range([2, 6], 0, 5)[1]).toBeCloseTo(6.48);
    const [lo, hi] = tempRange([30, 30]);
    expect(lo).toBeCloseTo(29);
    expect(hi).toBeCloseTo(31);
    const t = new Trend();
    t.push(0, true, 0, 1, 30);
    t.push(5000, true, 5, NaN, 30);
    t.push(10_000, true, 5, 2, 30);
    expect(lines(t.samples, 'pwr', 100, 10, [0, 5])).toEqual(['0.0,10.0 50.0,0.0 100.0,0.0']);
    expect(lines(t.samples, 'swr', 100, 10, [1, 2])).toEqual(['0.0,10.0', '100.0,0.0']);
  });
});
