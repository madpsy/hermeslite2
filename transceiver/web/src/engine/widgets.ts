// A side panel as widgets: a rail of icons at the edge, each opening its panel over the spectrum. Here, how big an
// opened one is and where the open ones go; what's open is the layout's (engine/dock.ts), and the measuring is
// ui/Widgets.tsx's.

export type WidgetSide = 'left' | 'right';

export interface WidgetSize {
  w?: number;
  h?: number;
}
export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}
/** An open widget to place: its side, its icon's height down the room, its size. */
export interface Item {
  id: string;
  side: WidgetSide;
  at: number;
  w: number;
  h: number;
}

export const WIDGET_MIN = { w: 240, h: 100 };
/** The widest a panel made for floating opens at. */
const HOME_MAX = 720;
export const WIDGET_GAP = 6;
/** Half a title bar: a widget opens with its title level with its icon. */
const HEAD_MID = 13;

/** The size a widget is asked to be: as dragged to; else a panel made for floating's own (not over HOME_MAX wide), or
 * as wide as its side is with panels (what it's been laid out for) and as tall as its contents. */
export function widgetSize(home: unknown, sideW: number, kept: WidgetSize | undefined): { w: number; h: number | null } {
  const own = home && typeof home === 'object' ? (home as { w: number; h: number }) : null;
  return { w: kept?.w ?? (own ? Math.min(own.w, HOME_MAX) : sideW), h: kept?.h ?? own?.h ?? null };
}

/** A size worth keeping, or null; either half may be missing (automatic). */
export function cleanSize(v: unknown): WidgetSize | null {
  const s = (v && typeof v === 'object' ? v : {}) as WidgetSize;
  const out: WidgetSize = {};
  if (Number.isFinite(s.w) && s.w! > 0) out.w = Math.max(WIDGET_MIN.w, Math.round(s.w!));
  if (Number.isFinite(s.h) && s.h! > 0) out.h = Math.max(WIDGET_MIN.h, Math.round(s.h!));
  return out.w || out.h ? out : null;
}

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
const same = (a: Box, b: Box | undefined) => !!b && a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;
/** (nearer than the gap counts as touching) */
const clashes = (a: Box, b: Box) =>
  a.x < b.x + b.w + WIDGET_GAP && b.x < a.x + a.w + WIDGET_GAP && a.y < b.y + b.h + WIDGET_GAP && b.y < a.y + a.h + WIDGET_GAP;
const overlap = (a: Box, b: Box) => Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x)) * Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y));

/** What covering costs, in px it would otherwise go: a widget wholly on another; one's title bar hidden; and one left
 * with too little of it in sight to be told apart, brought forward and closed. */
const COVER_COST = 1000;
const HEAD_COST = 1000;
const BURY_COST = 20000;
const HEAD_SEEN = 60;
/** How finely the room is gone over when nothing in it is clear. */
const STEP = 40;

/** How much of its title bar shows under those placed after it. */
function headSeen(p: Box, over: Box[]): number {
  const y = p.y + HEAD_MID;
  const on = over.filter((o) => y >= o.y && y <= o.y + o.h);
  if (!on.length) return p.w;
  let seen = 0;
  for (let x = p.x + 5; x < p.x + p.w; x += 10) if (!on.some((o) => x >= o.x && x <= o.x + o.w)) seen += 10;
  return seen;
}

const covering = (r: Box, placed: Box[]) =>
  placed.reduce((n, p, i) => {
    const area = overlap(r, p);
    if (!area) return n;
    const seen = headSeen(p, [...placed.slice(i + 1), r]);
    return n + COVER_COST * (area / (r.w * r.h)) + HEAD_COST * (1 - Math.min(1, seen / p.w)) + (seen < HEAD_SEEN ? BURY_COST : 0);
  }, 0);

/** Where a widget goes with nothing in its way: at its edge, its title level with its icon. */
export function widgetHome(i: Item, room: { w: number; h: number }): { x: number; y: number } {
  return { x: i.side === 'right' ? Math.max(0, room.w - i.w) : 0, y: clamp(i.at - HEAD_MID, 0, Math.max(0, room.h - i.h)) };
}

/** Where each open widget goes (in the order given: that they were opened in). One already placed (`was`) stays put:
 * opening or closing another mustn't move the one being read. A new one goes by its icon, or if that's taken, to the
 * nearest clear place. With nowhere clear it covers what it can best cover: it was asked for, so it has to show.
 * `first`: the one with a hand on it (being resized, the pointer in it) holds still, the others making way. `held`
 * holds still too, but in its turn: the one pointed at, which nothing opened to stay makes way for. */
export function placeWidgets(items: Item[], room: { w: number; h: number }, was: Map<string, Box> = new Map(), o: { first?: string | null; held?: string | null } = {}): Map<string, Box> {
  const out = new Map<string, Box>();
  const placed: Box[] = [];
  for (const raw of [...items.filter((i) => i.id === o.first), ...items.filter((i) => i.id !== o.first)]) {
    const it = { ...raw, w: Math.min(raw.w, room.w), h: Math.min(raw.h, room.h) };
    const at = (x: number, y: number): Box => ({ x, y, w: it.w, h: it.h });
    const clear = (r: Box) => !placed.some((p) => clashes(r, p));
    const maxX = room.w - it.w;
    const maxY = room.h - it.h;
    const home = widgetHome(it, room);
    const before = was.get(it.id);
    let best: Box | null = null;
    if (before) {
      // (its size changed: the edge by its side holds still)
      const r = at(clamp(it.side === 'right' ? before.x + before.w - it.w : before.x, 0, maxX), clamp(before.y, 0, maxY));
      // (overlapping already, and neither has changed: the best there was, so left)
      const settled = same(r, before) && [...out].every(([id, p]) => !clashes(r, p) || same(p, was.get(id)));
      if (clear(r) || settled || it.id === o.first || it.id === o.held) best = r;
    }
    if (!best && clear(at(home.x, home.y))) best = at(home.x, home.y);
    if (!best) {
      // (the nearest clear place touches something, so only those are looked at)
      const xs = [home.x, 0, maxX];
      const ys = [home.y, 0, maxY];
      for (const p of placed) {
        xs.push(p.x + p.w + WIDGET_GAP, p.x - it.w - WIDGET_GAP);
        ys.push(p.y + p.h + WIDGET_GAP, p.y - it.h - WIDGET_GAP);
      }
      let score = Infinity;
      const look = (cost: (r: Box) => number) => {
        for (const x of xs)
          for (const y of ys) {
            if (x < 0 || x > maxX || y < 0 || y > maxY) continue;
            const s = Math.abs(x - home.x) + Math.abs(y - home.y) + cost(at(x, y));
            if (s < score) [score, best] = [s, at(x, y)];
          }
      };
      look((r) => (clear(r) ? 0 : Infinity));
      if (!best) {
        for (let x = STEP; x < maxX; x += STEP) xs.push(x);
        for (let y = STEP; y < maxY; y += STEP) ys.push(y);
        look((r) => covering(r, placed));
      }
      best ??= at(home.x, home.y);
    }
    placed.push(best);
    out.set(it.id, best);
  }
  return out;
}
