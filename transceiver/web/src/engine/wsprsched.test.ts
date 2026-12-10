import { describe, expect, it } from 'vitest';
import { WsprScheduler } from './wsprsched';
import VECTORS from './wsprsched.vectors.txt?raw';

/** C's rand() as the reference run had it (an LCG, seeded per table). */
function lcg(seed: number) {
  let x = seed >>> 0;
  return () => {
    x = (Math.imul(x, 1103515245) + 12345) >>> 0;
    return (x >>> 1) & 0x7fffffff;
  };
}

describe("WSJT-X's WSPR scheduler", () => {
  it('makes the tables WsprTxScheduler.cpp makes, from the same random numbers', () => {
    // (wsprsched.vectors.txt: WSPR/WsprTxScheduler.cpp's create_tx_schedule, rand() the LCG above: pct, seed, table)
    const lines = VECTORS.trim().split('\n');
    expect(lines.length).toBe(96);
    for (const line of lines) {
      const [pct, seed, want] = line.split(' ');
      const s = new WsprScheduler(lcg(Number(seed)));
      s.create(Number(pct));
      expect(s.table().join(''), `${pct}% seed ${seed}`).toBe(want);
    }
  });

  it('none at 0%; reads the period 30 s ahead; 100% always', () => {
    const s = new WsprScheduler(lcg(3));
    s.create(0);
    expect(s.table().every((x) => x === 0)).toBe(true);
    const at = Date.UTC(2026, 11, 10, 9, 59, 40); // 30 s on is 10:00:10: the next block's first period
    s.next(20, at);
    expect(s.next(20, at)).toBe(s.table()[0] === 1);
    expect(s.nextIsTx(100, at)).toBe(true);
  });
});
