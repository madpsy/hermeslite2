// The desktop layout: the spectrum in the middle; a strip across the top (the controls used on every over, side by
// side), a side panel either side (stacks of panels), and panels floated over the spectrum. Each panel is docked in
// one of the three (in an order) or floats (at a rectangle); any may be hidden, and a docked one collapsed to its
// title. A panel may also be in a window of its own (engine/windows.ts): its place here is kept as it was, and it
// comes back to it when the window closes. The left and right sides may each be widgets instead: a rail of its panels'
// icons, each opening its panel over the spectrum (engine/widgets.ts). Kept with the session.

import { cleanSize, type WidgetSize } from './widgets';
import { cleanWin, type WinGeom } from './panes';

export type Side = 'top' | 'left' | 'right';
export const SIDES: Side[] = ['top', 'left', 'right'];
export type SideStyle = 'panels' | 'widgets';

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface DockLayout {
  /** pinned: the side's first panel stays at its top as the rest scrolls (the default). folded: a side panel (left,
   *  right) down to a rail at the edge, its panels shown over the view while the pointer is on it. style: a side
   *  panel (left, right) as panels, or as widgets (then folded says nothing). */
  sides: Record<Side, { w: number; open: boolean; panels: string[]; pinned: boolean; folded: boolean; style: SideStyle }>;
  /** Floating panels, front last. */
  floats: { id: string; r: Rect }[];
  hidden: string[];
  collapsed: string[];
  /** The panels that are, or have been, in windows of their own: in one now, where it is or was, and whether the panel
   * was hidden when it went (it's hidden again when the window closes). */
  windows: Record<string, { out: boolean; at?: WinGeom; hid?: true }>;
  /** The widgets open (in the order they were opened; a side's kept while it's panels), the sizes they were dragged to,
   * those last put away a side at a time, and whether the pointer resting on an icon opens its panel. */
  widgets: { open: string[]; sizes: Record<string, WidgetSize>; away: string[]; hover: boolean };
  /** The overview over the panes: shown, its height (px), its view, and its display (a pane's, kept as given). */
  overview: Overview;
  /** The bottom strip (the status bar) shown. */
  bottom: boolean;
}

export interface Overview {
  /** 2: kept since it started at 0–30 MHz (a view of 0–38.4 kept before then is taken as the old start). */
  v?: 2;
  on: boolean;
  h: number;
  center: number;
  span: number;
  display?: unknown;
}

export const OVERVIEW_H = { min: 60, max: 600, start: 130 };
const FULL = { center: 19.2e6, span: 38.4e6 };
/** The overview's view to start with: HF, 0–30 MHz (the radio goes to 38.4). */
export const OVERVIEW_VIEW = { center: 15e6, span: 30e6 };

export function overviewSet(l: DockLayout, o: Partial<Overview>): DockLayout {
  const v = { ...l.overview, ...o };
  return { ...l, overview: cleanOverview(v) };
}

function cleanOverview(v: unknown): Overview {
  const x = (v && typeof v === 'object' ? v : {}) as Partial<Overview>;
  const h = Number(x.h);
  const center = Number(x.center);
  const span = Number(x.span);
  let view = Number.isFinite(center) && Number.isFinite(span) && span > 0 && span <= FULL.span ? { center, span } : OVERVIEW_VIEW;
  // (kept before it started at 0–30 MHz: its old start, the whole of 0–38.4, is the new one; once)
  if (x.v !== 2 && view.center === FULL.center && view.span === FULL.span) view = OVERVIEW_VIEW;
  return {
    v: 2,
    on: typeof x.on === 'boolean' ? x.on : true,
    h: Number.isFinite(h) ? Math.round(Math.max(OVERVIEW_H.min, Math.min(OVERVIEW_H.max, h))) : OVERVIEW_H.start,
    ...view,
    ...(x.display !== undefined ? { display: x.display } : {}),
  };
}

export interface PanelDef {
  id: string;
  title: string;
  /** Where it starts: a side, or floating (at this size, placed near the middle). */
  home: Side | { w: number; h: number };
  /** Hidden until asked for (its button, or the Panels menu). */
  startHidden?: boolean;
}

