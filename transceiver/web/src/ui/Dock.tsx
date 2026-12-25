// The desktop layout's frame: the side panels either side of the spectrum, the panels in them and floating over it,
// dragging (a title bar to another place in a side, to the other side, or over the spectrum to float), resizing,
// and the Panels menu; a side as widgets, its panels opened from a rail of icons (Widgets.tsx); and the panels in windows of their own (engine/windows.ts). Components put their controls into a panel with <InPanel id>: on a phone (no dock) into
// the one panel its sheet shows (Phone.tsx).

import { createPortal } from 'react-dom';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { create } from 'zustand';
import { notify } from '../store';
import * as D from '../engine/dock';
import { peek } from '../engine/peek';
import { PAD } from '../engine/phone';
import * as P from '../engine/prefs';
import * as windows from '../engine/windows';
import { InWindow } from './InWindow';
import * as txctl from './txctl';
import { SkimMark } from './Skimmer';
import { useTxNow } from '../engine/smeter';
import { typingIn } from '../engine/keys';
import { widgetSize } from '../engine/widgets';
import { PanelIcon } from './panelicons';
import { closeWidget, pinWidget, SizeGrip, usePeek, useWidgets, WidgetPlaces, WidgetRail } from './Widgets';

interface DockStore {
  /** The dock is in use (a screen wider than a phone's). */
  docked: boolean;
  layout: D.DockLayout;
  /** Each shown panel's body, for the controls to go into. */
  slots: Record<string, HTMLElement | undefined>;
  /** The workspace (between the top bar and the status bar): floats are placed in it. */
  work: HTMLElement | null;
  /** Without a dock (a phone): the panel shown (engine/phone.ts). */
  phone: string;
}

function workSize(): [number, number] {
  const w = useDock.getState().work;
  return w ? [w.clientWidth, w.clientHeight] : [window.innerWidth, window.innerHeight - 100];
}

export const useDock = create<DockStore>(() => ({
  docked: false,
  layout: D.load(localStorage, window.innerWidth, window.innerHeight - 100),
  slots: {},
  work: null,
  phone: P.get('phonePanel'),
}));

/** A phone's panel chosen (and kept). */
export function setPhonePanel(id: string): void {
  useDock.setState({ phone: id });
  P.put('phonePanel', id);
}

/** Change the layout (and keep it). */
export function edit(f: (l: D.DockLayout) => D.DockLayout): void {
  const l = f(useDock.getState().layout);
  useDock.setState({ layout: l });
  D.save(localStorage, l);
}

/** A panel for the buttons that open one (Audio…, VOX…): [there, set, up]. there: shown somewhere, so it has contents;
 * up: on the screen to stay, which is what a button shows and changes. They differ for a widget: closed, it's there (its
 * icon), and `set` opens and closes it, leaving the icon. In a window of its own, it's brought forward either way: the
 * window may be behind others, and its own close puts it away. */
export function usePanel(id: string): [boolean, (on: boolean) => void, boolean] {
  const on = useDock((s) => (s.docked ? D.visible(s.layout, id) : s.phone === id));
  const up = useDock((s) => (s.docked ? D.up(s.layout, id) : s.phone === id));
  const set = (v: boolean) => {
    if (!useDock.getState().docked) return setPhonePanel(v ? id : PAD);
    if (!windows.focus(winId(id))) edit((l) => (!v && D.railOf(l, id) ? D.openWidget(l, id, false) : D.show(l, id, v)));
  };
  return [on, set, up];
}

// ---------------------------------------------------------------------------------------------------------------
// Panels in windows of their own

const winId = (id: string) => `p-${id}`;

/** What ends when a panel's window goes: all transmitting, for the panels that key it (nothing may stay keyed with
 * its button gone); the test tones and the rehearsal, for those that start them. */
const ENDS: Record<string, 'all' | 'tests'> = { key: 'all', cw: 'all', vox: 'all', vk: 'all', txaudio: 'tests', ps: 'tests' };

/** A panel into a window of its own (or that window brought forward): as big as it is here, over where it is here
 * (`box`, in the page), unless it has had a window before. False when the browser refused it. */
export function popOutPanel(id: string, box?: DOMRect): boolean {
  if (windows.focus(winId(id))) return true;
  const home = D.PANELS.find((p) => p.id === id)?.home;
  const ok = windows.open(winId(id), {
    // (a little more than it has here: the title bar is taller, and a scrollbar would rewrap it; the top strip's are
    // as wide as the page, which they needn't be)
    size: typeof home === 'object' ? home : box ? { w: Math.round(Math.max(320, Math.min(900, box.width + 8))), h: Math.round(Math.max(160, box.height + 24)) } : { w: 420, h: 420 },
    ...(box ? { near: { x: Math.round(window.screenX + box.left), y: Math.round(window.screenY + window.outerHeight - window.innerHeight + box.top) } } : {}),
    at: useDock.getState().layout.windows[id]?.at,
    onMoved: (g) => edit((l) => D.setWindow(l, id, true, g)),
    onClosed: () => dockPanel(id),
    onGone: () => ENDS[id] && txctl.get()?.drop(ENDS[id]),
  });
  if (ok) edit((l) => D.setWindow(l, id, true));
  return ok;
}

