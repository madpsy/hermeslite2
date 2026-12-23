// A side panel as widgets: the rail of its panels' icons, and where the open ones go over the spectrum. Resting the
// pointer on an icon opens its panel until the pointer leaves it; a click keeps it open until it's clicked again. The
// panels are the dock's own (Dock.tsx), in the page all along as they are on a folded side, so one opened is as it was
// left. The places are worked out in engine/widgets.ts, the pointer's timing in engine/peek.ts.

import { useEffect, useLayoutEffect, useRef, useSyncExternalStore, type PointerEvent as RPointerEvent } from 'react';
import { create } from 'zustand';
import * as D from '../engine/dock';
import { peek } from '../engine/peek';
import { useTxNow } from '../engine/smeter';
import * as WG from '../engine/widgets';
import { edit, useDock } from './Dock';
import { PanelIcon } from './panelicons';

interface WidgetStore {
  /** Where each open one is, in the workspace (px). */
  at: Record<string, WG.Box>;
  /** Which is over which, the last one asked for at the end; and whether that one is over the floating panels too. */
  stack: string[];
  front: boolean;
  /** The one being resized. */
  sizing: string | null;
}
export const useWidgets = create<WidgetStore>(() => ({ at: {}, stack: [], front: false, sizing: null }));

export const usePeek = () => useSyncExternalStore(peek.subscribe, peek.get);

/** Whether a panel is on the screen: shown, and if it's a widget, open or pointed at. */
export function useOnScreen(id: string): boolean {
  const up = useDock((s) => !s.docked || D.up(s.layout, id));
  const pointed = usePeek() === id;
  return up || pointed;
}

export function raiseWidget(id: string): void {
  useWidgets.setState((s) => ({ front: true, stack: [...s.stack.filter((x) => x !== id), id] }));
}

/** Kept open, or let go of: with the pointer on it, open for as long as that stays. */
export function pinWidget(id: string, on: boolean): void {
  edit((l) => D.openWidget(l, id, on));
  if (!on && useDock.getState().layout.widgets.hover) peek.show(id);
  else peek.drop();
}

export function closeWidget(id: string): void {
  edit((l) => D.openWidget(l, id, false));
  peek.drop();
}

/** (a pointer that can't rest on anything, a finger, sends its "enter" with the tap that's opening it) */
const rests = (e: { pointerType: string }) => e.pointerType !== 'touch';
/** (from one part of an icon to another) */
const within = (e: RPointerEvent) => e.relatedTarget instanceof Node && e.currentTarget.contains(e.relatedTarget);

