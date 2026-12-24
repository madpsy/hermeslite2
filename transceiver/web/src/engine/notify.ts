// Notifications, the model: what a notification is, its categories (registered by whoever posts them), the actions
// its buttons run (handlers registered by any module), how it's delivered (a toast, a system notification, a sound:
// by category, the page in view or not, quiet hours), the toasts shown (at most 4, the rest waiting) and where they
// go. Nothing here touches the browser: ui/notifyctl.ts joins it to the server, the browser's notifications
// (engine/sysnotify.ts) and the page.
//
// To add a trigger:
//   registerCategory({ key: 'ft8.call', name: 'FT8: my call decoded', description: '…', delivery: 'auto' });
//   post({ category: 'ft8.call', level: 'info', title: 'JA1XYZ called you', actions: [{ label: 'Open FT8', run: 'window.focus', args: { id: 'd3' } }], coalesce: 'ft8.call:JA1XYZ', expires: Date.now() + 15000 });
// (post is ui/notifyctl.ts's; the server posts with its Notifier, server/src/notify.rs.)

import { create } from 'zustand';

export type Level = 'info' | 'success' | 'warn' | 'alarm';
export const LEVELS: readonly Level[] = ['info', 'success', 'warn', 'alarm'];

/** A button, or a notification's click: `run` a registered handler, `args` its arguments; `confirm` asked first;
 *  `needsFull` signed-in pages only; `dismiss` (default true) the notification goes once it has run. */
export interface Action {
  label: string;
  run: string;
  args?: unknown;
  confirm?: string;
  needsFull?: boolean;
  dismiss?: boolean;
}

export interface Note {
  id: string;
  category: string;
  level: Level;
  title: string;
  body?: string;
  /** When (ms since 1970). */
  time: number;
  glyph?: string;
  actions: Action[];
  click?: Action;
  sticky?: boolean;
  timeoutMs?: number;
  /** A repeat with the same key updates this one (`count` up) rather than adding another. */
  coalesce?: string;
  /** Its actions are no longer valid after this (ms since 1970). */
  expires?: number;
  count: number;
  read: boolean;
  /** Passing chatter (the old notify(text)): a toast only, not in the history. */
  chatter?: boolean;
  /** A repeat (`coalesce`) that only freshens the one shown: no sound, no system notification, a toast only where
   *  it's still on screen. The first of a series (count 1) is shown as any other. */
  quiet?: boolean;
}

/** What a page posts: the rest filled in. */
export type NoteIn = Omit<Note, 'id' | 'time' | 'count' | 'read' | 'actions'> & { actions?: Action[]; id?: string; time?: number };

// ---- categories

export type Delivery = 'off' | 'toast' | 'system' | 'auto';
export const DELIVERIES: readonly Delivery[] = ['auto', 'toast', 'system', 'off'];

export interface Category {
  key: string;
  name: string;
  description: string;
  /** Its delivery until the operator chooses (auto: a toast while the page is in view, a system notification while
   *  it's hidden). */
  delivery: Delivery;
  /** Its sound until the operator chooses (default on). */
  sound?: boolean;
  /** Its own sound (the server's chime.wav?level=), in place of its level's. */
  chime?: string;
}

const cats = new Map<string, Category>();

/** A category of notifications: listed in the panel with its delivery and sound. Registering a key again replaces
 *  it. */
export function registerCategory(c: Category): void {
  cats.set(c.key, c);
}

/** The sound a notification plays: its category's own, else its level's. */
export const chimeOf = (n: Pick<Note, 'category' | 'level'>): string => cats.get(n.category)?.chime ?? n.level;

export function categories(): Category[] {
  return [...cats.values()];
}

/** Its registration (one the server sends that the page doesn't know: auto, as "Other"). */
export function category(key: string): Category {
  return cats.get(key) ?? { key, name: key, description: 'Not registered by this page', delivery: 'auto' };
}

registerCategory({ key: 'test', name: 'Test', description: "The panel's Test button, and its server action's answer", delivery: 'auto' });

// ---- settings

