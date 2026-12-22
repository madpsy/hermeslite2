import { describe, expect, it } from 'vitest';
import { MAX_SPEED, notches, rest, run, throwSpeed } from './drum';

describe('the tuning drum', () => {
  it('steps up dragged left, down dragged right, and keeps what’s left over', () => {
    expect(notches(-100, 40)).toEqual({ steps: 2, off: -20 });
    expect(notches(45, 40)).toEqual({ steps: -1, off: 5 });
    expect(notches(0, 40)).toEqual({ steps: 0, off: 0 });
  });
  it('is on the notch nearest the line, and doesn’t step to and fro midway', () => {
    expect(notches(23, 40)).toEqual({ steps: 0, off: 23 });
    expect(notches(26, 40)).toEqual({ steps: -1, off: -14 });
    expect(notches(-26, 40)).toEqual({ steps: 1, off: 14 });
    // (a pixel back from where it stepped: it stays)
    expect(notches(-14 - 1, 40).steps).toBe(0);
    expect(notches(-14 - 8, 40).steps).toBe(0);
  });
  it('loses nothing in a slow drag', () => {
    let off = 0;
    let steps = 0;
    for (let i = 0; i < 400; i++) {
      const n = notches(off - 1, 40);
      off = n.off;
      steps += n.steps;
    }
    expect([steps, off]).toEqual([10, 0]);
  });
  it('is thrown at the drag’s last speed, up to a most', () => {
    const at = (v: number) => Array.from({ length: 12 }, (_, i) => ({ x: (v * i * 16) / 1000, t: i * 16 }));
    expect(throwSpeed(at(500), 176)).toBeCloseTo(500);
    expect(throwSpeed(at(-500), 176)).toBeCloseTo(-500);
    expect(throwSpeed(at(90000), 176)).toBe(MAX_SPEED);
  });
  it('isn’t thrown by a finger that stopped, or a tap', () => {
    expect(throwSpeed([{ x: 0, t: 0 }, { x: 50, t: 50 }], 400)).toBe(0);
    expect(throwSpeed([{ x: 0, t: 0 }], 10)).toBe(0);
    expect(throwSpeed([], 10)).toBe(0);
  });
  it('runs on, slows and stops, on a notch', () => {
    let v = 2000;
    let x = 0;
    let n = 0;
    while (v && n++ < 1000) {
      const f = run(v, 1 / 60);
      x += f.dx;
      v = f.speed;
    }
    expect(v).toBe(0);
    expect(x).toBeGreaterThan(400);
    expect(x).toBeLessThan(900);
    let off = 19;
    for (n = 0; off && n < 100; n++) off = rest(off, 1 / 60);
    expect(off).toBe(0);
    expect(n).toBeLessThan(30);
  });
  it('doesn’t leap after the page was in the background', () => {
    expect(run(1000, 30).dx).toBe(100);
  });
});
