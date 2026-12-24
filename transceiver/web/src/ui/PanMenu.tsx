// The menu a right-click on a pane's spectrum or waterfall opens (on a touch screen, a finger held): small, at the
// pointer, for what's under it. It's made of parts, each any module's own (`addPart`): what it offers there, and,
// for the part that comes first, something of its own over the entries (the bookmarks': a name and Save).

import { useEffect, useLayoutEffect, useRef, type ComponentType } from 'react';
import { createPortal } from 'react-dom';
import { create } from 'zustand';
import type { PanAt } from '../engine/panadapter';
import { popupAt } from './popup';
import * as notch from './notchctl';

/** Where it was opened: the point, and the receiver a click there would tune (null: none). */
export interface MenuAt extends PanAt {
  rx: number | null;
}

export interface Entry {
  id: string;
  label: string;
  title?: string;
  danger?: boolean;
  run: () => void;
}

export interface Part {
  id: string;
  /** Lower first. */
  order: number;
  /** What it offers there ([]: nothing). */
  entries: (at: MenuAt) => Entry[];
  /** Over the entries, where it has something there. */
  Head?: ComponentType<{ at: MenuAt; close: () => void }>;
}

const parts: Part[] = [];
export function addPart(p: Part): () => void {
  parts.push(p);
  parts.sort((a, b) => a.order - b.order);
  return () => void parts.splice(parts.indexOf(p), 1);
}

/** Each part and what it offers there. */
export const partsAt = (at: MenuAt): { id: string; Head?: Part['Head']; list: Entry[] }[] => parts.map(({ id, Head, entries }) => ({ id, Head, list: entries(at) }));

const useMenu = create<{ at: MenuAt | null }>(() => ({ at: null }));
export const openPanMenu = (at: MenuAt): void => useMenu.setState({ at });
export const closePanMenu = (): void => useMenu.setState({ at: null });

// A notch in the selected receiver's passband (at once, without the menu: shift-click).
addPart({
  id: 'notch',
  order: 50,
  entries: ({ passband: p, hz, marks, spot }) =>
    !p || marks.length || spot
      ? []
      : p.notch === null
        ? [{ id: 'add', label: 'Notch here', title: 'A notch at this frequency, on whatever carrier is there (shift-click places one at once)', run: () => void notch.addAt(p.id, hz) }]
        : [{ id: 'remove', label: 'Remove this notch', title: 'Take this notch away (a double-click on it does too)', run: () => notch.removeAt(p.id, p.notch!) }],
});

export function PanMenuHost() {
  const at = useMenu((s) => s.at);
  return at && createPortal(<Menu key={`${at.x},${at.y},${at.hz}`} at={at} />, at.doc.body);
}

function Menu({ at }: { at: MenuAt }) {
  const ref = useRef<HTMLDivElement>(null);
  const win = at.doc.defaultView ?? window;
  useLayoutEffect(() => {
    const el = ref.current!;
    const place = () => {
      const m = el.getBoundingClientRect();
      // (a finger covers what's under it: the menu a little clear of it)
      const gap = at.touch ? 14 : 0;
      const p = popupAt({ left: at.x + 2, right: at.x + 2, top: at.y - gap, bottom: at.y + gap }, m.width, m.height, win.innerWidth, win.innerHeight);
      el.style.left = `${p.left}px`;
      el.style.top = `${p.top}px`;
      el.style.visibility = 'visible';
    };
    place();
    // (a phone's keyboard shrinks the window: still in it)
    win.addEventListener('resize', place);
    return () => win.removeEventListener('resize', place);
  }, [at, win]);
  useEffect(() => {
    const el = ref.current!;
    const doc = at.doc;
    const had = doc.activeElement as HTMLElement | null;
    // (the name, ready to type over or keep with Enter; not on a touch screen, whose keyboard would cover the pane)
    const first = el.querySelector<HTMLElement>(at.touch ? 'button' : 'input, button');
    first?.focus({ preventScroll: true });
    if (first?.tagName === 'INPUT') (first as HTMLInputElement).select();
    const off = (e: Event) => {
      const t = e.target as Element;
      if (el.contains(t)) return;
      closePanMenu();
      // (a press on a pane only puts the menu away: it doesn't tune too)
      if (e.type === 'pointerdown' && t.tagName === 'CANVAS') e.stopPropagation();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        closePanMenu();
      } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        const all = [...el.querySelectorAll<HTMLElement>('input, button:not(:disabled)')];
        const i = all.indexOf(doc.activeElement as HTMLElement);
        e.preventDefault();
        e.stopPropagation();
        all[(i + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length]?.focus();
      }
    };
    doc.addEventListener('pointerdown', off, true);
    doc.addEventListener('wheel', off, true);
    doc.addEventListener('keydown', key, true);
    win.addEventListener('blur', closePanMenu);
    return () => {
      doc.removeEventListener('pointerdown', off, true);
      doc.removeEventListener('wheel', off, true);
      doc.removeEventListener('keydown', key, true);
      win.removeEventListener('blur', closePanMenu);
      // (the focus back where it was, unless something else has it now)
      if (had?.isConnected && (doc.activeElement === doc.body || !doc.activeElement)) had.focus({ preventScroll: true });
    };
  }, [at, win]);
  return (
    <div ref={ref} className="pan-menu" role="dialog" aria-label="Here on the spectrum" onContextMenu={(e) => e.preventDefault()}>
      {partsAt(at).map(({ id, Head, list }) => (
        <div key={id} className="pan-menu-part">
          {Head && <Head at={at} close={closePanMenu} />}
          {list.map((x) => (
            <button
              key={x.id}
              className={x.danger ? 'danger' : ''}
              title={x.title}
              onClick={() => {
                closePanMenu();
                x.run();
              }}
            >
              {x.label}
            </button>
          ))}
        </div>
      ))}
    </div>
  );
}