export type Position = 'top-left' | 'top-centre' | 'top-right' | 'bottom-left' | 'bottom-centre' | 'bottom-right';
export const POSITIONS: readonly Position[] = ['top-left', 'top-centre', 'top-right', 'bottom-left', 'bottom-centre', 'bottom-right'];

export interface Settings {
  /** The master switch: off, nothing is shown or sounded (still kept in the history). */
  on: boolean;
  /** Quiet hours (local time, "HH:MM"; across midnight when `from` is later than `to`): no sound and no system
   *  notifications, toasts still shown; an alarm still sounds. */
  quiet: { on: boolean; from: string; to: string };
  position: Position;
  /** The phone layout's: across the top or the bottom. */
  phone: 'top' | 'bottom';
  /** How long a toast stays, seconds (warnings and alarms stay until dismissed). */
  durationS: number;
  sound: boolean;
  /** Each category's choice (missing: its registered default). */
  cats: Record<string, CatChoice>;
}

/** A category's choice: its delivery, its sound, and how long its toasts stay (`stayS`: seconds, 0 until dismissed,
 *  missing the general `durationS`). */
export interface CatChoice {
  delivery: Delivery;
  sound: boolean;
  stayS?: number;
}

/** The times a category's toasts may stay, seconds (0: until dismissed). */
export const STAYS: readonly number[] = [2, 3, 4, 5, 6, 8, 10, 15, 20, 30, 45, 60, 0];

export const DEFAULT_SETTINGS: Settings = { on: true, quiet: { on: false, from: '22:00', to: '07:00' }, position: 'bottom-right', phone: 'top', durationS: 6, sound: true, cats: {} };

const hhmm = (v: unknown, def: string) => (typeof v === 'string' && /^([01]\d|2[0-3]):[0-5]\d$/.test(v) ? v : def);

/** Saved settings made sane (anything missing or wrong: its default). */
export function cleanSettings(v: unknown): Settings {
  const d = DEFAULT_SETTINGS;
  const o = (v && typeof v === 'object' ? v : {}) as Record<string, unknown>;
  const q = (o.quiet && typeof o.quiet === 'object' ? o.quiet : {}) as Record<string, unknown>;
  const out: Settings = {
    on: typeof o.on === 'boolean' ? o.on : d.on,
    quiet: { on: q.on === true, from: hhmm(q.from, d.quiet.from), to: hhmm(q.to, d.quiet.to) },
    position: POSITIONS.includes(o.position as Position) ? (o.position as Position) : d.position,
    phone: o.phone === 'bottom' ? 'bottom' : 'top',
    durationS: typeof o.durationS === 'number' && Number.isFinite(o.durationS) ? Math.max(2, Math.min(60, Math.round(o.durationS))) : d.durationS,
    sound: typeof o.sound === 'boolean' ? o.sound : d.sound,
    cats: {},
  };
  if (o.cats && typeof o.cats === 'object')
    for (const [k, c] of Object.entries(o.cats as Record<string, unknown>).slice(0, 200)) {
      const x = (c && typeof c === 'object' ? c : {}) as Record<string, unknown>;
      if (!/^[A-Za-z0-9._-]{1,40}$/.test(k) || !DELIVERIES.includes(x.delivery as Delivery)) continue;
      out.cats[k] = { delivery: x.delivery as Delivery, sound: x.sound !== false, ...(STAYS.includes(x.stayS as number) ? { stayS: x.stayS as number } : {}) };
    }
  return out;
}

/** A category's delivery and sound (and its own toast time, if any) as chosen (or registered). */
export function choiceOf(s: Settings, key: string): CatChoice {
  const c = category(key);
  return s.cats[key] ?? { delivery: c.delivery, sound: c.sound !== false };
}

const mins = (t: string) => Number(t.slice(0, 2)) * 60 + Number(t.slice(3, 5));

/** Within quiet hours at `now` (local time). */
export function inQuiet(q: Settings['quiet'], now: Date): boolean {
  if (!q.on) return false;
  const m = now.getHours() * 60 + now.getMinutes();
  const a = mins(q.from);
  const b = mins(q.to);
  return a === b ? false : a < b ? m >= a && m < b : m >= a || m < b;
}