/** popOutPanel, from a click: says so if the browser wouldn't. */
function popOutAsked(id: string, box?: DOMRect): void {
  if (!popOutPanel(id, box)) notify('The browser didn’t open the window: pop-ups are blocked for this page');
}

/** Back as it was (its window closes). */
export function dockPanel(id: string): void {
  windows.close(winId(id));
  if (D.inWindow(useDock.getState().layout, id)) edit((l) => D.setWindow(l, id, false));
}

/** Every panel back where it was. */
export function dockPanels(): void {
  for (const p of D.PANELS) if (D.inWindow(useDock.getState().layout, p.id)) dockPanel(p.id);
}

/** The panels a restore left out, in their windows again if the browser lets it; how many it wouldn't (back in the
 * main window). */
export function restorePanels(): number {
  let refused = 0;
  for (const p of D.PANELS) {
    if (!D.inWindow(useDock.getState().layout, p.id)) continue;
    if (windows.available() && popOutPanel(p.id)) continue;
    refused++;
    edit((l) => D.setWindow(l, p.id, false));
  }
  return refused;
}

/** The panels in windows, each drawn into its own. */
export function PanelWindows() {
  const wins = useDock((s) => s.layout.windows);
  return (
    <>
      {D.PANELS.filter((p) => wins[p.id]?.out).map((p) => (
        <InWindow key={p.id} id={winId(p.id)} title={`${p.title} · ${document.title}`}>
          <WindowedPanel id={p.id} />
        </InWindow>
      ))}
    </>
  );
}

function WindowedPanel({ id }: { id: string }) {
  const title = D.title(id);
  const body = useCallback((el: HTMLDivElement | null) => setSlot(id, el), [id]);
  return (
    <div className="popout">
      <section className="panel windowed" data-panel={id} aria-label={title}>
        <header className="panel-head">
          <PanelIcon id={id} />
          <span className="panel-title">{title}</span>
          {id === 'skimmer' && <SkimMark />}
          <button className="btn popbar-dock" title="Back into the main window, where it was" onClick={() => (dockPanel(id), edit((l) => D.show(l, id, true)))}>
            Dock
          </button>
        </header>
        <div className="panel-body" ref={body} />
      </section>
    </div>
  );
}

/** Where a panel's controls go: into the panel (nowhere while it's not shown). */
export function InPanel({ id, children }: { id: string; children: ReactNode }) {
  const slot = useDock((s) => s.slots[id]);
  return slot ? createPortal(children, slot) : null;
}

/** The element a panel's controls go into (null: not shown). */
export function useSlot(id: string): HTMLElement | null {
  return useDock((s) => s.slots[id] ?? null);
}

function setSlot(id: string, el: HTMLElement | null): void {
  const cur = useDock.getState().slots[id];
  if ((el ?? undefined) === cur) return;
  useDock.setState((s) => ({ slots: { ...s.slots, [id]: el ?? undefined } }));
}

/** A place for a panel's controls (a phone's). */
export function Slot({ id, className }: { id: string; className: string }) {
  const ref = useCallback((el: HTMLDivElement | null) => setSlot(id, el), [id]);
  return <div className={className} ref={ref} />;
}

// ---------------------------------------------------------------------------------------------------------------
// Dragging a panel

interface Drag {
  id: string;
  /** The pointer's offset in the title bar. */
  dx: number;
  dy: number;
  /** The ghost's place and size, in the workspace. */
  r: D.Rect;
  /** Where it would land. */
  to: D.DragTo;
  /** The pointer moved far enough to be a drag (not a click on the title). */
  moved: boolean;
  start: { x: number; y: number };
  floating: boolean;
  /** (a floating panel: the pointer resting over a side, to dock it there) */
  dwell: D.Dwell | null;
  /** The pointer, last seen (client). */
  at: { x: number; y: number };
}

const useDrag = create<{ drag: Drag | null }>(() => ({ drag: null }));

/** Where a drag at client (x, y) lands: in a side panel's stack (over it), else floating. */
function target(id: string, x: number, y: number): D.DragTo {
  for (const side of D.SIDES) {
    const el = document.querySelector<HTMLElement>(`.dock-side[data-side='${side}']`);
    if (!el) continue;
    const b = el.getBoundingClientRect();
    if (x >= b.left && x <= b.right && y >= b.top && y <= b.bottom) {
      // (a side that's widgets: among its icons)
    const frames = [...el.querySelectorAll<HTMLElement>(el.classList.contains('widgets') ? '.wrail-btn' : ':scope > .dock-scroll > .panel')].filter((f) => f.dataset.panel !== id && f.offsetHeight > 0);
      const spans = frames.map((f) => f.getBoundingClientRect());
      const i = side === 'top' ? D.dropIndex(spans, y, x) : D.dropIndex(spans, y);
      // (the index among all the side's panels, the hidden ones included)
      const all = useDock.getState().layout.sides[side].panels.filter((p) => p !== id);
      const before = frames[i]?.dataset.panel;
      return { side, index: before ? all.indexOf(before) : all.length };
    }
  }
  return 'float';
}

