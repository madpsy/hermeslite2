import { describe, expect, it } from 'vitest';
import * as W3 from './wf3d';

describe('the 3D waterfall: geometry', () => {
  it('narrows with depth to the back width, held to 0..1', () => {
    expect(W3.depthScale(0)).toBe(1);
    expect(W3.depthScale(1)).toBeCloseTo(W3.BACK_WIDTH, 12);
    expect(W3.depthScale(0.5)).toBeCloseTo(1 - 0.5 * (1 - W3.BACK_WIDTH), 12);
    expect(W3.depthScale(-3)).toBe(1);
    expect(W3.depthScale(7)).toBeCloseTo(W3.BACK_WIDTH, 12);
  });

  it('projects the front across the full width at the floor, the back narrower and higher', () => {
    expect(W3.project(0, 0)).toEqual({ x: 0, y: 1 });
    expect(W3.project(1, 0)).toEqual({ x: 1, y: 1 });
    const l = W3.project(0, 1);
    const r = W3.project(1, 1);
    expect(r.x - l.x).toBeCloseTo(W3.BACK_WIDTH, 12);
    expect(l.y).toBeCloseTo(1 - W3.DEPTH_SPAN, 12);
    expect(W3.project(0.5, 0.7).x).toBe(0.5); // the middle stays the middle
  });

  it('unprojects exactly what it projects, on the ground plane', () => {
    for (const u of [0, 0.1, 0.37, 0.5, 0.82, 1])
      for (const d of [0, 0.25, 0.5, 0.9, 1]) {
        const p = W3.project(u, d);
        const q = W3.unproject(p.x, p.y);
        expect(q.freqUnit).toBeCloseTo(u, 9);
        expect(q.depth).toBeCloseTo(d, 9);
      }
    // Above the back line: the back; below the floor: the front.
    expect(W3.unproject(0.5, 0).depth).toBe(1);
    expect(W3.unproject(0.5, 1.4).depth).toBe(0);
    // Beside the trapezoid at the back: outside 0..1.
    expect(W3.unproject(0.05, 1 - W3.DEPTH_SPAN).freqUnit).toBeLessThan(0);
    expect(W3.unproject(0.95, 1 - W3.DEPTH_SPAN).freqUnit).toBeGreaterThan(1);
  });

  it('draws a frequency as a ground line and a crest line to the same vanishing point', () => {
    const g = W3.edgeLine(0.25, 0);
    expect([g.x0, g.y0]).toEqual([W3.project(0.25, 0).x, W3.project(0.25, 0).y]);
    expect(g.x1).toBeCloseTo(W3.project(0.25, 1).x, 12);
    expect(g.y1).toBeCloseTo(W3.project(0.25, 1).y, 12);
    const c = W3.edgeLine(0.25, 1, 0.3);
    expect(c.x0).toBe(g.x0);
    expect(c.y0).toBeCloseTo(g.y0 - 0.3, 12);
    expect(c.y1).toBeCloseTo(g.y1 - 0.3 * W3.BACK_WIDTH, 12);
    // The middle frequency is straight up the middle.
    const m = W3.edgeLine(0.5, 0);
    expect([m.x0, m.x1]).toEqual([0.5, 0.5]);
    // Lift held to 0..1.
    expect(W3.edgeLine(0.25, 5, 0.3)).toEqual(c);
  });

  it('stands a ridge from the ground, full height HEIGHT_SPAN_DB up, shrinking with depth', () => {
    expect(W3.ridgeHeight(-120, -120, 0)).toBe(0);
    expect(W3.ridgeHeight(-130, -120, 0)).toBe(0); // below the ground: ground
    expect(W3.ridgeHeight(-120 + W3.HEIGHT_SPAN_DB, -120, 0)).toBeCloseTo(W3.FRONT_RIDGE, 12);
    expect(W3.ridgeHeight(0, -120, 0)).toBeCloseTo(W3.FRONT_RIDGE, 12); // held at full height
    expect(W3.ridgeHeight(-120 + W3.HEIGHT_SPAN_DB / 2, -120, 0)).toBeCloseTo(W3.FRONT_RIDGE / 2, 12); // linear
    expect(W3.ridgeHeight(-120 + W3.HEIGHT_SPAN_DB, -120, 1)).toBeCloseTo(W3.FRONT_RIDGE * W3.BACK_WIDTH, 12);
    expect(W3.ridgeHeight(-120 + W3.HEIGHT_SPAN_DB, -120, 0, 0.2)).toBeCloseTo(0.2, 12);
    expect(W3.ridgeHeight(Number.NEGATIVE_INFINITY, -120, 0)).toBe(0);
    expect(W3.ridgeHeight(Number.NaN, -120, 0)).toBe(0);
  });

  it('turns the height setting into the tallest ridge, held to its range', () => {
    expect(W3.ridgeOf(100)).toBeCloseTo(W3.FRONT_RIDGE, 12);
    expect(W3.ridgeOf(200)).toBeCloseTo(2 * W3.FRONT_RIDGE, 12);
    expect(W3.ridgeOf(500)).toBeCloseTo(2 * W3.FRONT_RIDGE, 12);
    expect(W3.ridgeOf(0)).toBeCloseTo(0.25 * W3.FRONT_RIDGE, 12);
    expect(W3.ridgeOf(Number.NaN)).toBeCloseTo(W3.FRONT_RIDGE, 12);
    // At the most, a full ridge at the front still fits the view.
    expect(W3.ridgeOf(W3.MAX_HEIGHT)).toBeLessThan(1);
  });

  it('draws a column a device pixel, within limits', () => {
    expect(W3.surfaceCols(800)).toBe(800);
    expect(W3.surfaceCols(3840)).toBe(W3.MAX_COLS);
    expect(W3.surfaceCols(10)).toBe(64);
    expect(W3.surfaceCols(Number.NaN)).toBe(64);
  });
});

