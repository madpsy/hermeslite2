import { describe, expect, it } from 'vitest';
import { DECAY_DB_S, PeakHold, markEvery, markLabel, markStep } from './peakhold';

const line = (...v: number[]) => Float32Array.from(v);

describe('peak hold', () => {
  it('keeps the highest level, held', () => {
    const p = new PeakHold();
    p.mode = 'hold';
    p.push(line(-100, -100, -100), 0, 10, 0);
    p.push(line(-60, -100, -110), 0, 10, 100);
    p.push(line(-100, -90, -100), 0, 10, 5000);
    expect(Array.from(p.values!)).toEqual([-60, -90, -100]);
  });

  it('decays toward the present level', () => {
    const p = new PeakHold();
    p.mode = 'decay';
    p.push(line(-60), 0, 10, 0);
    for (let t = 100; t <= 2000; t += 100) p.push(line(-100), 0, 10, t);
    expect(p.values![0]).toBeCloseTo(-60 - 2 * DECAY_DB_S, 3);
    for (let t = 2100; t <= 20000; t += 100) p.push(line(-100), 0, 10, t);
    expect(p.values![0]).toBe(-100);
  });

  it('starts again on another view, and off keeps nothing', () => {
    const p = new PeakHold();
    p.mode = 'hold';
    p.push(line(-50, -50), 0, 10, 0);
    p.push(line(-100, -100), 5, 10, 100);
    expect(Array.from(p.values!)).toEqual([-100, -100]);
    p.push(line(-100, -100, -100), 5, 10, 200);
    expect(p.values!.length).toBe(3);
    p.clear();
    expect(p.values).toBeNull();
    p.mode = 'off';
    p.push(line(-10), 0, 10, 300);
    expect(p.values).toBeNull();
  });
});

describe('waterfall time marks', () => {
  it('spaces the marks at least 60 px apart on a usual step', () => {
    expect(markEvery(20)).toBe(5);
    expect(markEvery(10)).toBe(10);
    expect(markEvery(2)).toBe(30);
    expect(markEvery(0.5)).toBe(120);
    expect(markEvery(0)).toBe(60);
  });
  it('keeps its spacing while the line rate jitters about a boundary', () => {
    // 30 lines/s is exactly where 2 s marks reach 60 px: whichever it settles on, it stays.
    let cur = markStep(30.2, 0);
    expect(cur).toBe(2);
    for (const r of [29.8, 30.3, 29.5, 30.1, 28.9, 31]) cur = markStep(r, cur);
    expect(cur).toBe(2);
    cur = 5;
    for (const r of [29.8, 30.3, 29.5, 30.1, 28.9, 31]) cur = markStep(r, cur);
    expect(cur).toBe(5);
    // a real change moves it: 10 lines/s → 10 s; 40 → 2 s
    expect(markStep(10, 2)).toBe(10);
    expect(markStep(40, 5)).toBe(2);
    expect(markStep(0, 5)).toBe(5);
  });
  it('labels to the second only when marks are under a minute apart', () => {
    const t = new Date(2026, 11, 10, 9, 5, 7).getTime();
    expect(markLabel(t, 10)).toBe('09:05:07');
    expect(markLabel(t, 60)).toBe('09:05');
  });
});
