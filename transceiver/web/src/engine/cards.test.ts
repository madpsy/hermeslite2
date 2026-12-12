import { describe, expect, it } from 'vitest';
import { columnsFor, columnsOf, columnWidth, GAP, place } from './cards';

describe('cards in columns', () => {
  it('as many columns as fit, one at least', () => {
    expect([0, 200, 509, 510, 770, 1051].map(columnsFor)).toEqual([1, 1, 1, 2, 3, 4]);
    expect(columnWidth(1051, 4)).toBe(255);
  });
  it('keeps the order, and the tallest column as short as can be', () => {
    expect(columnsOf([100, 100, 100, 100], 2)).toEqual([0, 0, 1, 1]);
    expect(columnsOf([300, 100, 100, 100], 2)).toEqual([0, 1, 1, 1]);
    expect(columnsOf([50, 50, 50], 1)).toEqual([0, 0, 0]);
    expect(columnsOf([], 4)).toEqual([]);
  });
  it('never more columns than asked, against every way of splitting them', () => {
    const hs = [199, 91, 243, 177, 251, 209, 151, 157, 233, 187, 179];
    const tall = (cols: number[]) => {
      const t: number[] = [];
      cols.forEach((c, i) => (t[c] = (t[c] === undefined ? 0 : t[c]! + GAP) + hs[i]!));
      return Math.max(...t);
    };
    for (let n = 1; n <= 5; n++) {
      let best = Infinity;
      for (let m = 0; m < 2 ** (hs.length - 1); m++) {
        let c = 0;
        const cols = hs.map((_, i) => (i > 0 && (m >> (i - 1)) & 1 ? ++c : c));
        if (c < n) best = Math.min(best, tall(cols));
      }
      const got = columnsOf(hs, n);
      expect(Math.max(...got)).toBeLessThan(n);
      expect(tall(got)).toBeLessThanOrEqual(best + 0.5);
    }
  });
  it('places them down each column, a gap between', () => {
    const p = place([100, 100, 150], 2, 255);
    expect(p.at).toEqual([{ x: 0, y: 0 }, { x: 0, y: 110 }, { x: 265, y: 0 }]);
    expect(p.height).toBe(220);
  });
});