describe('the 3D waterfall: lines and depth', () => {
  it('places a line back by its age over the depth', () => {
    expect(W3.depthOf(100, 100, 10)).toBe(0);
    expect(W3.depthOf(100, 95, 10)).toBe(0.5);
    expect(W3.depthOf(100, 80, 10)).toBe(2); // beyond the back: not drawn
    expect(W3.depthOf(100, 101, 10)).toBe(0); // (came after `now`: at the front)
    expect(W3.depthOf(100, 95, 0)).toBe(0);
  });

  it('draws the lines within the depth of the newest', () => {
    // A line every 0.1 s, newest at 50 s.
    const at = (age: number) => 50 - age * 0.1;
    expect(W3.linesWithin(at, 500, 1)).toBe(11);
    expect(W3.linesWithin(at, 500, 10)).toBe(101);
    expect(W3.linesWithin(at, 40, 10)).toBe(40); // only what's held
    expect(W3.linesWithin(at, 1, 10)).toBe(1);
    expect(W3.linesWithin(at, 0, 10)).toBe(0);
    // A pause: the lines before it are older than the depth.
    const paused = (age: number) => (age < 5 ? 100 - age * 0.1 : 60 - age * 0.1);
    expect(W3.linesWithin(paused, 500, 10)).toBe(5);
  });

  it('keeps a burst one line long off the surface, and a signal that stays on it', () => {
    expect(W3.median3(-80, -120, -121)).toBe(-120); // a crash in one line
    expect(W3.median3(-80, -79, -121)).toBe(-80); // a signal starting
    expect(W3.median3(-80, -121, -79)).toBe(-80); // a signal ending
    expect(W3.median3(-100, -100, -100)).toBe(-100);
    expect(W3.median3(-130, -100, -90)).toBe(-100); // a dip in one line: filled
  });

  it('spaces the time marks no more than six front to back', () => {
    expect(W3.surfaceMarkStep(1)).toBe(1);
    expect(W3.surfaceMarkStep(6)).toBe(1);
    expect(W3.surfaceMarkStep(10)).toBe(2);
    expect(W3.surfaceMarkStep(W3.DEFAULT_DEPTH_S)).toBe(2);
    expect(W3.surfaceMarkStep(25)).toBe(5);
    expect(W3.surfaceMarkStep(30)).toBe(5);
    expect(W3.surfaceMarkStep(99)).toBe(10);
  });
});

describe('the 3D waterfall: where it is and what a click tunes', () => {
  it('splits the waterfall by view', () => {
    expect(W3.wfSplit('2d', 400)).toEqual({ surf: 0, ruler: 0, heat: 400 });
    // 3D: the scale at the foot, under the surface's front edge.
    expect(W3.wfSplit('3d', 400)).toEqual({ surf: 378, ruler: 22, heat: 0 });
    // 2D+3D: the scale between them.
    expect(W3.wfSplit('both', 400)).toEqual({ surf: 170, ruler: 22, heat: 208 });
    const b = W3.wfSplit('both', 333);
    expect(b.surf + b.ruler + b.heat).toBe(333);
    // Too short for a scale: what there is.
    expect(W3.wfSplit('3d', 10)).toEqual({ surf: 0, ruler: 10, heat: 0 });
  });

  it('reads the heat map straight down', () => {
    expect(W3.unitAt(300, 50, 1200, 400, '2d')).toBe(0.25);
    expect(W3.unitAt(300, 399, 1200, 400, '2d')).toBe(0.25);
    expect(W3.unitAt(300, 300, 1200, 400, 'both')).toBe(0.25); // below the seam: the heat map
    expect(W3.unitAt(300, 180, 1200, 400, 'both')).toBe(0.25); // on the scale between them
    expect(W3.unitAt(300, 390, 1200, 400, '3d')).toBe(0.25); // on the scale at the 3D view's foot
    expect(W3.unitAt(300, 50, 0, 400, '2d')).toBeNull();
  });

  it('reads the surface through its perspective: a signal tunes where it is, near or far', () => {
    const w = 1200;
    const h = 400;
    // A signal at a quarter of the way across, drawn at its depths: a click on its foot there is its frequency (on the
    // surface, above the scale at the foot).
    const s3 = W3.wfSplit('3d', h).surf;
    for (const d of [0, 0.3, 0.6, 1]) {
      const p = W3.project(0.25, d);
      expect(W3.unitAt(p.x * w, p.y * s3, w, h, '3d')).toBeCloseTo(0.25, 9);
    }
    // The same on the surface above the heat map in 2D+3D (its own height).
    const s = W3.wfSplit('both', h).surf;
    const p = W3.project(0.8, 0.5);
    expect(W3.unitAt(p.x * w, p.y * s, w, h, 'both')).toBeCloseTo(0.8, 9);
    // At the back, the edge of the screen is beside the trapezoid: nothing.
    expect(W3.unitAt(5, (1 - W3.DEPTH_SPAN) * s3, w, h, '3d')).toBeNull();
    expect(W3.unitAt(w - 5, (1 - W3.DEPTH_SPAN) * s3, w, h, '3d')).toBeNull();
    // Above the back line: the back.
    expect(W3.unitAt(w / 2, 2, w, h, '3d')).toBeCloseTo(0.5, 9);
    // At the front, and on the scale under it, straight down as on the heat map.
    expect(W3.unitAt(300, s3, w, h, '3d')).toBeCloseTo(0.25, 9);
    expect(W3.unitAt(300, h - 1, w, h, '3d')).toBeCloseTo(0.25, 9);
  });
});
