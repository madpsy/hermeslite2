// The pane's presses, on canvases that are only sizes and a place to draw nothing: what a click, a right-click, a
// finger held and a drag each do, over the spectrum, the waterfall and what's marked on them.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('./waterfall', () => ({
  Waterfall: class {
    filled = 0;
    smooth = false;
    onRestored = () => {};
    setPalette() {}
    draw() {}
    destroy() {}
    moving = () => false;
    interval = () => 100;
  },
}));
let traceH = 200;
vi.mock('./elsize', () => ({ sizeOf: (c: { is: string }) => ({ w: 1000, h: c.is === 'trace' ? traceH : c.is === 'wf' ? 300 : 24 }), forget: () => {} }));

import type { Mark } from './bookmarks';
import { Panadapter, type PanAt, type RxMark } from './panadapter';
import type { Spot } from './spots';

type Handler = (e: unknown) => void;
class Canvas {
  handlers = new Map<string, Handler>();
  style: Record<string, string> = {};
  width = 0;
  height = 0;
  ownerDocument = { defaultView: null as unknown };
  constructor(public is: string) {}
  addEventListener(t: string, f: Handler) {
    this.handlers.set(t, f);
  }
  setPointerCapture() {}
  getContext() {
    const ctx: Record<string, unknown> = { measureText: (t: string) => ({ width: t.length * 6 }), createLinearGradient: () => ({ addColorStop: () => {} }) };
    return new Proxy(ctx, { get: (o, k) => o[k as string] ?? (() => {}), set: (o, k, v) => ((o[k as string] = v), true) });
  }
}

let frame: (() => void) | null = null;
const g = globalThis as Record<string, unknown>;
g.getComputedStyle = () => ({ getPropertyValue: () => '#112233' });
g.window = g;
g.devicePixelRatio = 1;
g.requestAnimationFrame = (f: () => void) => ((frame = f), 1);
g.cancelAnimationFrame = () => {};

const mark = (id: number, hz: number): Mark => ({ id, name: `mark ${id}`, hz, band: [hz + 100, hz + 2800], colour: '#ffffff', rank: 0, title: `mark ${id}` });
const spot = (call: string, hz: number): Spot => ({ source: 'cluster', call, hz, mode: 'CW', comment: '', spotter: '', timeMs: Date.now(), expiresMs: Infinity, argb: 0 });
const rxA: RxMark = { id: 1, freq: 14.1e6, lo: 14.1001e6, hi: 14.1028e6, selected: true, label: 'A USB 2.7k' } as RxMark;

let trace: Canvas;
let wf: Canvas;
let pan: Panadapter;
let said: string[];
let menu: PanAt | null;

/** 100 kHz over 1000 px: 100 Hz a pixel, 14.05 MHz at the left edge. */
function make(center = 14.1e6, span = 100e3) {
  trace = new Canvas('trace');
  wf = new Canvas('wf');
  pan = new Panadapter(trace as never, new Canvas('scale') as never, wf as never, () => {}, new Canvas('wf') as never);
  pan.setGeometry({ center, span });
  said = [];
  menu = null;
  pan.onClick = (hz) => said.push(`click ${Math.round(hz)}`);
  pan.onSelect = (id) => said.push(`select ${id}`);
  pan.onSpot = (s) => said.push(`spot ${s.call}`);
  pan.onMark = (m) => said.push(`mark ${m.id}`);
  pan.onNotchAdd = (_, hz) => said.push(`notch ${Math.round(hz)}`);
  pan.onGrab = (k) => said.push(`grab ${k.kind}`);
  pan.onMenu = (at) => (menu = at);
}
const draw = () => {
  pan.invalidate();
  frame!();
};
const send = (c: Canvas, type: string, x: number, y: number, more: object = {}) => {
  const e = { type, target: c, button: 0, pointerId: 1, pointerType: 'mouse', offsetX: x, offsetY: y, clientX: x, clientY: y, preventDefault: vi.fn(), ...more };
  c.handlers.get(type)!(e);
  return e;
};
const press = (c: Canvas, x: number, y: number, more: object = {}) => (send(c, 'pointerdown', x, y, more), send(c, 'pointerup', x, y, more));
const touch = { pointerType: 'touch' };

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] });
  traceH = 200;
  make();
});
afterEach(() => {
  pan.destroy();
  vi.useRealTimers();
});

