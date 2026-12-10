import { describe, expect, it } from 'vitest';
import { FRAME, fitToScreen } from './popouts';

const laptop = { availLeft: 0, availTop: 25, availWidth: 1440, availHeight: 875 };

describe('pop-out windows fit the screen', () => {
  it('a window taller than the screen is cut to it, frame included, and moved up to fit', () => {
    const g = fitToScreen({ x: 100, y: 105, w: 1100, h: 1000 }, laptop);
    expect(g.h).toBe(875 - FRAME.h);
    expect(g.y).toBe(25);
    expect(g.y + g.h + FRAME.h).toBeLessThanOrEqual(25 + 875);
  });

  it('one that fits stays as it is; one running off the right is moved in', () => {
    expect(fitToScreen({ x: 100, y: 100, w: 800, h: 500 }, laptop)).toEqual({ x: 100, y: 100, w: 800, h: 500 });
    expect(fitToScreen({ x: 1000, y: 100, w: 800, h: 500 }, laptop).x).toBe(1440 - 800 - FRAME.w);
  });

  it('a window kept on another screen (a second monitor) is left where it was', () => {
    const g = { x: 2000, y: 100, w: 1100, h: 1200 };
    expect(fitToScreen(g, laptop)).toEqual(g);
  });

  it('a screen not known: as asked', () => {
    const g = { x: 10, y: 10, w: 5000, h: 5000 };
    expect(fitToScreen(g, { availLeft: 0, availTop: 0, availWidth: 0, availHeight: 0 })).toEqual(g);
  });
});