function startDrag(e: React.PointerEvent, id: string, frame: HTMLElement, floating: boolean): void {
  if (e.button !== 0 || (e.target as HTMLElement).closest('button')) return;
  beginDrag(e, id, frame.getBoundingClientRect(), floating);
}

/** An icon taken hold of: its panel comes away under the pointer, at the size it opens at. */
function startIcon(e: React.PointerEvent, id: string): void {
  if (e.button !== 0) return;
  const l = useDock.getState().layout;
  const side = D.railOf(l, id);
  const { w, h } = widgetSize(D.PANELS.find((p) => p.id === id)?.home, side ? l.sides[side].w : D.SIDE_MIN, l.widgets.sizes[id]);
  beginDrag(e, id, { left: e.clientX - 40, top: e.clientY - 13, width: w, height: h ?? 360 }, false);
}

function beginDrag(e: React.PointerEvent, id: string, fb: { left: number; top: number; width: number; height: number }, floating: boolean): void {
  const work = useDock.getState().work;
  if (!work) return;
  const wb = work.getBoundingClientRect();
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  const fl = useDock.getState().layout.floats.find((f) => f.id === id);
  const w = fl?.r.w ?? Math.min(Math.max(fb.width, 300), 480);
  const h = fl?.r.h ?? Math.min(Math.max(fb.height, 120), 420);
  useDrag.setState({
    drag: {
      id,
      dx: e.clientX - fb.left,
      dy: e.clientY - fb.top,
      r: { x: fb.left - wb.left, y: fb.top - wb.top, w, h },
      to: 'float',
      moved: false,
      start: { x: e.clientX, y: e.clientY },
      floating,
      dwell: null,
      at: { x: e.clientX, y: e.clientY },
    },
  });
  if (floating) edit((l) => D.raise(l, id));
}

// (a floating panel's pointer resting over a side: looked at again when it has rested long enough, with no move to
// do it)
let dwellTimer = 0;

/** Where the drag lands with the pointer where it was last seen. */
function land(d: Drag): Drag {
  const { to, dwell } = D.dragLanding(target(d.id, d.at.x, d.at.y), d.floating, d.dwell, d.at.x, d.at.y, performance.now());
  window.clearTimeout(dwellTimer);
  if (dwell && !dwell.armed)
    dwellTimer = window.setTimeout(() => {
      const cur = useDrag.getState().drag;
      if (cur?.moved) useDrag.setState({ drag: land(cur) });
    }, dwell.since + D.DOCK_DWELL_MS - performance.now() + 5);
  return { ...d, to, dwell };
}

function moveDrag(e: React.PointerEvent): void {
  const d = useDrag.getState().drag;
  const work = useDock.getState().work;
  if (!d || !work) return;
  const moved = d.moved || Math.hypot(e.clientX - d.start.x, e.clientY - d.start.y) > 5;
  if (!moved) return;
  const wb = work.getBoundingClientRect();
  const r = { ...d.r, x: e.clientX - wb.left - Math.min(d.dx, d.r.w - 40), y: e.clientY - wb.top - d.dy };
  useDrag.setState({ drag: land({ ...d, moved, r, at: { x: e.clientX, y: e.clientY } }) });
}

function stopDrag(): void {
  window.clearTimeout(dwellTimer);
  useDrag.setState({ drag: null });
}

/** True if it was a drag, not a click. */
function endDrag(): boolean {
  const d = useDrag.getState().drag;
  stopDrag();
  if (!d || !d.moved) return false;
  peek.drop();
  const [vw, vh] = workSize();
  if (d.to === 'float') edit((l) => (d.floating ? D.placeFloat(l, d.id, d.r, vw, vh) : D.float(l, d.id, d.r, vw, vh)));
  else {
    const t = d.to;
    edit((l) => D.dock(l, d.id, t.side, t.index));
  }
  return true;
}

// ---------------------------------------------------------------------------------------------------------------
// The frames