/** Every panel there is, in their default order: across the top, what every over uses (the dial, the mode); left,
 * the receiver's processing; right, the key, the drive and the TX profile with the transmitter's meters and
 * settings. */
export const PANELS: PanelDef[] = [
  { id: 'vfo', title: 'VFO', home: 'top' },
  { id: 'mode', title: 'Mode', home: 'top' },
  { id: 'meter', title: 'Meter', home: 'left' },
  { id: 'rxdsp', title: 'Receiver DSP', home: 'left' },
  { id: 'rxaudio', title: 'Receive audio', home: 'left' },
  { id: 'tuning', title: 'Tuning', home: 'left' },
  { id: 'bookmarks', title: 'Bookmarks', home: 'left' },
  { id: 'rxfilter', title: 'RX filters', home: 'left' },
  { id: 'skimmer', title: 'Skimmer', home: 'left' },
  // (what the radio's signal scan hears: voice in what its DDCs cover)
  { id: 'voicescan', title: 'Voice scan', home: 'left' },
  // (the radio's last hour of the full band, a row a second; large in a dialog or floating)
  { id: 'spectrogram', title: 'Spectrogram', home: 'left' },
  { id: 'prop', title: 'Propagation', home: 'left' },
  { id: 'dxped', title: 'DXpeditions', home: 'left' },
  // (what the logbook still needs, with somebody on the air now to fill it)
  { id: 'needed', title: 'Needed', home: 'left' },
  { id: 'rxtone', title: 'Receive EQ and AGC', home: 'left', startHidden: true },
  { id: 'key', title: 'Keying', home: 'right' },
  { id: 'drive', title: 'Drive', home: 'right' },
  { id: 'profile', title: 'TX profile', home: 'right' },
  { id: 'txmeters', title: 'TX meters', home: 'right' },
  { id: 'txspec', title: 'TX audio spectrum', home: 'right' },
  { id: 'txstatus', title: 'TX status', home: 'right' },
  // (the id from when an ACOM was the only amplifier with a link: kept, so saved layouts keep its place)
  { id: 'acom', title: 'Amplifier', home: 'right' },
  { id: 'txlog', title: 'TX summary', home: 'right' },
  { id: 'cw', title: 'CW', home: 'right' },
  { id: 'txfreq', title: 'TX frequency', home: 'right' },
  { id: 'txopts', title: 'TX options', home: 'right' },
  { id: 'vox', title: 'VOX', home: 'right', startHidden: true },
  { id: 'vk', title: 'Voice keyer', home: 'right', startHidden: true },
  { id: 'txaudio', title: 'Transmit audio', home: { w: 980, h: 720 }, startHidden: true },
  { id: 'ps', title: 'PureSignal', home: { w: 640, h: 460 }, startHidden: true },
  // (opened when a receiver is switched into RADE)
  { id: 'rade', title: 'RADE', home: { w: 620, h: 460 }, startHidden: true },
  { id: 'rotator', title: 'Rotator', home: { w: 1000, h: 660 }, startHidden: true },
  // (which bands are open, when and to where; the beacons)
  { id: 'openings', title: 'Openings', home: { w: 900, h: 760 }, startHidden: true },
  // (a receiver's diversity: two radios on one clock; narrow in a side, more of it with room)
  { id: 'diversity', title: 'Diversity', home: { w: 1040, h: 780 }, startHidden: true },
  // (receivers on KiwiSDR (Offload) boxes: found, saved, checked by address)
  { id: 'kiwi', title: 'KiwiSDR (Offload)', home: { w: 820, h: 720 }, startHidden: true },
  // (SDRs on the server's USB: listed, checked, named, calibrated and set)
  { id: 'usb', title: 'USB SDRs', home: { w: 780, h: 680 }, startHidden: true },
];

export const SIDE_MIN = 240;
export const SIDE_MAX = 720;
export const FLOAT_MIN = { w: 220, h: 80 };
const KEY = 'hl2trx.dock';

export function title(id: string): string {
  return PANELS.find((p) => p.id === id)?.title ?? id;
}