// ---- delivery

export type Permission = 'granted' | 'denied' | 'default' | 'unsupported';

/** How a page shows a notification: `visible` this page is in view; `chosen` it's the page of its session the server
 *  chose for system notifications (focused most recently); `permission` the browser's. Every page in view shows a
 *  toast, unless it's the one showing a system notification; a hidden page shows a system notification only if it's
 *  the chosen one; the sound comes from the chosen page alone (one per session). */
export function deliver(a: { settings: Settings; note: Pick<Note, 'category' | 'level' | 'chatter' | 'quiet' | 'count'>; visible: boolean; chosen: boolean; permission: Permission; now: Date; shown?: boolean }): { toast: boolean; system: boolean; sound: boolean } {
  const none = { toast: false, system: false, sound: false };
  if (a.note.chatter) return { ...none, toast: a.visible };
  // (a quiet repeat: the toast still on screen freshened, nothing else)
  if (a.note.quiet && a.note.count > 1) return { ...none, toast: a.visible && !!a.shown && a.settings.on };
  if (!a.settings.on) return none;
  const c = choiceOf(a.settings, a.note.category);
  if (c.delivery === 'off') return none;
  const quiet = inQuiet(a.settings.quiet, a.now) && a.note.level !== 'alarm';
  const wantSystem = c.delivery === 'system' || (c.delivery === 'auto' && !a.visible);
  const system = wantSystem && a.chosen && a.permission === 'granted' && !quiet;
  const toast = a.visible && !system;
  return { toast, system, sound: a.chosen && (toast || system) && a.settings.sound && c.sound && !quiet };
}

/** How long its toast stays (ms), null: until dismissed (sticky, a warning or an alarm, or its category's choice).
 *  Its category's time, where the operator chose one, before the poster's and the general one; a warning's or an
 *  alarm's never shortened by it. */
export function timeoutOf(n: Pick<Note, 'sticky' | 'timeoutMs' | 'level'> & { category?: string }, s: Pick<Settings, 'durationS'> & { cats?: Settings['cats'] }): number | null {
  if (n.sticky) return null;
  const warning = n.level === 'warn' || n.level === 'alarm';
  const own = n.category !== undefined ? s.cats?.[n.category]?.stayS : undefined;
  if (own !== undefined && !warning) return own === 0 ? null : own * 1000;
  if (n.timeoutMs) return n.timeoutMs;
  if (warning) return null;
  return s.durationS * 1000;
}

export const expired = (n: Pick<Note, 'expires'>, now: number) => !!n.expires && now > n.expires;

// ---- the history (newest first)

export const HISTORY = 200;

/** A note new or updated (the same id: replaced, to the top). */
export function putNote(h: readonly Note[], n: Note): Note[] {
  return [n, ...h.filter((x) => x.id !== n.id)].slice(0, HISTORY);
}

/** A repeat (the same category and coalesce key) updates the one there (its id, count up, unread); else added. As the
 *  server does, for notes shown without it. */
export function coalesce(h: readonly Note[], n: Note): Note {
  const old = n.coalesce ? h.find((x) => x.category === n.category && x.coalesce === n.coalesce) : undefined;
  return old ? { ...n, id: old.id, count: Math.max(1, old.count) + 1, read: !!n.quiet && old.read } : { ...n, count: 1, read: false };
}

export function markRead(h: readonly Note[], ids: readonly string[], all: boolean): Note[] {
  return h.map((n) => (all || ids.includes(n.id) ? { ...n, read: true } : n));
}

export const unread = (h: readonly Note[]) => h.filter((n) => !n.read).length;

// ---- toasts

export interface Toast {
  note: Note;
  /** Bumped each time it's updated (a coalesced repeat): its timer starts again. */
  v: number;
}

export const MAX_TOASTS = 4;

/** The toasts on screen: the first `max` to arrive (a repeat keeps its place), shown newest on top; the rest wait
 *  (`waiting`: the "+N"). */
export function onScreen(toasts: readonly Toast[], max = MAX_TOASTS): { shown: Toast[]; waiting: number } {
  const shown = toasts.slice(0, max);
  return { shown: [...shown].reverse(), waiting: Math.max(0, toasts.length - max) };
}

