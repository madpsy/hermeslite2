// An element's size (CSS px, as clientWidth and clientHeight give it) kept from a ResizeObserver, for what draws every
// frame: reading clientWidth makes the browser lay the page out again whenever anything on it has changed, and a
// frame's draws read it many times. The observer has it right before the frame that shows a new size is painted.

interface Kept {
  w: number;
  h: number;
  on: Set<() => void>;
}

const kept = new WeakMap<Element, Kept>();
const observers = new WeakMap<object, ResizeObserver>();

function observerFor(el: Element): ResizeObserver | null {
  const win = (el.ownerDocument?.defaultView ?? globalThis) as unknown as { ResizeObserver?: typeof ResizeObserver };
  const RO = win.ResizeObserver;
  if (!RO) return null;
  let ro = observers.get(win);
  if (!ro) {
    ro = new RO((entries) => {
      for (const e of entries) {
        const k = kept.get(e.target);
        if (!k) continue;
        const w = Math.round(e.contentRect.width);
        const h = Math.round(e.contentRect.height);
        if (w === k.w && h === k.h) continue;
        k.w = w;
        k.h = h;
        for (const f of k.on) f();
      }
    });
    observers.set(win, ro);
  }
  return ro;
}

/** `el`'s size, kept up to date from now on (`changed` called when it changes); the first time, read once. */
export function sizeOf(el: HTMLElement, changed?: () => void): Readonly<{ w: number; h: number }> {
  let k = kept.get(el);
  if (!k) {
    const ro = observerFor(el);
    if (!ro) return { w: el.clientWidth, h: el.clientHeight };
    k = { w: el.clientWidth, h: el.clientHeight, on: new Set() };
    kept.set(el, k);
    ro.observe(el);
  }
  if (changed) k.on.add(changed);
  return k;
}

/** `el` no longer watched (its drawing gone): not observed, nothing called. */
export function forget(el: HTMLElement): void {
  if (!kept.delete(el)) return;
  observerFor(el)?.unobserve(el);
}