/** A side's icons, in its panels' order: `ids`, those with something in them. */
export function WidgetRail({
  side,
  ids,
  line,
  drag,
}: {
  side: 'left' | 'right';
  ids: string[];
  /** Where a panel dragged here would go: before this icon, or null after them all. */
  line: string | null | undefined;
  /** An icon dragged: true from `end` when it was (so it's no click). */
  drag: { start: (e: RPointerEvent, id: string) => void; move: (e: RPointerEvent) => void; end: () => boolean; cancel: () => void };
}) {
  const open = useDock((s) => s.layout.widgets.open);
  const hover = useDock((s) => s.layout.widgets.hover);
  const pointed = usePeek();
  const keyed = useTxNow((x) => !!x.st?.keyed);
  const dragged = useRef(false);
  const stop = useRef<string | null>(null);
  const first = stop.current && ids.includes(stop.current) ? stop.current : ids[0];
  return (
    <nav
      className="wrail"
      role="toolbar"
      aria-orientation="vertical"
      aria-label={`${side === 'left' ? 'Left' : 'Right'} side’s panels`}
      onKeyDown={(e) => {
        const at = ids.indexOf((e.target as HTMLElement).dataset.panel ?? '');
        const to = e.key === 'ArrowDown' ? at + 1 : e.key === 'ArrowUp' ? at - 1 : e.key === 'Home' ? 0 : e.key === 'End' ? ids.length - 1 : -1;
        if (at < 0 || !ids[to]) return;
        // (the arrows' own shortcuts tune: not from here)
        e.preventDefault();
        e.stopPropagation();
        e.currentTarget.querySelector<HTMLElement>(`[data-panel="${ids[to]}"]`)?.focus();
      }}
    >
      {keyed && <span className="dock-rail-tx">TX</span>}
      {ids.map((id) => {
        const on = open.includes(id);
        const title = D.title(id);
        return (
          <button
            key={id}
            className={`wrail-btn ${on ? 'on' : ''} ${pointed === id ? 'pointed' : ''} ${line === id ? 'before' : ''}`}
            data-panel={id}
            aria-label={title}
            aria-expanded={on || pointed === id}
            // (the panel that opens has its name)
            title={hover ? undefined : title}
            tabIndex={id === first ? 0 : -1}
            onFocus={() => (stop.current = id)}
            onPointerDown={(e) => {
              dragged.current = false;
              drag.start(e, id);
            }}
            onPointerMove={drag.move}
            onPointerUp={() => (dragged.current = drag.end())}
            onPointerCancel={drag.cancel}
            // (over and out, not enter and leave: React misses an enter from something just gone from the page, as a menu
            // closed from the keyboard)
            onPointerOver={(e) => {
              if (!hover || e.buttons || !rests(e) || within(e)) return;
              if (on) peek.leave();
              else peek.enter(id);
            }}
            onPointerOut={(e) => rests(e) && !within(e) && peek.leave(!e.relatedTarget)}
            onClick={(e) => {
              // (a click leaves the focus where it was: the arrow keys and space are the radio's)
              if (e.detail) e.currentTarget.blur();
              if (dragged.current) return void (dragged.current = false);
              edit((l) => D.openWidget(l, id, !on));
              if (!on) raiseWidget(id);
              peek.drop(on ? id : null);
            }}
          >
            <PanelIcon id={id} size={18} />
          </button>
        );
      })}
      {line === null && <div className="dock-line" />}
    </nav>
  );
}

const frame = (id: string) => useDock.getState().work?.querySelector<HTMLElement>(`.dock-side.widgets .panel[data-panel="${id}"]`) ?? null;
/** The furthest one pointed at may open from its icon: further, it's by its icon over whatever is there. */
const REACH = 720;
/** Clear of the rails and the edges. */
const EDGE = 4;
const TYPING = 'input:not([type=range]):not([type=checkbox]):not([type=radio]):not([type=button]), textarea, [contenteditable="true"]';
const DIALOG = '.picker-wrap, [aria-modal="true"]';

