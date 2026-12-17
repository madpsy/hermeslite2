import { describe, expect, it } from 'vitest';
import { popupAt } from './popup';

const a = (left: number, top: number, w = 60, h = 24) => ({ left, top, right: left + w, bottom: top + h });

describe('a menu from a button, inside its window', () => {
  it('opens under the button, its left edge at the button’s', () => {
    expect(popupAt(a(100, 50), 200, 180, 1600, 900)).toEqual({ left: 100, top: 78 });
  });
  it('near the right-hand edge: moved in to fit, 8 px clear', () => {
    expect(popupAt(a(1500, 50), 200, 180, 1600, 900)).toEqual({ left: 1392, top: 78 });
  });
  it('near the left-hand edge, right-aligned: moved in', () => {
    expect(popupAt(a(20, 50), 200, 180, 1600, 900, 'right')).toEqual({ left: 8, top: 78 });
    expect(popupAt(a(800, 50), 200, 180, 1600, 900, 'right')).toEqual({ left: 660, top: 78 });
  });
  it('no room below: above the button; no room either way: at the top', () => {
    expect(popupAt(a(100, 800), 200, 180, 1600, 900)).toEqual({ left: 100, top: 616 });
    expect(popupAt(a(100, 100), 200, 880, 1600, 900).top).toBe(8);
  });
  it('a window narrower than the menu: at its left edge', () => {
    expect(popupAt(a(100, 50), 400, 180, 300, 900).left).toBe(8);
  });
});
