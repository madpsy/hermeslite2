import { describe, expect, it } from 'vitest';
import { LinkLoss } from './linkloss';

describe('the radio link’s losses', () => {
  it('counts the last second’s, not the total', () => {
    const l = new LinkLoss();
    l.push(100, 50_000, 0);
    l.push(103, 56_000, 1000);
    expect(l.lost).toBe(3);
    expect(l.datagrams).toBe(6000);
    l.push(103, 62_000, 2000);
    expect(l.lost).toBe(0);
  });

  it('warns only past 1% of the second’s datagrams, for 3 s', () => {
    const l = new LinkLoss();
    l.push(0, 0, 0);
    l.push(20, 6000, 1000); // 0.3%: normal
    expect(l.warn(1000)).toBe(false);
    l.push(220, 12_000, 2000); // 200 of 6200: 3%
    expect(l.warn(2000)).toBe(true);
    l.push(220, 18_000, 3000);
    expect(l.warn(4900)).toBe(true);
    expect(l.warn(5100)).toBe(false);
  });

  it('starts again when the totals do (a new stream)', () => {
    const l = new LinkLoss();
    l.push(500, 900_000, 0);
    l.push(2, 6000, 1000);
    expect(l.lost).toBe(0);
    l.push(4, 12_000, 2000);
    expect(l.lost).toBe(2);
  });
});
