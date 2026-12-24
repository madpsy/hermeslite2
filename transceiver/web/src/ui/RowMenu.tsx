// A row's own menu (a decode's, a candidate's, a station's): right-click it, or hold a finger on it. It opens where the
// pointer is, inside its own window; a choice, Esc, a click elsewhere or a scroll closes it, and the keyboard goes back
// to where it was. Arrow keys move in it.

import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as RPointerEvent, type MouseEvent as RMouseEvent, type ReactNode } from 'react';
import { HOLD_MS } from '../engine/press';
import { popupAt } from './popup';

export interface MenuItem {
  text: string;
  title?: string;
  run: () => void;
}
interface Open {
  x: number;
  y: number;
  label: string;
  items: MenuItem[];
}

/** A finger that moves this far is scrolling, not holding. */
const SLOP = 10;

/** `on(label, items)`: a row's handlers; `menu`: what to draw, anywhere in the same window. */
export function useRowMenu(): { on: (label: string, items: () => MenuItem[]) => object; menu: ReactNode } {
  const [open, setOpen] = useState<Open | null>(null);
  const hold = useRef<{ t: number; x: number; y: number } | null>(null);
  // (a hold's own click, as the finger lifts, isn't one)
  const held = useRef(false);
  const drop = () => {
    if (hold.current) window.clearTimeout(hold.current.t);
    hold.current = null;
  };
  useEffect(() => drop, []);
  const show = (x: number, y: number, label: string, items: MenuItem[]) => items.length && setOpen({ x, y, label, items });
  const on = (label: string, items: () => MenuItem[]) => ({
    onContextMenu: (e: RMouseEvent) => {
      const list = items();
      if (!list.length) return;
      e.preventDefault();
      drop();
      show(e.clientX, e.clientY, label, list);
    },
    onPointerDown: (e: RPointerEvent) => {
      held.current = false;
      if (e.pointerType === 'mouse') return;
      drop();
      const { clientX: x, clientY: y } = e;
      hold.current = {
        x,
        y,
        t: window.setTimeout(() => {
          hold.current = null;
          held.current = true;
          show(x, y, label, items());
        }, HOLD_MS),
      };
    },
    onPointerMove: (e: RPointerEvent) => {
      if (hold.current && Math.hypot(e.clientX - hold.current.x, e.clientY - hold.current.y) > SLOP) drop();
    },
    onPointerUp: drop,
    onPointerCancel: drop,
    onClickCapture: (e: RMouseEvent) => {
      if (!held.current) return;
      held.current = false;
      e.preventDefault();
      e.stopPropagation();
    },
  });
  return { on, menu: open && <Menu o={open} onClose={() => setOpen(null)} /> };
}

function Menu({ o, onClose }: { o: Open; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useLayoutEffect(() => {
    const el = ref.current!;
    const doc = el.ownerDocument;
    const win = doc.defaultView ?? window;
    const back = doc.activeElement as HTMLElement | null;
    const b = el.getBoundingClientRect();
    const p = popupAt({ left: o.x, right: o.x, top: o.y, bottom: o.y }, b.width, b.height, win.innerWidth, win.innerHeight);
    el.style.left = `${p.left}px`;
    el.style.top = `${p.top}px`;
    el.style.visibility = 'visible';
    el.querySelector('button')?.focus();
    const away = (e: Event) => {
      if (!el.contains(e.target as Node)) close.current();
    };
    doc.addEventListener('pointerdown', away, true);
    doc.addEventListener('wheel', away, true);
    return () => {
      doc.removeEventListener('pointerdown', away, true);
      doc.removeEventListener('wheel', away, true);
      back?.focus?.();
    };
  }, [o]);
  return (
    <div
      className="row-menu"
      role="menu"
      aria-label={o.label}
      ref={ref}
      style={{ visibility: 'hidden' }}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => {
        const all = [...ref.current!.querySelectorAll('button')];
        const i = all.indexOf(e.target as HTMLButtonElement);
        if (e.key === 'Escape') onClose();
        else if (e.key === 'ArrowDown') all[(i + 1) % all.length]!.focus();
        else if (e.key === 'ArrowUp') all[(i - 1 + all.length) % all.length]!.focus();
        else return;
        // (Esc halts Tx in a decoder's window: not while it's this menu's)
        e.preventDefault();
        e.stopPropagation();
      }}
    >
      <b>{o.label}</b>
      {o.items.map((x) => (
        <button
          key={x.text}
          type="button"
          role="menuitem"
          title={x.title}
          onClick={() => {
            onClose();
            x.run();
          }}
        >
          {x.text}
        </button>
      ))}
    </div>
  );
}