function Panel({ id, floating, widget }: { id: string; floating?: D.Rect; widget?: 'left' | 'right' }) {
  const ref = useRef<HTMLElement>(null);
  const collapsed = useDock((s) => !floating && !widget && s.layout.collapsed.includes(id));
  // The side it's in (left or right: the top strip doesn't scroll), and whether that side pins its first panel.
  const pinSide = useDock((s) => {
    if (floating || widget) return null;
    const w = D.whereIs(s.layout, id);
    return w && 'side' in w && w.side !== 'top' ? w.side : null;
  });
  const pinned = useDock((s) => (pinSide ? s.layout.sides[pinSide].pinned : false));
  const drag = useDrag((s) => (s.drag?.id === id && s.drag.moved ? s.drag : null));
  const title = D.title(id);
  const body = (el: HTMLDivElement | null) => setSlot(id, el);
  // A floating panel resized by its corner: kept.
  useEffect(() => {
    const el = ref.current;
    if (!floating || !el) return;
    let t = 0;
    const ro = new ResizeObserver(() => {
      window.clearTimeout(t);
      t = window.setTimeout(() => {
        const f = useDock.getState().layout.floats.find((x) => x.id === id);
        if (!f || useDrag.getState().drag) return;
        const r = D.resized(f.r, el.offsetWidth, el.offsetHeight);
        if (!r) return;
        const [vw, vh] = workSize();
        edit((l) => D.placeFloat(l, id, r, vw, vh));
      }, 250);
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
      window.clearTimeout(t);
    };
  }, [floating !== undefined, id]);
  // A floating panel being moved: over the whole page (fixed, in the page's coordinates), not clipped by the workspace,
  // so its title bar stays in sight over the top strip; faded once a drop would dock it.
  const moving = drag && floating ? drag : null;
  const wb = moving ? useDock.getState().work?.getBoundingClientRect() : undefined;
  const { style: place, cls, kept } = useWidget(id, widget);
  const r = moving ? { ...moving.r, x: moving.r.x + (wb?.left ?? 0), y: moving.r.y + (wb?.top ?? 0) } : floating;
  return (
    <section
      ref={ref}
      className={`panel ${floating ? 'floating' : ''} ${collapsed ? 'collapsed' : ''} ${drag && !floating ? 'dragging' : ''} ${moving ? 'moving' : ''} ${moving && moving.to !== 'float' ? 'docking' : ''} ${cls}`}
      data-panel={id}
      aria-label={title}
      style={r ? { left: r.x, top: r.y, width: r.w, height: r.h } : place}
      onPointerDown={floating ? () => (useWidgets.setState({ front: false }), edit((l) => D.raise(l, id))) : undefined}
    >
      <header
        className="panel-head"
        onPointerDown={(e) => ref.current && startDrag(e, id, ref.current, !!floating)}
        onPointerMove={moveDrag}
        onPointerUp={endDrag}
        onPointerCancel={stopDrag}
        onDoubleClick={(e) => !(e.target as HTMLElement).closest('button') && !floating && !widget && edit((l) => D.collapse(l, id, !collapsed))}
        title={
          floating
            ? 'Drag to move it; to dock it, hold it still over a side panel or the top strip for a moment (it fades: let go there)'
            : widget
              ? 'Drag to float it over the spectrum, or to another place among the icons or panels at either side'
              : 'Drag to move: to another place in a side panel, to the other side, or over the spectrum to float it'
        }
      >
        {!floating && !widget && (
          <button className="panel-btn" aria-expanded={!collapsed} aria-label={collapsed ? `Expand ${title}` : `Collapse ${title}`} onClick={() => edit((l) => D.collapse(l, id, !collapsed))}>
            {collapsed ? '▸' : '▾'}
          </button>
        )}
        <span className="panel-grip" aria-hidden="true" title={title} />
        <PanelIcon id={id} />
        <span className="panel-title">{title}</span>
          {id === 'skimmer' && <SkimMark />}
        {widget && (
          <button
            className={`panel-btn widget-pin ${kept ? 'on' : ''}`}
            aria-pressed={kept}
            aria-label={`Keep ${title} open`}
            title={kept ? 'Kept open. Click to have it close when the pointer leaves it' : 'Keep it open (as a click on its icon does)'}
            onClick={() => pinWidget(id, !kept)}
          >
            <Pin />
          </button>
        )}
        {pinSide && (
          // (shown on the side's first panel only: see DockSide)
          <button
            className={`panel-btn panel-pin ${pinned ? 'on' : ''}`}
            aria-pressed={pinned}
            aria-label={pinned ? `Unpin ${title}` : `Pin ${title}`}
            title={
              pinned
                ? 'Pinned: it stays at the top of this side as the panels below scroll (not while it’s taller than two-thirds of the side: it would hide the rest). Click to let it scroll with them.'
                : 'Pin it at the top of this side: the panels below scroll under it'
            }
            onClick={() => edit((l) => D.sidePinned(l, pinSide, !pinned))}
          >
            <Pin />
          </button>
        )}
        <button
          className="panel-btn"
          aria-label={floating ? `Dock ${title}` : `Float ${title}`}
          title={floating ? 'Dock it (back in a side panel)' : 'Float it over the spectrum'}
          onClick={() => {
            const [vw, vh] = workSize();
            if (floating) edit((l) => D.dock(l, id, l.sides.right.open || !l.sides.left.open ? 'right' : 'left', 99));
            else {
              const b = ref.current!.getBoundingClientRect();
              const wb = useDock.getState().work!.getBoundingClientRect();
              const def = D.PANELS.find((p) => p.id === id)?.home;
              const w = typeof def === 'object' ? def.w : Math.max(360, b.width);
              const h = typeof def === 'object' ? def.h : Math.min(Math.max(b.height, 160), vh - 40);
              // (a widget: where and as it is)
              if (widget) return edit((l) => D.float(l, id, { x: b.left - wb.left, y: b.top - wb.top, w: b.width, h: b.height }, vw, vh));
              edit((l) => D.float(l, id, { x: (vw - w) / 2, y: Math.max(20, b.top - wb.top), w, h }, vw, vh));
            }
          }}
        >
          {floating ? '⇲' : '⧉'}
        </button>
        {windows.available() && (
          <button
            className="panel-btn"
            aria-label={`Pop out ${title}`}
            title="Into a window of its own (closing it puts the panel back here)"
            onClick={() => popOutAsked(id, ref.current!.getBoundingClientRect())}
          >
            ↗
          </button>
        )}
        <button
          className="panel-btn"
          aria-label={`Close ${title}`}
          title={widget ? 'Close (its icon opens it again)' : 'Close (the Panels menu brings it back)'}
          onClick={() => (widget ? closeWidget(id) : edit((l) => D.show(l, id, false)))}
        >
          ✕
        </button>
      </header>
      <div className="panel-body" ref={body} />
      {widget && <SizeGrip id={id} side={widget} />}
    </section>
  );
}

const Pin = () => (
  <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
    <path d="M10.5 1.5 14.5 5.5 12.6 6.2 9.8 9 10 12.2 8.9 13.3 6.1 10.5 2.5 14.1 1.9 13.5 5.5 9.9 2.7 7.1 3.8 6 7 6.2 9.8 3.4Z" fill="currentColor" />
  </svg>
);

/** A panel on a side that's widgets: shut (in the page still, as on a folded side), or open: kept so, or pointed at. */
function useWidget(id: string, side: 'left' | 'right' | undefined): { style?: CSSProperties; cls: string; kept: boolean } {
  const kept = useDock((s) => !!side && s.layout.widgets.open.includes(id));
  const pointed = usePeek() === id && !!side;
  const w = useDock((s) => (side ? s.layout.sides[side].w : 0));
  const size = useDock((s) => (side ? s.layout.widgets.sizes[id] : undefined));
  const at = useWidgets((s) => (side ? s.at[id] : undefined));
  const z = useWidgets((s) => (!side ? 0 : s.front && s.stack[s.stack.length - 1] === id ? 21 : 8 + Math.min(11, Math.max(0, s.stack.indexOf(id) - s.stack.length + 12))));
  if (!side) return { cls: '', kept };
  if (!kept && !pointed) return { cls: 'widget shut', kept };
  const s = widgetSize(D.PANELS.find((p) => p.id === id)?.home, w, size);
  return {
    cls: `widget ${kept ? '' : 'pointed'}`,
    kept,
    // (measured at this size, then put in its place, before it's painted: WidgetPlaces)
    style: { width: `min(${s.w}px, 100% - 88px)`, ...(s.h !== null ? { height: `min(${s.h}px, 100% - 8px)` } : {}), zIndex: z, ...(at ? { left: at.x, top: at.y } : { left: 0, top: 0, visibility: 'hidden' }) },
  };
}

/** A folded side panel's rail: what expands it again (a click), its panels' names (the pointer on one scrolls the
 * panels shown over the view to it), and TX while transmitting (its meters may be folded away). */
function Rail({ side, ids, onExpand, onName }: { side: 'left' | 'right'; ids: string[]; onExpand: () => void; onName: (id: string) => void }) {
  const keyed = useTxNow((x) => !!x.st?.keyed);
  const key = side === 'left' ? '{' : '}';
  return (
    <div
      className="dock-rail"
      role="button"
      tabIndex={0}
      aria-label={`Expand the ${side} side panel`}
      title={`The ${side} side panel, folded: the pointer on it shows its panels over the view; a click (or ${key}) expands it`}
      onClick={onExpand}
      onKeyDown={(e) => e.key === 'Enter' && !e.repeat && (e.preventDefault(), onExpand())}
    >
      <span className="dock-rail-chev" aria-hidden>
        {side === 'left' ? '»' : '«'}
      </span>
      {keyed && <span className="dock-rail-tx">TX</span>}
      <span className="dock-rail-names">
        {ids.map((id) => (
          <span key={id} onPointerEnter={() => onName(id)}>
            {D.title(id)}
          </span>
        ))}
      </span>
    </div>
  );
}

/** How long the pointer may be off a folded side's panels before they go (ms). */
const PEEK_LINGER_MS = 350;

/** One side panel: its panels top to bottom, and its edge to drag for width. Folded (left, right): a rail at the
 * edge, its panels shown over the view while the pointer is on the rail or them (still working: they're the same
 * panels), gone a moment after it leaves (not while a list or a field in them has the keyboard); a click on the rail
 * expands it. */
export function DockSide({ side }: { side: D.Side }) {
  const s = useDock((x) => x.layout.sides[side]);
  const [peek, setPeek] = useState(false);
  const inside = useRef(false);
  const linger = useRef(0);
  const hidden = useDock((x) => x.layout.hidden);
  const wins = useDock((x) => x.layout.windows);
  const dragTo = useDrag((x) => (x.drag?.moved && x.drag.to !== 'float' && x.drag.to.side === side ? x.drag.to.index : null));
  const dragId = useDrag((x) => x.drag?.id);
  const [w, setW] = useState<number | null>(null);
  const resize = useRef<{ x: number; w: number } | null>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const top = side === 'top';
  const widgets = side !== 'top' && s.style === 'widgets' ? side : undefined;
  // The first panel showing (a panel with nothing to show hides itself) is marked: it carries the pin, and sticks
  // at the top while pinned, unless it's taller than two-thirds of the side (it would hide the rest).
  useLayoutEffect(() => {
    const el = scroll.current;
    if (!el || top || widgets) return;
    let raf = 0;
    const mark = () => {
      raf = 0;
      const panels = [...el.querySelectorAll<HTMLElement>(':scope > .panel')];
      const first = panels.find((p) => p.getClientRects().length > 0) ?? null;
      for (const p of panels) {
        p.toggleAttribute('data-first', p === first);
        p.toggleAttribute('data-tall', p === first && p.offsetHeight > (el.clientHeight * 2) / 3);
      }
    };
    const soon = () => (raf ||= requestAnimationFrame(mark));
    const ro = new ResizeObserver(soon);
    const watch = () => {
      ro.disconnect();
      ro.observe(el);
      el.querySelectorAll(':scope > .panel').forEach((p) => ro.observe(p));
      soon();
    };
    const mo = new MutationObserver(watch);
    mo.observe(el, { childList: true });
    watch();
    return () => {
      ro.disconnect();
      mo.disconnect();
      cancelAnimationFrame(raf);
    };
  }, [top, s.open, widgets]);
  // (a folded side's panels: gone once the pointer has left them, unless a list or a field there has the keyboard; then
  // when it loses it)
  const settle = () => {
    window.clearTimeout(linger.current);
    linger.current = window.setTimeout(() => {
      const a = document.activeElement;
      const held = !!a && !!scroll.current?.contains(a) && (a.tagName === 'SELECT' || typingIn(a));
      if (!inside.current && !held) setPeek(false);
    }, PEEK_LINGER_MS);
  };
  useEffect(() => () => window.clearTimeout(linger.current), []);
  const rail = side !== 'top' && s.folded && !widgets;
  useEffect(() => {
    if (!rail) setPeek(false);
  }, [rail]);
  // (the browser's own events, not React's: the panels' contents are portals from elsewhere in the tree, so React
  // would have the pointer leave the side, and a key or a blur in them not reach it, as soon as it's on them)
  const aside = useRef<HTMLElement>(null);
  useEffect(() => {
    const el = aside.current;
    if (!rail || !el) return;
    const enter = () => {
      inside.current = true;
      window.clearTimeout(linger.current);
      setPeek(true);
    };
    const leave = () => {
      inside.current = false;
      settle();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      inside.current = false;
      setPeek(false);
    };
    el.addEventListener('pointerenter', enter);
    el.addEventListener('pointerleave', leave);
    el.addEventListener('focusout', settle);
    el.addEventListener('keydown', key);
    return () => {
      el.removeEventListener('pointerenter', enter);
      el.removeEventListener('pointerleave', leave);
      el.removeEventListener('focusout', settle);
      el.removeEventListener('keydown', key);
    };
  }, [rail]);
  // A panel named on the rail: brought into view (below the pinned panel stuck at the top, when there is one), once the
  // panels are showing, and lit for a moment.
  const reveal = (id: string) => {
    setPeek(true);
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        const el = scroll.current;
        const p = el?.querySelector<HTMLElement>(`:scope > .panel[data-panel="${id}"]`);
        if (!el || !p) return;
        const first = el.querySelector<HTMLElement>(':scope > .panel[data-first]');
        const stuck = s.pinned && first && first !== p && !first.hasAttribute('data-tall') ? first.offsetHeight : 0;
        el.scrollTop += D.revealBy(el.getBoundingClientRect(), p.getBoundingClientRect(), stuck);
        p.classList.remove('dock-lit');
        void p.offsetWidth;
        p.classList.add('dock-lit');
      }),
    );
  };
  // (the rail names the panels with something in them: an empty one hides itself, as it does on the side)
  const [filled, setFilled] = useState<string[]>([]);
  useEffect(() => {
    const el = scroll.current;
    if ((!rail && !widgets) || !el) return;
    const read = () => {
      const ids = [...el.querySelectorAll<HTMLElement>(':scope > .panel')].filter((p) => p.querySelector(':scope > .panel-body')?.hasChildNodes()).map((p) => p.dataset.panel ?? '');
      setFilled((was) => (was.length === ids.length && was.every((x, i) => x === ids[i]) ? was : ids));
    };
    const mo = new MutationObserver(() => {
      watch();
      read();
    });
    const watch = () => {
      mo.disconnect();
      mo.observe(el, { childList: true });
      el.querySelectorAll(':scope > .panel > .panel-body').forEach((b) => mo.observe(b, { childList: true }));
    };
    watch();
    read();
    return () => mo.disconnect();
  }, [rail, widgets, s.open]);
  if (!s.open) return null;
  const shown = s.panels.filter((p) => !hidden.includes(p) && !wins[p]?.out);
  // The drop line goes before the panel at that index (among all the side's panels, less the one dragged).
  const all = s.panels.filter((p) => p !== dragId);
  const lineBefore = dragTo !== null ? (all[dragTo] ?? null) : undefined;
  return (
    <aside
      ref={aside}
      className={`dock-side ${widgets ? 'widgets' : ''} ${rail ? 'folded' : ''} ${rail && peek ? 'peek' : ''}`}
      data-side={side}
      style={top || rail || widgets ? undefined : { width: w ?? s.w }}
      aria-label={top ? 'Top strip' : `${side === 'left' ? 'Left' : 'Right'} side panel`}
    >
      {rail && (
        <Rail
          side={side}
          ids={shown.filter((id) => filled.includes(id))}
          onExpand={() => {
            setPeek(false);
            edit((l) => D.sideFolded(l, side, false));
          }}
          onName={reveal}
        />
      )}
      {widgets && (
        <WidgetRail
          side={widgets}
          ids={shown.filter((id) => filled.includes(id))}
          line={lineBefore === undefined ? undefined : (all.slice(dragTo ?? 0).find((id) => shown.includes(id) && filled.includes(id)) ?? null)}
          drag={{ start: startIcon, move: moveDrag, end: endDrag, cancel: stopDrag }}
        />
      )}
      <div className="dock-scroll" ref={scroll} data-pinned={!top && !widgets && s.pinned ? '' : undefined} style={rail ? { width: s.w } : undefined}>
        {shown.map((id) => (
          <PanelSlot key={id} id={id} line={!widgets && lineBefore === id} widget={widgets} />
        ))}
        {!widgets && lineBefore === null && <div className="dock-line" />}
        {!widgets && shown.length === 0 && <div className="dock-empty">Drag panels here</div>}
      </div>
      {!top && !rail && !widgets && (
        <button
          className="dock-fold"
          aria-label={`Fold the ${side} side panel`}
          title={`Fold this side panel to a rail at the edge (${side === 'left' ? '{' : '}'}): the pointer on the rail shows it over the view, a click expands it`}
          onClick={() => edit((l) => D.sideFolded(l, side, true))}
        >
          {side === 'left' ? '«' : '»'}
        </button>
      )}
      {!top && !rail && !widgets && (
      <div
        className="dock-edge"
        role="separator"
        aria-orientation="vertical"
        aria-label={`${side} side panel width`}
        aria-valuenow={s.w}
        aria-valuemin={D.SIDE_MIN}
        aria-valuemax={D.SIDE_MAX}
        tabIndex={0}
        onKeyDown={(e) => {
          const d = e.key === 'ArrowLeft' ? -20 : e.key === 'ArrowRight' ? 20 : 0;
          if (d) edit((l) => D.sideWidth(l, side, s.w + (side === 'left' ? d : -d)));
        }}
        onPointerDown={(e) => {
          (e.target as HTMLElement).setPointerCapture(e.pointerId);
          resize.current = { x: e.clientX, w: s.w };
        }}
        onPointerMove={(e) => {
          const r = resize.current;
          if (!r) return;
          const d = e.clientX - r.x;
          setW(Math.max(D.SIDE_MIN, Math.min(D.SIDE_MAX, r.w + (side === 'left' ? d : -d))));
        }}
        onPointerUp={() => {
          if (resize.current && w !== null) edit((l) => D.sideWidth(l, side, w));
          resize.current = null;
          setW(null);
        }}
      />
      )}
    </aside>
  );
}

