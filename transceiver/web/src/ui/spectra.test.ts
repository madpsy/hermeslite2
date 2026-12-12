import { describe, expect, it, vi } from 'vitest';
import { loudest, settle, spectra, type SpecSource } from './spectra';

const BIN = 48000 / 4096;
const tone = (hz: number, db: number) => {
  const s = new Float32Array(2048).fill(-120);
  s[Math.round(hz / BIN)] = db;
  return s;
};

describe('the live spectra behind the filter graphs', () => {
  it('a step across the graph shows the loudest bin in it, however narrow or wide', () => {
    const s = tone(1000, -30);
    expect(loudest(s, 900, 1100)).toBe(-30);
    expect(loudest(s, 999, 1001)).toBe(-30);
    expect(loudest(s, 1200, 1300)).toBe(-120);
    expect(loudest(s, 23000, 99999)).toBe(-120); // (past the last bin)
  });

  it('rises faster than it falls, and gets there', () => {
    expect(settle(-100, -20) - -100).toBeGreaterThan(-20 - settle(-20, -100));
    let v = -100;
    for (let i = 0; i < 20; i++) v = settle(v, -20);
    expect(v).toBeCloseTo(-20, 2);
  });

  it('draws a tone at its own frequency and level, and nothing for a source with no audio', () => {
    vi.stubGlobal('document', { documentElement: {} });
    vi.stubGlobal('getComputedStyle', () => ({ getPropertyValue: () => '#fff' }));
    const pts: [number, number][] = [];
    const strokes = { n: 0 };
    const ctx = { beginPath() {}, moveTo() {}, closePath() {}, fill() {}, stroke: () => strokes.n++, lineTo: (x: number, y: number) => pts.push([x, y]) } as unknown as CanvasRenderingContext2D;
    const db = tone(1000, -30);
    const on: SpecSource = { label: 'a', color: '--a', read: (o) => (o.set(db), true) };
    const off: SpecSource = { label: 'b', color: '--b', read: () => false };
    const draw = spectra();
    for (let i = 0; i < 40; i++) {
      pts.length = 0;
      draw(ctx, [off, on], 400, 200, (x) => x * 10); // (10 Hz a pixel)
    }
    expect(strokes.n).toBe(40);
    const top = pts.reduce((a, b) => (b[1] < a[1] ? b : a));
    expect(Math.abs(top[0] - 100)).toBeLessThanOrEqual(3);
    expect(top[1]).toBeCloseTo(60, 1); // (−30 of 100 dB, over 200 px)
    vi.unstubAllGlobals();
  });
});