/** A toast added (in arrival order), or updated where it is. */
export function putToast(toasts: readonly Toast[], n: Note): Toast[] {
  const i = toasts.findIndex((t) => t.note.id === n.id);
  if (i < 0) return [...toasts, { note: n, v: 0 }];
  const out = toasts.slice();
  out[i] = { note: n, v: toasts[i]!.v + 1 };
  return out;
}

export interface NotifyState {
  history: Note[];
  toasts: Toast[];
  settings: Settings;
}

export const useNotify = create<NotifyState>(() => ({ history: [], toasts: [], settings: DEFAULT_SETTINGS }));

export function dismissToast(id: string): void {
  useNotify.setState((s) => ({ toasts: s.toasts.filter((t) => t.note.id !== id) }));
}

let chat = 0;
/** Passing chatter as a toast (the old notify(text)): info, no actions, not kept. A repeat of the same text while
 *  it's still shown counts up rather than stacking. */
export function chatter(text: string): void {
  const s = useNotify.getState();
  const same = s.toasts.find((t) => t.note.chatter && t.note.title === text);
  const n: Note = same ? { ...same.note, count: same.note.count + 1, time: Date.now() } : { id: `c${++chat}`, category: 'chatter', level: 'info', title: text, time: Date.now(), actions: [], count: 1, read: true, chatter: true };
  useNotify.setState({ toasts: putToast(s.toasts, n) });
}

/** Something just done, with a button to undo it: a passing toast as `chatter`'s, one at a time for each `id` (the next
 *  replaces it). */
export function done(id: string, title: string, body: string, actions: Action[], timeoutMs = 12_000): void {
  const n: Note = { id, category: 'chatter', level: 'info', title, body, time: Date.now(), actions, timeoutMs, count: 1, read: true, chatter: true };
  useNotify.setState((s) => ({ toasts: putToast(s.toasts, n) }));
}

// ---- placement

/** The edges toasts keep clear of (px from the top and from the bottom of the window): the top bar and the update
 *  bar above; the status bar (and the phone's controls) below. */
export interface Clear {
  top: number;
  bottom: number;
}

export interface Placement {
  top?: number;
  bottom?: number;
  left?: number;
  right?: number;
  /** Centred (left 50%, translated back). */
  centre: boolean;
  /** Full width (the phone layout). */
  full: boolean;
  /** The stack grows away from its edge: down from the top, up from the bottom (the newest nearest the edge). */
  grow: 'down' | 'up';
}

/** The edges to keep clear of from what's on screen: the bars at the top (their lower edges, those in the upper half
 *  of the window) and at the bottom (their upper edges, those in the lower half); hidden ones (no height) left out. */
export function clearOf(tops: readonly { top: number; bottom: number }[], bottoms: readonly { top: number; bottom: number }[], height: number): Clear {
  const seen = (r: { top: number; bottom: number }) => r.bottom - r.top > 0;
  const top = Math.max(0, ...tops.filter((r) => seen(r) && r.bottom <= height / 2).map((r) => r.bottom));
  const bottom = Math.max(0, ...bottoms.filter((r) => seen(r) && r.top >= height / 2).map((r) => height - r.top));
  return { top, bottom };
}

const GAP = 8;

export function placement(s: Pick<Settings, 'position' | 'phone'>, phone: boolean, clear: Clear): Placement {
  const top = s.position.startsWith('top');
  if (phone) {
    const t = s.phone === 'top';
    return { ...(t ? { top: clear.top + GAP } : { bottom: clear.bottom + GAP }), left: GAP, right: GAP, centre: false, full: true, grow: t ? 'down' : 'up' };
  }
  const side = s.position.slice(s.position.indexOf('-') + 1);
  return {
    ...(top ? { top: clear.top + GAP } : { bottom: clear.bottom + GAP }),
    ...(side === 'left' ? { left: 16 } : side === 'right' ? { right: 16 } : {}),
    centre: side === 'centre',
    full: false,
    grow: top ? 'down' : 'up',
  };
}

