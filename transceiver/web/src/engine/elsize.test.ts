import { describe, expect, it } from 'vitest';
import { forget, sizeOf } from './elsize';

// A window with a ResizeObserver run by hand, and elements that count how often their size is read.
function world() {
  const observed = new Set<unknown>();
  let fire: (entries: { target: unknown; contentRect: { width: number; height: number } }[]) => void = () => {};
  class RO {
    constructor(cb: typeof fire) {
      fire = cb;
    }
    observe(el: unknown) {
      observed.add(el);
    }
    unobserve(el: unknown) {
      observed.delete(el);
    }
  }
  const win = { ResizeObserver: RO };
  const el = (w: number, h: number) => {
    const e = { reads: 0, ownerDocument: { defaultView: win } } as unknown as HTMLElement & { reads: number };
    Object.defineProperty(e, 'clientWidth', { get: () => (e.reads++, w) });
    Object.defineProperty(e, 'clientHeight', { get: () => (e.reads++, h) });
    return e;
  };
  return { el, observed, resize: (target: unknown, width: number, height: number) => fire([{ target, contentRect: { width, height } }]) };
}

describe('an element’s size kept, not read each frame', () => {
  it('read once, then kept; a resize seen at once and the drawing told; forgotten, no longer observed', () => {
    const W = world();
    const c = W.el(640, 200);
    let told = 0;
    expect(sizeOf(c, () => told++)).toEqual({ w: 640, h: 200, on: expect.anything() });
    for (let i = 0; i < 100; i++) sizeOf(c);
    expect(c.reads).toBe(2);
    expect(W.observed.has(c)).toBe(true);
    W.resize(c, 800.4, 250.6);
    expect([sizeOf(c).w, sizeOf(c).h]).toEqual([800, 251]);
    expect(told).toBe(1);
    W.resize(c, 800, 251); // (the same size: nothing to draw again)
    expect(told).toBe(1);
    forget(c);
    expect(W.observed.has(c)).toBe(false);
  });

  it('with no ResizeObserver (a test, an old browser): read as before', () => {
    const e = { clientWidth: 300, clientHeight: 100, ownerDocument: { defaultView: {} } } as unknown as HTMLElement;
    expect(sizeOf(e)).toEqual({ w: 300, h: 100 });
  });
});