function PanelSlot({ id, line, widget }: { id: string; line: boolean; widget?: 'left' | 'right' }) {
  return (
    <>
      {line && <div className="dock-line" />}
      <Panel id={id} widget={widget} />
    </>
  );
}

/** The floating panels, and the ghost of one being dragged out of a side panel. */
export function FloatLayer() {
  const floats = useDock((s) => s.layout.floats);
  const hidden = useDock((s) => s.layout.hidden);
  const wins = useDock((s) => s.layout.windows);
  const drag = useDrag((s) => s.drag);
  // The window resized: floats kept on screen.
  useLayoutEffect(() => {
    const on = () => {
      const [vw, vh] = workSize();
      const l = useDock.getState().layout;
      const fixed = l.floats.reduce((a, f) => D.placeFloat(a, f.id, f.r, vw, vh), l);
      if (JSON.stringify(fixed.floats) !== JSON.stringify(l.floats)) edit(() => fixed);
    };
    on();
    window.addEventListener('resize', on);
    return () => window.removeEventListener('resize', on);
  }, []);
  return (
    <>
      <WidgetPlaces />
      {floats
        .filter((f) => !hidden.includes(f.id) && !wins[f.id]?.out)
        .map((f) => (
          <Panel key={f.id} id={f.id} floating={f.r} />
        ))}
      {drag?.moved && !drag.floating && drag.to === 'float' && (
        <div className="dock-ghost" style={{ left: drag.r.x, top: drag.r.y, width: drag.r.w, height: drag.r.h }}>
          {D.title(drag.id)}
        </div>
      )}
    </>
  );
}