/** Places the open widgets, and minds the one pointed at. (Draws nothing: they're in their sides.) */
export function WidgetPlaces() {
  const layout = useDock((s) => s.layout);
  const work = useDock((s) => s.work);
  const pointed = usePeek();
  const sizing = useWidgets((s) => s.sizing);
  const open = layout.widgets.open.filter((id) => D.railOf(layout, id));
  const peeking = pointed && D.railOf(layout, pointed) && !open.includes(pointed) ? pointed : null;
  const shown = peeking ? [...open, peeking] : open;
  const key = shown.join();
  /** Each one's icon's height down the room, as it was when it opened (a scrolled rail doesn't take them along). */
  const anchors = useRef(new Map<string, { side: string; at: number }>());
  const room = useRef('');
  const under = useRef<string | null>(null);

  useLayoutEffect(() => {
    const centre = work?.querySelector<HTMLElement>(':scope > .centre');
    if (!work || !centre) return;
    const place = () => {
      const l = useDock.getState().layout;
      const o = work.getBoundingClientRect();
      const c = centre.getBoundingClientRect();
      const [x0, y0] = [c.left - o.left + EDGE, c.top - o.top + EDGE];
      const size = { w: Math.max(1, Math.floor(c.width - 2 * EDGE)), h: Math.max(1, Math.floor(c.height - 2 * EDGE)) };
      // (another size of window: each by its icon again)
      const now = `${x0},${y0},${size.w},${size.h}`;
      const fresh = room.current !== now;
      room.current = now;
      const was = useWidgets.getState().at;
      const before = new Map<string, WG.Box>();
      const items: WG.Item[] = [];
      for (const id of [...anchors.current.keys()]) if (!shown.includes(id)) anchors.current.delete(id);
      for (const id of shown) {
        const el = frame(id);
        const side = D.railOf(l, id);
        if (!el || !side || !el.offsetHeight) continue;
        let a = anchors.current.get(id);
        const kept = !fresh && a?.side === side;
        if (!kept) {
          const icon = work.querySelector(`.wrail-btn[data-panel="${id}"]`)?.getBoundingClientRect();
          a = { side, at: icon ? icon.top + icon.height / 2 - c.top - EDGE : 0 };
          anchors.current.set(id, a);
        } else if (was[id]) before.set(id, { ...was[id], x: was[id].x - x0, y: was[id].y - y0 });
        items.push({ id, side, at: a!.at, w: el.offsetWidth, h: el.offsetHeight });
      }
      const hand = under.current && shown.includes(under.current) ? under.current : null;
      const places = WG.placeWidgets(items, size, before, { first: sizing ?? (hand !== peeking ? hand : null), held: hand === peeking ? peeking : null });
      const p = peeking ? places.get(peeking) : undefined;
      if (p) {
        const it = items.find((i) => i.id === peeking)!;
        const home = WG.widgetHome(it, size);
        if (hand !== peeking && Math.max(Math.abs(p.x - home.x), Math.abs(p.y - home.y)) > REACH) Object.assign(p, home);
        peek.setFar(p.x !== home.x || it.at < p.y || it.at > p.y + p.h);
      }
      const at: Record<string, WG.Box> = {};
      for (const [id, r] of places) at[id] = { ...r, x: r.x + x0, y: r.y + y0 };
      if (JSON.stringify(at) !== JSON.stringify(was)) useWidgets.setState({ at });
    };
    place();
    const ro = new ResizeObserver(place);
    ro.observe(centre);
    for (const id of shown) {
      const el = frame(id);
      if (el) ro.observe(el);
    }
    return () => ro.disconnect();
  }, [work, key, layout, peeking, sizing]);

  // The pointer in and out of them. (The browser's own events, not React's: the panels' contents are portals from
  // elsewhere in the tree.)
  useEffect(() => {
    const offs = shown.map((id) => {
      const el = frame(id);
      const enter = () => {
        under.current = id;
        if (id === peek.get()) peek.hold();
      };
      const leave = (e: PointerEvent) => {
        if (under.current === id) under.current = null;
        if (id === peek.get()) peek.leave(!e.relatedTarget);
      };
      const down = () => raiseWidget(id);
      el?.addEventListener('pointerenter', enter);
      el?.addEventListener('pointerleave', leave);
      el?.addEventListener('pointerdown', down);
      return () => {
        if (under.current === id) under.current = null;
        el?.removeEventListener('pointerenter', enter);
        el?.removeEventListener('pointerleave', leave);
        el?.removeEventListener('pointerdown', down);
      };
    });
    return () => offs.forEach((f) => f());
  }, [key]);

  // The one pointed at isn't closed under a hand: while a button is down (a slider dragged past its edge, PTT held), a
  // list open, a field in it being typed in, or a dialog up.
  useEffect(() => {
    if (!peeking) return;
    raiseWidget(peeking);
    let isDown = false;
    let used = false;
    let picking = false;
    let last = Infinity;
    const mine = (t: EventTarget | null) => !!t && !!frame(peeking)?.contains(t as Node);
    const down = (e: PointerEvent) => {
      const t = e.target as Element;
      isDown = true;
      picking = mine(t) && !!t.closest('select');
      used = mine(t);
      if (!used && t.closest?.('.centre') && !t.closest(DIALOG)) peek.drop();
    };
    const release = () => (isDown = false);
    const change = (e: Event) => {
      if (!picking || !mine(e.target)) return;
      picking = false;
      peek.hold();
    };
    const move = (e: PointerEvent) => {
      const t = e.target as Element;
      const r = frame(peeking)?.getBoundingClientRect();
      const from = last;
      last = r ? Math.hypot(Math.max(r.left - e.clientX, 0, e.clientX - r.right), Math.max(r.top - e.clientY, 0, e.clientY - r.bottom)) : Infinity;
      picking = false; // (the pointer is over the page again: no list in the way)
      if (mine(t) || t.closest?.('.wrail-btn')) return;
      if (last < from) peek.coming();
      else peek.stray();
    };
    const keydown = (e: KeyboardEvent) => {
      if (mine(e.target)) used = true;
      if (e.key === 'Escape' && !document.querySelector(DIALOG)) peek.drop();
    };
    peek.setBusy(() => {
      const a = document.activeElement;
      return isDown || picking || !!document.querySelector(DIALOG) || (used && mine(a) && !!a?.matches(TYPING));
    });
    document.addEventListener('pointerdown', down, true);
    document.addEventListener('pointerup', release, true);
    document.addEventListener('pointercancel', release, true);
    document.addEventListener('change', change, true);
    document.addEventListener('pointermove', move);
    document.addEventListener('keydown', keydown, true);
    return () => {
      peek.setBusy(null);
      document.removeEventListener('pointerdown', down, true);
      document.removeEventListener('pointerup', release, true);
      document.removeEventListener('pointercancel', release, true);
      document.removeEventListener('change', change, true);
      document.removeEventListener('pointermove', move);
      document.removeEventListener('keydown', keydown, true);
    };
  }, [peeking]);

  // (its icon gone from the rails, or pointing turned off)
  const adrift = pointed !== null && !D.railOf(layout, pointed);
  useEffect(() => {
    if (adrift || !layout.widgets.hover) peek.drop();
  }, [adrift, layout.widgets.hover]);
  useEffect(() => () => peek.drop(), []);
  // (one opened by a button elsewhere: in front)
  const last = open[open.length - 1];
  const had = useRef(open);
  useEffect(() => {
    if (last && !had.current.includes(last)) raiseWidget(last);
    had.current = open;
  }, [open.join()]);
  return null;
}