/** The layout a new browser starts with (the floats placed in a `vw`×`vh` window). */
export function defaults(vw = 1600, vh = 1000): DockLayout {
  const l: DockLayout = {
    sides: {
      top: { w: SIDE_MIN, open: true, panels: [], pinned: true, folded: false, style: 'panels' },
      left: { w: 340, open: true, panels: [], pinned: true, folded: false, style: 'panels' },
      right: { w: 360, open: true, panels: [], pinned: true, folded: false, style: 'panels' },
    },
    floats: [],
    hidden: [],
    collapsed: [],
    windows: {},
    widgets: { open: [], sizes: {}, away: [], hover: true },
    overview: cleanOverview(undefined),
    bottom: true,
  };
  for (const p of PANELS) {
    if (typeof p.home === 'string') l.sides[p.home].panels.push(p.id);
    else l.floats.push({ id: p.id, r: clampRect({ x: (vw - p.home.w) / 2, y: Math.max(60, (vh - p.home.h) / 3), w: p.home.w, h: p.home.h }, vw, vh) });
    if (p.startHidden) l.hidden.push(p.id);
  }
  return l;
}

/** Where a panel is now. */
export function whereIs(l: DockLayout, id: string): { side: Side; index: number } | { float: Rect } | null {
  for (const s of SIDES) {
    const i = l.sides[s].panels.indexOf(id);
    if (i >= 0) return { side: s, index: i };
  }
  const f = l.floats.find((x) => x.id === id);
  return f ? { float: f.r } : null;
}

function without(l: DockLayout, id: string): DockLayout {
  return {
    ...l,
    sides: {
      top: { ...l.sides.top, panels: l.sides.top.panels.filter((x) => x !== id) },
      left: { ...l.sides.left, panels: l.sides.left.panels.filter((x) => x !== id) },
      right: { ...l.sides.right, panels: l.sides.right.panels.filter((x) => x !== id) },
    },
    floats: l.floats.filter((x) => x.id !== id),
    widgets: { ...l.widgets, open: l.widgets.open.filter((x) => x !== id) },
  };
}

/** Docked on `side` at `index` (clamped; its own old place doesn't count), shown and that side open (unfolded). */
export function dock(l: DockLayout, id: string, side: Side, index: number): DockLayout {
  const was = whereIs(l, id);
  // (moving down within the same side: the gap it leaves moves the index up one)
  const at = was && 'side' in was && was.side === side && was.index < index ? index - 1 : index;
  const m = without(l, id);
  const panels = [...m.sides[side].panels];
  panels.splice(Math.max(0, Math.min(panels.length, at)), 0, id);
  // (an open widget is open where it goes: on another rail, or as a panel)
  const up = widgetOpen(l, id);
  const widgets = up && m.sides[side].style === 'widgets' ? { ...l.widgets } : m.widgets;
  const collapsed = up ? m.collapsed.filter((x) => x !== id) : m.collapsed;
  return { ...show(m, id, true), widgets, collapsed, sides: { ...m.sides, [side]: { ...m.sides[side], panels, open: true, folded: false } } };
}

/** Floated at `r` (in front), shown. */
export function float(l: DockLayout, id: string, r: Rect, vw: number, vh: number): DockLayout {
  const m = without(l, id);
  return show({ ...m, floats: [...m.floats, { id, r: clampRect(r, vw, vh) }], collapsed: m.collapsed.filter((x) => x !== id) }, id, true);
}

/** A floating panel moved or resized. */
export function placeFloat(l: DockLayout, id: string, r: Rect, vw: number, vh: number): DockLayout {
  return { ...l, floats: l.floats.map((f) => (f.id === id ? { id, r: clampRect(r, vw, vh) } : f)) };
}

/** A floating panel measured on the page (its corner dragged): its new rectangle, or null when there's nothing to
 * keep: no change, or no size at all, as a panel has while it isn't showing (its contents go with the radio, and an
 * empty one is hidden: kept, that came back as the smallest there is). */
export function resized(r: Rect, w: number, h: number): Rect | null {
  if (!(w > 0 && h > 0)) return null;
  return Math.abs(w - r.w) > 2 || Math.abs(h - r.h) > 2 ? { ...r, w, h } : null;
}

