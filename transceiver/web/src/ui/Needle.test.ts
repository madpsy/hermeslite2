import { describe, expect, it } from 'vitest';
import { ends } from './Needle';

// The needle's ends where the CSS rotation put them: the Meter panel's (upright, turned clockwise by 90° less its
// angle) and the cross-needle's (along +x, turned anticlockwise by its angle).
const turn = (x: number, y: number, cx: number, cy: number, cwDeg: number) => {
  const a = (cwDeg * Math.PI) / 180;
  const dx = x - cx;
  const dy = y - cy;
  return { x: cx + dx * Math.cos(a) - dy * Math.sin(a), y: cy + dx * Math.sin(a) + dy * Math.cos(a) };
};

describe('a needle drawn at its angle', () => {
  it.each([57, 75, 90, 104, 123])('the Meter panel at %i°: where the rotated upright needle was', (deg) => {
    const [cx, cy, r0, r1] = [150, 262, 124, 248];
    const e = ends(cx, cy, deg, r0, r1);
    const a = turn(cx, cy - r0, cx, cy, 90 - deg);
    const b = turn(cx, cy - r1, cx, cy, 90 - deg);
    expect(e.x1).toBeCloseTo(a.x, 9);
    expect(e.y1).toBeCloseTo(a.y, 9);
    expect(e.x2).toBeCloseTo(b.x, 9);
    expect(e.y2).toBeCloseTo(b.y, 9);
  });

  it.each([20, 45, 70, 110, 160])('the cross-needle at %i°: where the rotated level needle was', (deg) => {
    const [cx, cy, r1] = [12, 140, 180];
    const e = ends(cx, cy, deg, 0, r1);
    const b = turn(cx + r1, cy, cx, cy, -deg);
    expect([e.x1, e.y1]).toEqual([cx, cy]);
    expect(e.x2).toBeCloseTo(b.x, 9);
    expect(e.y2).toBeCloseTo(b.y, 9);
  });
});
