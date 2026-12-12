import { describe, expect, it } from 'vitest';
import { GainHistory, STEP_MS, STEPS } from './gainhist';

/** Runs `ms` of frames (60 a second) at a cut, from `t`; returns the time after. */
const run = (h: GainHistory, db: number | null, t: number, ms: number) => {
  const end = t + ms;
  for (; t < end; t += 1000 / 60) h.tick(db, t);
  return t;
};
const seen = (h: GainHistory) => [...h.past].filter((v) => !Number.isNaN(v));

describe('a gain meter’s bar, peak and history', () => {
  it('the bar goes to the cut at once and falls back', () => {
    const h = new GainHistory();
    let t = run(h, 0, 0, 100);
    h.tick(-8, t);
    expect(h.now).toBe(-8);
    t = run(h, 0, t + 16, 100);
    expect(h.now).toBeLessThan(-2);
    expect(h.now).toBeGreaterThan(-8);
    run(h, 0, t, 300);
    expect(h.now).toBeCloseTo(0);
  });

  it('the peak is held, then falls to the cut there is', () => {
    const h = new GainHistory();
    h.tick(-10, 0);
    let t = run(h, -3, 16, 1400);
    expect(h.peak).toBe(-10);
    t = run(h, -3, t, 400);
    expect(h.peak).toBeGreaterThan(-10);
    run(h, -3, t, 2000);
    expect(h.peak).toBe(-3);
  });

  it('a cut of one report is in the history, at its depth, and moves back with time', () => {
    const h = new GainHistory();
    let t = run(h, 0, 0, 500);
    h.tick(-6, t);
    t = run(h, 0, t + 16, 1000);
    expect(Math.min(...seen(h))).toBe(-6);
    const at = h.past.indexOf(-6);
    expect((STEPS - 1 - at) * STEP_MS).toBeGreaterThan(900);
    expect((STEPS - 1 - at) * STEP_MS).toBeLessThan(1100);
    run(h, 0, t, STEPS * STEP_MS);
    expect(Math.min(...seen(h))).toBe(0); // (gone off the end)
  });

  it('stands still while not running, the bar at nothing, and breaks the line where it starts again', () => {
    const h = new GainHistory();
    let t = run(h, -4, 0, 1000);
    const before = [...h.past];
    t = run(h, null, t, 5000);
    expect([...h.past]).toEqual(before);
    expect([h.now, h.peak]).toEqual([0, 0]);
    run(h, -2, t, 200);
    const i = h.past.lastIndexOf(-4);
    expect(Number.isNaN(h.past[i + 1]!)).toBe(true);
    expect(h.past[STEPS - 1]).toBe(-2);
  });

  it('time it wasn’t drawn for is left empty, not filled with a guess', () => {
    const h = new GainHistory();
    const t = run(h, -4, 0, 1000);
    h.tick(-5, t + 3000);
    const i = h.past.lastIndexOf(-4);
    expect([...h.past].slice(i + 1, -1).every(Number.isNaN)).toBe(true);
    expect(STEPS - 1 - i).toBeGreaterThan(50);
    expect(h.past[STEPS - 1]).toBe(-5);
    h.tick(-5, t + 3_600_000); // (an hour: nothing left, and no trouble)
    expect(seen(h)).toEqual([-5]);
  });

  it('a figure that is no number is nothing', () => {
    const h = new GainHistory();
    h.tick(NaN, 0);
    expect(seen(h)).toEqual([]);
  });

  it('goes both ways (the leveller): the other way at once, and each step keeps the furthest from 0', () => {
    const h = new GainHistory();
    const t = run(h, 12, 0, 500);
    expect([h.now, h.peak]).toEqual([12, 12]);
    h.tick(-3, t);
    expect(h.now).toBe(-3);
    expect(h.peak).toBe(12);
    run(h, -3, t + 16, 2000);
    expect(h.peak).toBe(-3);
    expect(seen(h)).toContain(12);
    expect(h.past[STEPS - 1]).toBe(-3);
  });
});
