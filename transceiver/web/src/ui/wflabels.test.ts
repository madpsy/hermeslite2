import { describe, expect, it } from 'vitest';
import { placeLabels } from './wflabels';

const at = (x: { f: number }) => x.f;
const name = (x: { c: string }) => x.c;
const over = (l: { item: { c: string }; left: number; top: number }[]) =>
  l.some((a, i) => l.some((b, k) => i < k && a.top === b.top && a.left < b.left + b.item.c.length * 6.7 + 10 && b.left < a.left + a.item.c.length * 6.7 + 10));

describe('calls over a waterfall', () => {
  it('at their frequencies on the first row, on another where two would meet', () => {
    const l = placeLabels([{ c: 'G4XYZ', f: 0.1 }, { c: 'K1ABC', f: 0.5 }, { c: 'OK1XYZ', f: 0.51 }], at, name, 800);
    expect(l.map((x) => [x.item.c, x.left, x.top])).toEqual([['G4XYZ', 78, 4], ['K1ABC', 398, 4], ['OK1XYZ', 406, 22]]);
  });

  it('never over one another, the first given kept, all inside', () => {
    for (const w of [250, 380, 800]) {
      const items = Array.from({ length: 30 }, (_, i) => ({ c: `K${i % 10}ABC`, f: (i * 37 % 100) / 99 }));
      const l = placeLabels(items, at, name, w);
      expect(over(l)).toBe(false);
      expect(l.map((x) => x.item)).toContain(items[0]);
      // the same ones in another order: each where it was
      const same = placeLabels(l.map((x) => x.item).reverse(), at, name, w);
      expect(same).toEqual(l);
      expect(l.every((x) => x.left >= 0 && x.left + 43.5 <= w + 1e-6)).toBe(true);
      expect(l.length).toBeGreaterThan(w / 30);
    }
  });

  it('none on another where there’s no room at all', () => {
    expect(placeLabels(Array.from({ length: 9 }, () => ({ c: 'G4XYZ', f: 0.5 })), at, name, 380).map((x) => x.top)).toEqual([4, 22, 40, 58]);
  });
});
