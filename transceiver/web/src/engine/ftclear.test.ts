import { describe, expect, it } from 'vitest';
import { clearSpot, clearTxFreq, inMyCycle, isClear, myCycle, pickTxFreq } from './ftclear';

describe('a clear Tx frequency for CQ', () => {
  it('stays put when clear', () => {
    expect(clearTxFreq([500, 900, 1600], 50, 1200)).toBe(1200);
    expect(clearTxFreq([], 50, 1500)).toBe(1500);
  });

  it('moves to the middle of the widest gap when not', () => {
    // with the guard: 490–560, 1170–1240, 1210–1280, 1990–2060 busy; the gaps 300–490 (190), 560–1170 (610),
    // 1280–1990 (710), 2060–2700 (640): the widest 1280–1990
    const heard = [500, 1180, 1220, 2000];
    const f = clearTxFreq(heard, 50, 1200);
    expect(f).toBe(Math.round((1280 + 1990) / 2 - 25));
    // and what it picked is clear of every one, with the guard
    for (const h of heard) expect(f + 50 + 10 <= h || f >= h + 50 + 10).toBe(true);
  });

  it('keeps inside the band, and stays when there is no room', () => {
    // the whole band busy
    const wall = Array.from({ length: 40 }, (_, i) => 300 + i * 60);
    expect(clearTxFreq(wall, 50, 1000)).toBe(1000);
    // the current one off the band's edge: moved in
    const f = clearTxFreq([], 50, 2690);
    expect(f).toBeGreaterThanOrEqual(300);
    expect(f + 50).toBeLessThanOrEqual(2700);
    // FT4's wider signal: a 90 Hz gap is too small, a 120 Hz one fits
    expect(clearTxFreq([300, 400], 83.3, 320, 300, 2700)).toBeGreaterThan(490);
  });

  it('takes my own cycle: every other period back, the heard ones, newest first', () => {
    const P = 15_000;
    const S = 600_000;
    const heard = new Map<number, number[]>([
      [S - P, [111]], // the other cycle: not mine
      [S - 2 * P, [222]],
      [S - 4 * P, [444]],
      [S - 6 * P, [666]],
    ]);
    expect(myCycle(heard, S, P)).toEqual([[222], [444]]);
    // one transmitted in (not heard): the next one back
    heard.delete(S - 2 * P);
    expect(myCycle(heard, S, P)).toEqual([[444], [666]]);
    expect(myCycle(new Map(), S, P)).toEqual([]);
  });

  it('moves only when my cycle\'s newest period has someone on it, and only if there is somewhere to go', () => {
    // newest clear at 1500 (the one before had someone there): stays
    expect(pickTxFreq([[800], [1500]], 50, 1500)).toBe(1500);
    // newest busy at 1500: moves, clear of both periods (2000 heard only in the older one is kept clear of too)
    const f = pickTxFreq([[1480, 1000], [2000]], 50, 1500);
    expect(isClear([1480, 1000, 2000], 50, f)).toBe(true);
    expect(f).not.toBe(1500);
    // no gap in both together: clear of the newest alone
    const wall = Array.from({ length: 40 }, (_, i) => 300 + i * 60);
    const g = pickTxFreq([[1480], wall], 50, 1500);
    expect(isClear([1480], 50, g)).toBe(true);
    // no gap anywhere: stays
    expect(pickTxFreq([[...wall, 1490]], 50, 1500)).toBe(1500);
    // nothing heard of my cycle yet: stays
    expect(pickTxFreq([], 50, 1500)).toBe(1500);
  });

  it('knows my cycle from Tx even/1st (FT8 15 s, FT4 7.5 s)', () => {
    const T = Date.UTC(2026, 11, 11, 18, 0, 0);
    expect([0, 15, 30, 45].map((s) => inMyCycle(T + s * 1000, 15_000, true))).toEqual([true, false, true, false]);
    expect([0, 15, 30, 45].map((s) => inMyCycle(T + s * 1000, 15_000, false))).toEqual([false, true, false, true]);
    expect([0, 7.5, 15, 22.5].map((s) => inMyCycle(T + s * 1000, 7_500, true))).toEqual([true, false, true, false]);
  });
});

describe('the quietest Tx frequency, by interference', () => {
  it('a weak signal grazing an edge costs next to nothing; a strong one on top, its power', async () => {
    const { interference } = await import('./ftclear');
    expect(interference([{ hz: 1055, snr: -20 }], 50, 1000)).toBeCloseTo(0.01 * 0.1);
    expect(interference([{ hz: 1000, snr: 10 }], 50, 1000)).toBeCloseTo(10);
    expect(interference([{ hz: 1100, snr: 10 }], 50, 1000)).toBe(0);
    expect(interference([{ hz: 1050, snr: 10 }], 50, 1000)).toBeGreaterThan(0);
  });
  it('moves at least 100 Hz, to the least interference, and prefers slight overlap with a weak one to a strong one', async () => {
    const { quietestTxFreq, LO_HZ, HI_HZ } = await import('./ftclear');
    // the band full every 60 Hz, strong, but for weak ones around 2000
    const heard = [];
    for (let f = LO_HZ; f < HI_HZ; f += 60) heard.push({ hz: f, snr: f > 1900 && f < 2100 ? -18 : 5 });
    const f = quietestTxFreq(heard, 50, 1000);
    expect(f).toBeGreaterThan(1880);
    expect(f).toBeLessThan(2120);
    expect(quietestTxFreq([], 50, 1350)).not.toBe(1350);
    expect(Math.abs(quietestTxFreq([], 50, 1350) - 1350)).toBeGreaterThanOrEqual(100);
  });
});

describe('a clear spot, one of many', () => {
  const any = () => 1000 + Math.floor(Math.random() * 1999);
  it('clear of all that was heard, in range; not always the same', () => {
    const got = new Set<number>();
    for (let i = 0; i < 200; i++) {
      const f = clearSpot([[1100, 1500], [2000, 700]], 50, any, 1000)!;
      expect(f >= 1000 && f <= 2650).toBe(true);
      expect(isClear([1100, 1500, 2000], 50, f, 1000)).toBe(true);
      got.add(f);
    }
    expect(got.size).toBeGreaterThan(50);
  });
  it('with nothing clear of all, clear of the newest; else none', () => {
    const wall = Array.from({ length: 40 }, (_, i) => 1000 + 45 * i);
    const f = clearSpot([[1200], wall], 50, any, 1000)!;
    expect(isClear([1200], 50, f, 1000)).toBe(true);
    expect(clearSpot([wall], 50, any, 1000)).toBeNull();
    expect(clearSpot([], 50, any, 1000)).not.toBeNull();
  });
});