/** A floating panel to the front. */
export function raise(l: DockLayout, id: string): DockLayout {
  const f = l.floats.find((x) => x.id === id);
  if (!f || l.floats[l.floats.length - 1]?.id === id) return l;
  return { ...l, floats: [...l.floats.filter((x) => x.id !== id), f] };
}

/** Shown (on a side that's widgets: opened too, from its icon), or hidden (its icon too). */
export function show(l: DockLayout, id: string, on: boolean): DockLayout {
  const hidden = l.hidden.filter((x) => x !== id);
  if (!on) hidden.push(id);
  let out = { ...l, hidden };
  // (a float shrunk to a sliver, under half its home size either way, shows at its home size again: its graphs
  // would be out of sight)
  const home = PANELS.find((p) => p.id === id)?.home;
  if (on && home && typeof home === 'object') {
    out = {
      ...out,
      floats: out.floats.map((f) => (f.id === id && (f.r.w < home.w / 2 || f.r.h < home.h / 2) ? { ...f, r: { ...f.r, w: home.w, h: home.h } } : f)),
    };
  }
  // (shown in a closed or folded side panel: the side opens)
  const w = whereIs(out, id);
  if (!on || (w && 'side' in w && out.sides[w.side].style === 'widgets' && !inWindow(out, id))) out = openWidget(out, id, on);
  if (on && w && 'side' in w && !inWindow(out, id) && (!out.sides[w.side].open || out.sides[w.side].folded))
    out = { ...out, sides: { ...out.sides, [w.side]: { ...out.sides[w.side], open: true, folded: false } } };
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// Widgets

/** The side whose rail has a panel's icon (not while it's in a window of its own, or hidden), or null. */
export function railOf(l: DockLayout, id: string): 'left' | 'right' | null {
  if (l.hidden.includes(id) || inWindow(l, id)) return null;
  for (const s of ['left', 'right'] as const) if (l.sides[s].open && l.sides[s].style === 'widgets' && l.sides[s].panels.includes(id)) return s;
  return null;
}

/** An open widget now. */
export function widgetOpen(l: DockLayout, id: string): boolean {
  return railOf(l, id) !== null && l.widgets.open.includes(id);
}

/** On the screen to stay: shown, and if its side is widgets, open. */
export function up(l: DockLayout, id: string): boolean {
  return visible(l, id) && (railOf(l, id) === null || l.widgets.open.includes(id));
}

/** A widget opened (last, so in front) or closed; its icon stays. */
export function openWidget(l: DockLayout, id: string, on: boolean): DockLayout {
  if (l.widgets.open.includes(id) === on) return l;
  const open = l.widgets.open.filter((x) => x !== id);
  return { ...l, widgets: { ...l.widgets, open: on ? [...open, id] : open } };
}

/** The size a widget was dragged to (null: automatic again). */
export function sizeWidget(l: DockLayout, id: string, size: WidgetSize | null): DockLayout {
  const { [id]: _, ...sizes } = l.widgets.sizes;
  const s = cleanSize(size);
  return { ...l, widgets: { ...l.widgets, sizes: s ? { ...sizes, [id]: s } : sizes } };
}

export function widgetHover(l: DockLayout, hover: boolean): DockLayout {
  return { ...l, widgets: { ...l.widgets, hover } };
}

/** A side panel (left, right) as panels or as widgets, open. Its panels, their order and what's collapsed are as they
 * were on the way back. */
export function sideStyle(l: DockLayout, side: Side, style: SideStyle): DockLayout {
  if (side === 'top') return l;
  return { ...l, sides: { ...l.sides, [side]: { ...l.sides[side], style, open: true, folded: false } } };
}

/** A side out of the way: folded, or (widgets) none of its panels open. */
export function sideAway(l: DockLayout, side: 'left' | 'right'): boolean {
  const s = l.sides[side];
  if (!s.open) return false;
  return s.style === 'widgets' ? !s.panels.some((id) => widgetOpen(l, id)) : s.folded;
}

/** A side put out of the way, or back: folded and expanded; or its open widgets closed, and those opened again. */
export function putAway(l: DockLayout, side: 'left' | 'right', away: boolean): DockLayout {
  const s = l.sides[side];
  if (s.style !== 'widgets') return sideFolded(l, side, away);
  const mine = (id: string) => s.panels.includes(id);
  const { open, away: was } = l.widgets;
  if (away) {
    if (!open.some(mine)) return l;
    return { ...l, widgets: { ...l.widgets, open: open.filter((id) => !mine(id)), away: [...was.filter((id) => !mine(id)), ...open.filter(mine)] } };
  }
  const back = was.filter((id) => mine(id) && !open.includes(id) && !l.hidden.includes(id));
  return { ...sideOpen(l, side, true), widgets: { ...l.widgets, open: [...open, ...back], away: was.filter((id) => !mine(id)) } };
}

/** Into a window of its own, or back as it was (hidden, if it was hidden); where the window is, if that changed. */
export function setWindow(l: DockLayout, id: string, out: boolean, at?: WinGeom): DockLayout {
  const was = l.windows[id];
  const g = at ?? was?.at;
  const hid = was?.out ? !!was.hid : l.hidden.includes(id);
  const hidden = l.hidden.filter((x) => x !== id);
  if (!out && hid) hidden.push(id);
  return { ...l, hidden, windows: { ...l.windows, [id]: { out, ...(g ? { at: g } : {}), ...(out && hid ? { hid: true as const } : {}) } } };
}

/** In a window of its own now. */
export function inWindow(l: DockLayout, id: string): boolean {
  return !!l.windows[id]?.out;
}

export function visible(l: DockLayout, id: string): boolean {
  return !l.hidden.includes(id);
}

export function collapse(l: DockLayout, id: string, on: boolean): DockLayout {
  const c = l.collapsed.filter((x) => x !== id);
  if (on) c.push(id);
  return { ...l, collapsed: c };
}

export function sideWidth(l: DockLayout, side: Side, w: number): DockLayout {
  return { ...l, sides: { ...l.sides, [side]: { ...l.sides[side], w: Math.round(Math.max(SIDE_MIN, Math.min(SIDE_MAX, w))) } } };
}

/** A side's first panel pinned at its top (or scrolling with the rest). */
export function sidePinned(l: DockLayout, side: Side, pinned: boolean): DockLayout {
  return { ...l, sides: { ...l.sides, [side]: { ...l.sides[side], pinned } } };
}

export function bottomShown(l: DockLayout, bottom: boolean): DockLayout {
  return { ...l, bottom };
}

/** A side panel (left, right) folded to a rail at its edge, or expanded again (open, if it was closed). */
export function sideFolded(l: DockLayout, side: Side, folded: boolean): DockLayout {
  if (side === 'top') return l;
  return { ...l, sides: { ...l.sides, [side]: { ...l.sides[side], folded, open: l.sides[side].open || !folded } } };
}

export function sideOpen(l: DockLayout, side: Side, open: boolean): DockLayout {
  return { ...l, sides: { ...l.sides, [side]: { ...l.sides[side], open } } };
}

/** A rectangle kept usable in a `vw`×`vh` window: at least its minimum size, no bigger than the window, and its
 * title bar on screen (it can always be dragged back). A window with no size (a page loaded in a tab behind has
 * none yet) says nothing of where it fits: left as it is. */
export function clampRect(r: Rect, vw: number, vh: number): Rect {
  if (vw < FLOAT_MIN.w || vh < FLOAT_MIN.h) vw = vh = Infinity;
  const w = Math.max(FLOAT_MIN.w, Math.min(Math.max(FLOAT_MIN.w, vw), r.w || FLOAT_MIN.w));
  const h = Math.max(FLOAT_MIN.h, Math.min(Math.max(FLOAT_MIN.h, vh), r.h || FLOAT_MIN.h));
  const x = Math.max(0, Math.min(Math.max(0, vw - w), Number.isFinite(r.x) ? r.x : 0));
  const y = Math.max(0, Math.min(Math.max(0, vh - 32), Number.isFinite(r.y) ? r.y : 0));
  return { x: Math.round(x), y: Math.round(y), w: Math.round(w), h: Math.round(h) };
}

/** Where a panel dragged to (x, y) would go among a dock's panels (their boxes, in order): in a side panel, before
 * the first whose middle is below y; in the top strip (which wraps), before the first on y's row whose middle is
 * right of x, else after that row. */
export function dropIndex(spans: { top: number; bottom: number; left?: number; right?: number }[], y: number, x?: number): number {
  if (x === undefined) {
    const i = spans.findIndex((s) => y < (s.top + s.bottom) / 2);
    return i < 0 ? spans.length : i;
  }
  let lastOnRow = -1;
  for (let i = 0; i < spans.length; i++) {
    const s = spans[i]!;
    if (y < s.top) return lastOnRow >= 0 ? lastOnRow + 1 : i;
    if (y <= s.bottom) {
      if (x < ((s.left ?? 0) + (s.right ?? 0)) / 2) return i;
      lastOnRow = i;
    }
  }
  return spans.length;
}

/** Where a dragged panel lands: in a side panel's stack, or floating. */
export type DragTo = { side: Side; index: number } | 'float';

/** How long the pointer must rest over a side panel before a floating panel dragged there docks in it. */
export const DOCK_DWELL_MS = 600;
/** How far the pointer may wander and still be resting. */
export const DOCK_DWELL_SLOP_PX = 8;

/** A floating panel's pointer resting over a side: where and since when; armed once it has rested long enough (it
 * then stays armed while the pointer stays over that side, to choose the place in it). */
export interface Dwell {
  side: Side;
  x: number;
  y: number;
  since: number;
  armed: boolean;
}

/** Where a panel dragged with the pointer at (x, y), over `over`, lands. A panel dragged out of a side goes wherever
 * the pointer is, at once. A floating one is being moved: it stays floating over a side panel (moved across one, or
 * up against the top strip, with its title bar there) unless the pointer rests there DOCK_DWELL_MS first. */
export function dragLanding(over: DragTo, floating: boolean, dwell: Dwell | null, x: number, y: number, now: number): { to: DragTo; dwell: Dwell | null } {
  if (over === 'float') return { to: 'float', dwell: null };
  if (!floating) return { to: over, dwell: null };
  let d: Dwell =
    dwell && dwell.side === over.side && (dwell.armed || Math.hypot(x - dwell.x, y - dwell.y) <= DOCK_DWELL_SLOP_PX)
      ? dwell
      : { side: over.side, x, y, since: now, armed: false };
  if (!d.armed && now - d.since >= DOCK_DWELL_MS) d = { ...d, armed: true };
  return { to: d.armed ? over : 'float', dwell: d };
}

/** A stored layout made whole: unknown panels dropped, panels it doesn't know (new in this version) put at home,
 * each panel in one place only, sizes in range. */
export function normalize(v: unknown, vw = 1600, vh = 1000): DockLayout {
  const d = defaults(vw, vh);
  if (!v || typeof v !== 'object') return d;
  const x = v as Partial<DockLayout>;
  const known = new Set(PANELS.map((p) => p.id));
  const seen = new Set<string>();
  const take = (id: unknown): id is string => typeof id === 'string' && known.has(id) && !seen.has(id) && (seen.add(id), true);
  const side = (s: Side) => {
    const o = (x.sides as DockLayout['sides'] | undefined)?.[s];
    const w = Number(o?.w);
    return {
      w: Number.isFinite(w) ? Math.max(SIDE_MIN, Math.min(SIDE_MAX, w)) : d.sides[s].w,
      open: typeof o?.open === 'boolean' ? o.open : true,
      panels: Array.isArray(o?.panels) ? o.panels.filter(take) : [],
      pinned: typeof o?.pinned === 'boolean' ? o.pinned : true,
      folded: s !== 'top' && o?.folded === true,
      style: s !== 'top' && o?.style === 'widgets' ? ('widgets' as const) : ('panels' as const),
    };
  };
  const sides = { top: side('top'), left: side('left'), right: side('right') };
  const floats = (Array.isArray(x.floats) ? x.floats : [])
    .filter((f): f is { id: string; r: Rect } => !!f && typeof f === 'object' && !!f.r && take(f.id))
    .map((f) => {
      const r = { x: Number(f.r.x), y: Number(f.r.y), w: Number(f.r.w), h: Number(f.r.h) };
      // (the very smallest: kept from a panel that wasn't showing (see `resized`), so its home size again)
      const home = PANELS.find((p) => p.id === f.id)?.home;
      if (r.w === FLOAT_MIN.w && r.h === FLOAT_MIN.h && home && typeof home === 'object') [r.w, r.h] = [home.w, home.h];
      return { id: f.id, r: clampRect(r, vw, vh) };
    });
  let l: DockLayout = {
    sides,
    floats,
    hidden: (Array.isArray(x.hidden) ? x.hidden : []).filter((id): id is string => typeof id === 'string' && known.has(id)),
    collapsed: (Array.isArray(x.collapsed) ? x.collapsed : []).filter((id): id is string => typeof id === 'string' && known.has(id)),
    windows: cleanWindows(x.windows, known),
    widgets: cleanWidgets(x.widgets, known),
    overview: cleanOverview(x.overview),
    bottom: typeof x.bottom === 'boolean' ? x.bottom : true,
  };
  // New panels: where the defaults put them (after the panel they follow there, if it is on that side; first if
  // they're first there; else last).
  const { widgets } = l;
  for (const p of PANELS) {
    if (seen.has(p.id)) continue;
    const w = whereIs(d, p.id)!;
    if ('side' in w) {
      const before = d.sides[w.side].panels[w.index - 1];
      const at = before === undefined ? -1 : l.sides[w.side].panels.indexOf(before);
      l = dock(l, p.id, w.side, before === undefined ? 0 : at >= 0 ? at + 1 : l.sides[w.side].panels.length);
    } else l = float(l, p.id, w.float, vw, vh);
    l = show(l, p.id, !p.startHidden);
    l = {
      ...l,
      widgets, // (its icon only)
      sides: {
        top: { ...l.sides.top, open: sides.top.open, folded: sides.top.folded },
        left: { ...l.sides.left, open: sides.left.open, folded: sides.left.folded },
        right: { ...l.sides.right, open: sides.right.open, folded: sides.right.folded },
      },
    };
  }
  return l;
}

function cleanWidgets(v: unknown, known: Set<string>): DockLayout['widgets'] {
  const x = (v && typeof v === 'object' ? v : {}) as Partial<Record<keyof DockLayout['widgets'], unknown>>;
  const ids = (a: unknown) => [...new Set((Array.isArray(a) ? a : []).filter((id): id is string => typeof id === 'string' && known.has(id)))];
  const sizes: Record<string, WidgetSize> = {};
  for (const [id, g] of Object.entries(x.sizes && typeof x.sizes === 'object' ? x.sizes : {})) {
    const s = known.has(id) ? cleanSize(g) : null;
    if (s) sizes[id] = s;
  }
  return { open: ids(x.open), sizes, away: ids(x.away), hover: x.hover !== false };
}

function cleanWindows(v: unknown, known: Set<string>): DockLayout['windows'] {
  const out: DockLayout['windows'] = {};
  if (!v || typeof v !== 'object') return out;
  for (const [id, w] of Object.entries(v as Record<string, { out?: unknown; at?: unknown; hid?: unknown } | null>)) {
    if (!known.has(id) || !w || typeof w !== 'object') continue;
    const at = cleanWin(w.at);
    out[id] = { out: w.out === true, ...(at ? { at } : {}), ...(w.out === true && w.hid === true ? { hid: true as const } : {}) };
  }
  return out;
}

export interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
}

export function load(s: Store, vw?: number, vh?: number): DockLayout {
  try {
    return normalize(JSON.parse(s.getItem(KEY) ?? 'null'), vw, vh);
  } catch {
    return defaults(vw, vh);
  }
}

export function save(s: Store, l: DockLayout): void {
  s.setItem(KEY, JSON.stringify(l));
}

/** How far a side's scroll moves to bring a panel into view (px; 0 if it's in view): its top just below `stuck` px
 * (the pinned panel stuck at the top), or its bottom at the bottom if it's below, as long as its top stays in view. */
export function revealBy(view: { top: number; bottom: number }, panel: { top: number; bottom: number }, stuck: number): number {
  const up = panel.top - (view.top + stuck);
  if (up < 0) return up;
  const down = panel.bottom - view.bottom;
  return down > 0 ? Math.min(down, up) : 0;
}
