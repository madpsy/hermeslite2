import { describe, expect, it, vi } from 'vitest';
vi.mock('leaflet', () => ({ default: {} }));
import { panByPointer } from './leafmap';

// The box as a plain EventTarget with pointer capture; events as plain Events with a pointer's fields.
function box() {
  const t = new EventTarget() as EventTarget & { captured: number | null; classList: { add(): void; remove(): void } };
  t.captured = null;
  Object.assign(t, {
    setPointerCapture: (id: number) => void (t.captured = id),
    releasePointerCapture: () => void (t.captured = null),
    hasPointerCapture: (id: number) => t.captured === id,
    classList: { add() {}, remove() {} },
  });
  return t;
}
const ev = (type: string, p: Partial<{ pointerId: number; clientX: number; clientY: number; buttons: number; button: number; shiftKey: boolean }>, target?: unknown) => {
  const e = new Event(type, { cancelable: true });
  Object.assign(e, { pointerId: 1, clientX: 0, clientY: 0, buttons: 1, button: 0, shiftKey: false, ...p });
  if (target) Object.defineProperty(e, 'target', { value: target });
  return e;
};

describe('a popout map panning by the pointer', () => {
  it('pans by each move once past a click, holds the pointer, and stops at the release', () => {
    const el = box();
    const win = new EventTarget();
    const pans: [number, number][] = [];
    const off = panByPointer(el as unknown as HTMLElement, win as unknown as Window, { panBy: (d: [number, number]) => void pans.push(d) } as never);
    el.dispatchEvent(ev('pointerdown', { clientX: 100, clientY: 100 }));
    // a click's wobble: no pan
    el.dispatchEvent(ev('pointermove', { clientX: 102, clientY: 101 }));
    expect(pans).toEqual([]);
    expect(el.captured).toBe(null);
    // a pan: the pointer held, the map moved the other way by each move
    el.dispatchEvent(ev('pointermove', { clientX: 110, clientY: 104 }));
    el.dispatchEvent(ev('pointermove', { clientX: 130, clientY: 100 }));
    expect(pans).toEqual([
      [-10, -4],
      [-20, 4],
    ]);
    expect(el.captured).toBe(1);
    el.dispatchEvent(ev('pointerup', {}));
    expect(el.captured).toBe(null);
    // after the release: moves don't pan
    el.dispatchEvent(ev('pointermove', { clientX: 300, clientY: 300, buttons: 0 }));
    el.dispatchEvent(ev('pointermove', { clientX: 400, clientY: 300, buttons: 1 }));
    expect(pans).toHaveLength(2);
    // the click that ended the pan doesn't reach what's under it; the next one does
    const c1 = ev('click', {});
    el.dispatchEvent(c1);
    expect(c1.defaultPrevented).toBe(true);
    const c2 = ev('click', {});
    el.dispatchEvent(c2);
    expect(c2.defaultPrevented).toBe(false);
    off();
  });

  it('never follows a pointer with the button up, even with no release seen', () => {
    const el = box();
    const win = new EventTarget();
    const pans: [number, number][] = [];
    panByPointer(el as unknown as HTMLElement, win as unknown as Window, { panBy: (d: [number, number]) => void pans.push(d) } as never);
    el.dispatchEvent(ev('pointerdown', { clientX: 0, clientY: 0 }));
    el.dispatchEvent(ev('pointermove', { clientX: 20, clientY: 0 }));
    expect(pans).toHaveLength(1);
    // the release lost (another window took it): the next move, button up, ends it
    el.dispatchEvent(ev('pointermove', { clientX: 60, clientY: 0, buttons: 0 }));
    el.dispatchEvent(ev('pointermove', { clientX: 90, clientY: 0, buttons: 1 }));
    expect(pans).toHaveLength(1);
    expect(el.captured).toBe(null);
    // the window losing focus mid-pan ends it too
    el.dispatchEvent(ev('pointerdown', { clientX: 0, clientY: 0 }));
    el.dispatchEvent(ev('pointermove', { clientX: 20, clientY: 0 }));
    win.dispatchEvent(new Event('blur'));
    el.dispatchEvent(ev('pointermove', { clientX: 50, clientY: 0 }));
    expect(pans).toHaveLength(2);
  });

  it('leaves the zoom buttons, shift (box zoom) and other buttons alone', () => {
    const el = box();
    const pans: [number, number][] = [];
    panByPointer(el as unknown as HTMLElement, new EventTarget() as unknown as Window, { panBy: (d: [number, number]) => void pans.push(d) } as never);
    const control = { closest: (s: string) => (s === '.leaflet-control' ? {} : null) };
    el.dispatchEvent(ev('pointerdown', {}, control));
    el.dispatchEvent(ev('pointermove', { clientX: 50 }));
    el.dispatchEvent(ev('pointerdown', { shiftKey: true }));
    el.dispatchEvent(ev('pointermove', { clientX: 50 }));
    el.dispatchEvent(ev('pointerdown', { button: 2 }));
    el.dispatchEvent(ev('pointermove', { clientX: 50 }));
    expect(pans).toEqual([]);
  });
});