// ---- actions

export interface ActionCtx {
  note: Note;
  action: Action;
}
export type Handler = (args: unknown, ctx: ActionCtx) => void | Promise<void>;

const handlers = new Map<string, Handler>();

/** What a button's `run` does: any module may add one. Returns the removal. */
export function registerAction(name: string, h: Handler): () => void {
  handlers.set(name, h);
  return () => {
    if (handlers.get(name) === h) handlers.delete(name);
  };
}

export const hasAction = (name: string) => handlers.has(name);

/** An action clicked (only ever from a click): refused if no handler has its name, its notification has expired, or
 *  it's for signed-in pages and this one isn't; asked first if it says to (`ask`: the page's confirm). */
export async function runAction(a: Action, n: Note, env: { full: boolean; now: number; ask: (q: string) => boolean | Promise<boolean> }): Promise<{ ok: true; dismiss: boolean } | { ok: false; why: string }> {
  const h = handlers.get(a.run);
  if (!h) return { ok: false, why: `nothing does "${a.run}" in this page` };
  if (expired(n, env.now)) return { ok: false, why: 'too late: that has expired' };
  if (a.needsFull && !env.full) return { ok: false, why: 'sign in to do that' };
  if (a.confirm && !(await env.ask(a.confirm))) return { ok: false, why: 'cancelled' };
  // (asked: it may have expired meanwhile)
  if (a.confirm && expired(n, Date.now())) return { ok: false, why: 'too late: that has expired' };
  try {
    await h(a.args, { note: n, action: a });
  } catch (e) {
    return { ok: false, why: (e as Error).message || 'it failed' };
  }
  return { ok: true, dismiss: a.dismiss !== false };
}

/** A notification as the server sends it (its actions in JSON) or back; malformed actions dropped. */
export function fromWire(w: { id: string; category: string; level: string; title: string; body: string; time: bigint | number; glyph: string; actionsJson: string; clickJson: string; sticky: boolean; timeoutMs: number; coalesce: string; expires: bigint | number; count: number; read: boolean; quiet?: boolean }): Note {
  const parse = (s: string): unknown => {
    try {
      return s ? JSON.parse(s) : undefined;
    } catch {
      return undefined;
    }
  };
  const isAction = (a: unknown): a is Action => !!a && typeof a === 'object' && typeof (a as Action).label === 'string' && typeof (a as Action).run === 'string';
  const acts = parse(w.actionsJson);
  const click = parse(w.clickJson);
  return {
    id: w.id,
    category: w.category,
    level: LEVELS.includes(w.level as Level) ? (w.level as Level) : 'info',
    title: w.title,
    ...(w.body ? { body: w.body } : {}),
    time: Number(w.time),
    ...(w.glyph ? { glyph: w.glyph } : {}),
    actions: Array.isArray(acts) ? acts.filter(isAction) : [],
    ...(isAction(click) ? { click } : {}),
    ...(w.sticky ? { sticky: true } : {}),
    ...(w.timeoutMs ? { timeoutMs: w.timeoutMs } : {}),
    ...(w.coalesce ? { coalesce: w.coalesce } : {}),
    ...(Number(w.expires) ? { expires: Number(w.expires) } : {}),
    count: w.count || 1,
    read: w.read,
    ...(w.quiet ? { quiet: true } : {}),
  };
}

export function toWire(n: NoteIn): { category: string; level: string; title: string; body: string; glyph: string; actionsJson: string; clickJson: string; sticky: boolean; timeoutMs: number; coalesce: string; expires: bigint; quiet: boolean } {
  return {
    category: n.category,
    level: n.level,
    title: n.title,
    body: n.body ?? '',
    glyph: n.glyph ?? '',
    actionsJson: n.actions?.length ? JSON.stringify(n.actions) : '',
    clickJson: n.click ? JSON.stringify(n.click) : '',
    sticky: !!n.sticky,
    timeoutMs: n.timeoutMs ?? 0,
    coalesce: n.coalesce ?? '',
    expires: BigInt(Math.round(n.expires ?? 0)),
    quiet: !!n.quiet,
  };
}