describe('a right-click', () => {
  it.each([
    [100e3, 14.1e6],
    [5e3, 7.074e6],
    [38.4e6, 19.2e6],
    [2.5e6, 1.25e6],
  ])('says the frequency under it, %d Hz across, from edge to edge', (span, center) => {
    make(center, span);
    for (const c of [trace, wf])
      for (const x of [0, 1, 499.5, 750, 999]) {
        const e = send(c, 'contextmenu', x, 80, { button: 2 });
        expect(e.preventDefault).toHaveBeenCalled();
        expect(menu!.hz).toBeCloseTo(center - span / 2 + (x * span) / 1000, 3);
        expect(menu!.hzpp).toBeCloseTo(span / 1000);
        expect([menu!.x, menu!.y, menu!.marks, menu!.spot, menu!.passband]).toEqual([x, 80, [], null, null]);
      }
    expect(said).toEqual([]);
  });
  it('in the passband offers the notch there, and places none itself', () => {
    pan.rxs = [{ ...rxA, notches: [{ hz: 14.102e6, width: 100, on: true }], notchesOn: true } as RxMark];
    send(trace, 'contextmenu', 510, 80, { button: 2 });
    expect(menu!.passband).toEqual({ id: 1, notch: null });
    send(wf, 'contextmenu', 520, 80, { button: 2 });
    expect(menu!.passband).toEqual({ id: 1, notch: 0 });
    expect(said).toEqual([]);
    // (shift-click still places one at once)
    press(trace, 510, 80, { shiftKey: true });
    expect(said).toEqual(['notch 14101000']);
  });
  it('with the button down beforehand (a pan begun) leaves the view where it was, and is no click', () => {
    send(wf, 'pointerdown', 300, 100);
    send(wf, 'pointermove', 302, 100);
    send(wf, 'contextmenu', 302, 100, { button: 2 });
    expect(pan.geom.center).toBe(14.1e6);
    send(wf, 'pointerup', 302, 100);
    expect(said).toEqual([]);
  });
});

describe('a finger', () => {
  it('held opens the menu, once, and tunes nothing when it’s lifted', () => {
    send(wf, 'pointerdown', 300, 100, touch);
    send(wf, 'pointermove', 304, 102, touch);
    vi.advanceTimersByTime(590);
    expect(menu).toBeNull();
    vi.advanceTimersByTime(20);
    expect(menu).toMatchObject({ touch: true });
    expect(menu!.hz).toBeCloseTo(14.08e6);
    // (the browser's own long press, a moment later)
    menu = null;
    send(wf, 'contextmenu', 300, 100, touch);
    expect(menu).toBeNull();
    send(wf, 'pointerup', 304, 102, touch);
    expect(said).toEqual([]);
    expect(pan.geom.center).toBe(14.1e6);
  });
  it('with the browser’s long press first, the menu is that one', () => {
    send(wf, 'pointerdown', 300, 100, touch);
    vi.advanceTimersByTime(500);
    send(wf, 'contextmenu', 300, 100, touch);
    expect(menu).toMatchObject({ touch: true });
    menu = null;
    vi.advanceTimersByTime(1000);
    expect(menu).toBeNull();
  });
  it('held on the passband too, without having grabbed it', () => {
    pan.rxs = [rxA];
    send(wf, 'pointerdown', 515, 100, touch);
    vi.advanceTimersByTime(700);
    expect(menu!.passband).toEqual({ id: 1, notch: null });
    send(wf, 'pointermove', 560, 100, touch);
    expect(said).toEqual([]);
  });
  it('that moves pans, one that taps tunes, two pinch: no menu', () => {
    send(wf, 'pointerdown', 300, 100, touch);
    send(wf, 'pointermove', 360, 100, touch);
    vi.advanceTimersByTime(1000);
    send(wf, 'pointerup', 360, 100, touch);
    expect(pan.geom.center).toBeCloseTo(14.094e6);
    make();
    press(wf, 300, 100, touch);
    expect(said).toEqual(['click 14080000']);
    send(wf, 'pointerdown', 300, 100, touch);
    send(wf, 'pointerdown', 600, 100, { ...touch, pointerId: 2 });
    vi.advanceTimersByTime(1000);
    expect(menu).toBeNull();
    expect(said).toHaveLength(1);
  });
});