/** The workspace: registers itself for the floats' coordinates. */
export function Workspace({ children, docked }: { children: ReactNode; docked: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    useDock.setState({ work: ref.current, docked });
    // (a phone's layout, the main window made that narrow: everything is in its sheet)
    if (!docked) dockPanels();
  }, [docked]);
  return (
    <div className="work" ref={ref}>
      {children}
    </div>
  );
}

/** The top bar's Panels menu: each panel shown or not, the side panels, and the layout reset. */
export function PanelsMenu() {
  const [open, setOpen] = useState(false);
  const layout = useDock((s) => s.layout);
  const docked = useDock((s) => s.docked);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const off = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false);
    window.addEventListener('pointerdown', off);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', off);
      window.removeEventListener('keydown', esc);
    };
  }, [open]);
  if (!docked) return null;
  return (
    <div className="monitors panels-menu" ref={ref}>
      <button className="btn" aria-haspopup="menu" aria-expanded={open} title="Panels: show, hide, side panels, reset the layout" onClick={() => setOpen(!open)}>
        Panels
      </button>
      {open && (
        <div className="monitors-menu" role="menu">
          {D.SIDES.map((s) => (
            <label key={s} className="panels-row" role="menuitemcheckbox" aria-checked={layout.sides[s].open}>
              <input type="checkbox" checked={layout.sides[s].open} onChange={(e) => edit((l) => D.sideOpen(l, s, e.target.checked))} />
              {s === 'top' ? 'Top strip' : s === 'left' ? 'Left side' : 'Right side'}
              {s !== 'top' && (
                <span className="seg panels-style" role="group" aria-label={`The ${s} side as`}>
                  {(['panels', 'widgets'] as const).map((v) => (
                    <button
                      key={v}
                      className={layout.sides[s].style === v ? 'on' : ''}
                      aria-pressed={layout.sides[s].style === v}
                      title={
                        v === 'panels'
                          ? 'Its panels stacked beside the spectrum'
                          : 'A slim rail of icons, the spectrum having the room: rest the pointer on one to see its panel over the spectrum, click it to keep the panel open, click again to close it'
                      }
                      onClick={() => edit((l) => D.sideStyle(l, s, v))}
                    >
                      {v === 'panels' ? 'Panels' : 'Widgets'}
                    </button>
                  ))}
                </span>
              )}
            </label>
          ))}
          {(layout.sides.left.style === 'widgets' || layout.sides.right.style === 'widgets') && (
            <label className="panels-row" role="menuitemcheckbox" aria-checked={layout.widgets.hover} title="Off: only a click on its icon opens a widget">
              <input type="checkbox" checked={layout.widgets.hover} onChange={(e) => edit((l) => D.widgetHover(l, e.target.checked))} />
              Widgets open when pointed at
            </label>
          )}
          <label className="panels-row" role="menuitemcheckbox" aria-checked={layout.bottom} title="The bar along the bottom: the levels, RF gain, CAT, TCI, KISS and HPSDR, Devices, recordings, the links and the session">
            <input type="checkbox" checked={layout.bottom} onChange={(e) => edit((l) => D.bottomShown(l, e.target.checked))} />
            Bottom strip
          </label>
          <label className="panels-row" role="menuitemcheckbox" aria-checked={layout.overview.on}>
            <input type="checkbox" checked={layout.overview.on} onChange={(e) => edit((l) => D.overviewSet(l, { on: e.target.checked }))} />
            Full-band overview
          </label>
          <div className="panels-sep" />
          {D.PANELS.map((p) => {
            const w = D.whereIs(layout, p.id);
            const on = D.visible(layout, p.id);
            const out = D.inWindow(layout, p.id);
            return (
              <label key={p.id} className="panels-row" role="menuitemcheckbox" aria-checked={on}>
                <input type="checkbox" checked={on} onChange={(e) => (e.target.checked || dockPanel(p.id), edit((l) => D.show(l, p.id, e.target.checked)))} />
                <PanelIcon id={p.id} />
                {p.title}
                <span className="st-l">{out ? 'window' : w && 'float' in w ? 'floating' : w ? w.side : ''}</span>
                {windows.available() && (
                  <button
                    className={`panel-btn ${out ? 'on' : ''}`}
                    aria-label={out ? `Bring ${p.title}’s window forward` : `Pop out ${p.title}`}
                    title={out ? 'In a window of its own: bring it forward' : 'Into a window of its own (closing it puts the panel back)'}
                    onClick={() => popOutAsked(p.id)}
                  >
                    ↗
                  </button>
                )}
              </label>
            );
          })}
          <div className="panels-sep" />
          <button
            role="menuitem"
            className="btn"
            onClick={() => {
              const [vw, vh] = workSize();
              dockPanels();
              edit(() => D.defaults(vw, vh));
              setOpen(false);
            }}
          >
            Reset layout
          </button>
        </div>
      )}
    </div>
  );
}
