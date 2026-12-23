import { describe, expect, it } from 'vitest';
import { cleanSize, placeWidgets, WIDGET_GAP, widgetHome, widgetSize, type Box, type Item } from './widgets';

const room = { w: 1200, h: 900 };
const it1 = (id: string, side: 'left' | 'right', at: number, w = 340, h = 200): Item => ({ id, side, at, w, h });
const apart = (a: Box, b: Box) => a.x + a.w + WIDGET_GAP <= b.x || b.x + b.w + WIDGET_GAP <= a.x || a.y + a.h + WIDGET_GAP <= b.y || b.y + b.h + WIDGET_GAP <= a.y;
const inside = (r: Box) => r.x >= 0 && r.y >= 0 && r.x + r.w <= room.w && r.y + r.h <= room.h;

describe('where widgets go', () => {
  it('alone: at its own edge, its title level with its icon, kept in the room', () => {
    const p = placeWidgets([it1('a', 'left', 300), it1('b', 'right', 300)], room);
    expect(p.get('a')).toEqual({ x: 0, y: 287, w: 340, h: 200 });
    expect(p.get('b')).toEqual({ x: 860, y: 287, w: 340, h: 200 });
    expect(widgetHome(it1('c', 'left', 5), room).y).toBe(0);
    expect(widgetHome(it1('c', 'left', 890), room).y).toBe(700);
  });

  it('several: none over another while there’s room, and those there don’t move for a new one', () => {
    const items = [it1('a', 'left', 100), it1('b', 'left', 130), it1('c', 'left', 160), it1('d', 'right', 100), it1('e', 'right', 120)];
    let was = new Map<string, Box>();
    for (let n = 1; n <= items.length; n++) {
      const p = placeWidgets(items.slice(0, n), room, was);
      for (const [id, r] of was) expect(p.get(id)).toEqual(r);
      const all = [...p.values()];
      all.forEach((r, i) => {
        expect(inside(r)).toBe(true);
        all.slice(i + 1).forEach((q) => expect(apart(r, q)).toBe(true));
      });
      was = p;
    }
    // (one closed: the rest stay)
    const p = placeWidgets(items.slice(1), room, was);
    expect(p.get('b')).toEqual(was.get('b'));
  });

  it('one that grows pushes those after it, not itself; the right side’s keep their right edge', () => {
    const was = placeWidgets([it1('a', 'left', 20), it1('b', 'left', 240)], room);
    const p = placeWidgets([it1('a', 'left', 20, 340, 400), it1('b', 'left', 240)], room, was);
    expect(p.get('a')).toMatchObject({ x: 0, y: 7 });
    expect(apart(p.get('a')!, p.get('b')!)).toBe(true);
    const r = placeWidgets([it1('r', 'right', 20)], room);
    expect(placeWidgets([it1('r', 'right', 20, 500)], room, r).get('r')).toMatchObject({ x: 700, w: 500 });
  });

  it('the one with a hand on it holds still, the others making way', () => {
    const was = placeWidgets([it1('a', 'left', 20), it1('b', 'left', 240)], room);
    const p = placeWidgets([it1('a', 'left', 20, 340, 400), it1('b', 'left', 240)], room, was, { first: 'b' });
    expect(p.get('b')).toEqual(was.get('b'));
    expect(apart(p.get('a')!, p.get('b')!)).toBe(true);
  });

  it('no clear place: shown all the same, in the room, with some of each title bar in sight', () => {
    const small = { w: 700, h: 400 };
    const p = placeWidgets([it1('a', 'left', 20, 400, 390), it1('b', 'right', 20, 400, 390), it1('c', 'left', 60, 400, 390)], small);
    expect(p.size).toBe(3);
    for (const r of p.values()) expect(r.x >= 0 && r.y >= 0 && r.x + r.w <= 700 && r.y + r.h <= 400).toBe(true);
    // (bigger than the room: cut to it)
    expect(placeWidgets([it1('a', 'left', 20, 4000, 4000)], small).get('a')).toEqual({ x: 0, y: 0, w: 700, h: 400 });
  });

  it('its size: as dragged; else a floating panel’s own, not too wide; else its side’s width and its contents’ height', () => {
    expect(widgetSize('left', 340, undefined)).toEqual({ w: 340, h: null });
    expect(widgetSize({ w: 1040, h: 780 }, 340, undefined)).toEqual({ w: 720, h: 780 });
    expect(widgetSize({ w: 1040, h: 780 }, 340, { w: 500 })).toEqual({ w: 500, h: 780 });
    expect(widgetSize('left', 340, { w: 500, h: 300 })).toEqual({ w: 500, h: 300 });
    expect(cleanSize({ w: 1, h: 0 })).toEqual({ w: 240 });
    expect(cleanSize({ w: 'x' })).toBe(null);
    expect(cleanSize(null)).toBe(null);
  });
});