describe('the bookmarks’ markers', () => {
  // (their labels: over the ticks, which are along y = h − 19 = 181)
  const TICK = 178;
  beforeEach(() => {
    pan.marks = [mark(1, 14.06e6), mark(2, 14.0605e6), mark(3, 14.12e6)];
    draw();
  });
  it('a click on a tick or its label is that bookmark, not a frequency', () => {
    press(trace, 700, TICK);
    press(trace, 705, 162);
    press(trace, 700, 90);
    expect(said).toEqual(['mark 3', 'mark 3', 'click 14120000']);
  });
  it('a finger’s tap is taken as it’s lifted; moved, it pans; held, it’s the menu', () => {
    send(trace, 'pointerdown', 703, 188, touch);
    expect(said).toEqual([]);
    send(trace, 'pointerup', 706, 188, touch);
    expect(said).toEqual(['mark 3']);
    send(trace, 'pointerdown', 700, TICK, touch);
    send(trace, 'pointermove', 740, TICK, touch);
    send(trace, 'pointerup', 740, TICK, touch);
    expect(said).toHaveLength(1);
    make();
    pan.marks = [mark(3, 14.12e6)];
    draw();
    send(trace, 'pointerdown', 700, TICK, touch);
    vi.advanceTimersByTime(700);
    send(trace, 'pointerup', 700, TICK, touch);
    expect(menu!.marks.map((m) => m.id)).toEqual([3]);
    expect(said).toEqual([]);
  });
  it('a right-click has those there, the nearest first', () => {
    send(trace, 'contextmenu', 104, TICK, { button: 2 });
    expect(menu!.marks.map((m) => m.id)).toEqual([2, 1]);
    send(trace, 'contextmenu', 400, TICK, { button: 2 });
    expect(menu!.marks).toEqual([]);
    // (on the waterfall below, the frequency alone)
    send(wf, 'contextmenu', 700, TICK, { button: 2 });
    expect(menu!.marks).toEqual([]);
  });
  it('a receiver’s tag under a tick is still the receiver', () => {
    pan.rxs = [{ ...rxA, freq: 14.12e6, lo: 14.1185e6, hi: 14.1215e6, selected: false } as RxMark];
    draw();
    press(trace, 700, 185);
    press(trace, 700, TICK);
    expect(said).toEqual(['select 1', 'mark 3']);
  });
  it('spots keep their rows: a label of each is its own', () => {
    pan.spots = [spot('OH2BH', 14.12e6)];
    draw();
    press(trace, 700, 32);
    press(trace, 700, 162);
    send(trace, 'contextmenu', 700, 32, { button: 2 });
    expect(said).toEqual(['spot OH2BH', 'mark 3']);
    expect([menu!.spot!.call, menu!.marks]).toEqual(['OH2BH', []]);
  });
  it('a low trace leaves the labels out before it covers the spots; the ticks stay', () => {
    traceH = 80;
    pan.spots = [spot('OH2BH', 14.12e6)];
    draw();
    press(trace, 700, 58);
    press(trace, 700, 32);
    expect(said).toEqual(['mark 3', 'spot OH2BH']);
  });
  it('are on the waterfall where the spectrum isn’t shown', () => {
    traceH = 0;
    draw();
    press(wf, 700, 12);
    press(wf, 700, 100);
    expect(said).toEqual(['mark 3', 'click 14120000']);
  });
  it('gone from the list, gone from under the pointer', () => {
    pan.marks = [];
    draw();
    press(trace, 700, TICK);
    expect(said).toEqual(['click 14120000']);
  });
});

it('a finger on a spot’s label tunes to it when lifted, and a drag begun there pans', () => {
  pan.spots = [spot('OH2BH', 14.12e6)];
  draw();
  press(trace, 700, 32, touch);
  expect(said).toEqual(['spot OH2BH']);
  send(trace, 'pointerdown', 700, 32, touch);
  send(trace, 'pointermove', 760, 32, touch);
  send(trace, 'pointerup', 760, 32, touch);
  expect(said).toHaveLength(1);
  expect(pan.geom.center).not.toBe(14.1e6);
});