/** An open widget's corner to size it by: the one away from its side's edge. A drag straight across leaves its height
 * to its contents. */
export function SizeGrip({ id, side }: { id: string; side: 'left' | 'right' }) {
  const from = useRef<{ x: number; y: number; w: number; h: number; maxW: number; maxH: number; tall: boolean } | null>(null);
  const done = () => {
    from.current = null;
    useWidgets.setState({ sizing: null });
  };
  return (
    <span
      className={`widget-grip ${side}`}
      title="Drag to size it; double-click for its own size again"
      onPointerDown={(e) => {
        const r = useWidgets.getState().at[id];
        const c = useDock.getState().work?.querySelector<HTMLElement>(':scope > .centre');
        if (e.button !== 0 || !r || !c) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        // (as far as the far edge: past it, it would have to slide away from the hand)
        const [l, t] = [c.offsetLeft, c.offsetTop];
        const maxW = side === 'right' ? r.x + r.w - l - EDGE : l + c.clientWidth - EDGE - r.x;
        from.current = { x: e.clientX, y: e.clientY, w: r.w, h: r.h, maxW, maxH: t + c.clientHeight - EDGE - r.y, tall: useDock.getState().layout.widgets.sizes[id]?.h !== undefined };
        useWidgets.setState({ sizing: id });
      }}
      onPointerMove={(e) => {
        const f = from.current;
        if (!f) return;
        const dy = e.clientY - f.y;
        if (Math.abs(dy) >= 8) f.tall = true;
        const w = Math.min(f.maxW, f.w + (side === 'right' ? f.x - e.clientX : e.clientX - f.x));
        const h = Math.min(f.maxH, f.h + dy);
        edit((l) => D.sizeWidget(l, id, { w: Math.max(1, w), ...(f.tall ? { h: Math.max(1, h) } : {}) }));
      }}
      onPointerUp={done}
      onPointerCancel={done}
      onDoubleClick={() => edit((l) => D.sizeWidget(l, id, null))}
    />
  );
}
