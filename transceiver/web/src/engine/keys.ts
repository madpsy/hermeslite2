// Keyboard shortcuts: the actions, their default keys, the operator's own keys (kept), and a key press read as a
// binding ("Shift+M", "PageUp", "?"). Letters carry Shift as a modifier; for other printable keys Shift is part of
// the character ("?" is Shift+/ on one keyboard and not another), so it isn't.

import { type Bound, type Mapping, migrate } from './catalogue';

export type ActionId =
  | 'tune.up'
  | 'tune.down'
  | 'tune.up10'
  | 'tune.down10'
  | 'step.up'
  | 'step.down'
  | 'band.up'
  | 'band.down'
  | 'mode.next'
  | 'mode.prev'
  | 'filter.wider'
  | 'filter.narrower'
  | 'cw.zero'
  | 'rx.1'
  | 'rx.2'
  | 'rx.3'
  | 'rx.4'
  | 'rx.5'
  | 'rx.6'
  | 'rx.7'
  | 'rx.8'
  | 'rx.9'
  | 'vfo.new'
  | 'vfo.swap'
  | 'vfo.copy'
  | 'split'
  | 'vfo.track'
  | 'stereo'
  | 'rit.toggle'
  | 'rit.clear'
  | 'mute'
  | 'agc.next'
  | 'nr'
  | 'nb'
  | 'anf'
  | 'notch.carrier'
  | 'sql'
  | 'bm.add'
  | 'bm.next'
  | 'bm.prev'
  | 'bm.open'
  | 'side.left'
  | 'side.right'
  | 'help';

export interface Action {
  id: ActionId;
  label: string;
  group: 'Tuning' | 'Receivers' | 'Noise and notches' | 'General';
  key: string;
  /** Held down, it repeats (tuning); a toggle doesn't. */
  repeat?: boolean;
}

// (Shift+1–9: the plain digits are the CW memories' keys)
const rx = (n: number): Action => ({ id: `rx.${n}` as ActionId, label: `Select receiver ${String.fromCharCode(64 + n)}`, group: 'Receivers', key: `Shift+${n}` });

export const ACTIONS: Action[] = [
  { id: 'tune.up', label: 'Tune up a step', group: 'Tuning', key: 'ArrowUp', repeat: true },
  { id: 'tune.down', label: 'Tune down a step', group: 'Tuning', key: 'ArrowDown', repeat: true },
  { id: 'tune.up10', label: 'Tune up ten steps', group: 'Tuning', key: 'Shift+ArrowUp', repeat: true },
  { id: 'tune.down10', label: 'Tune down ten steps', group: 'Tuning', key: 'Shift+ArrowDown', repeat: true },
  { id: 'step.up', label: 'Larger tuning step', group: 'Tuning', key: '.' },
  { id: 'step.down', label: 'Smaller tuning step', group: 'Tuning', key: ',' },
  { id: 'band.up', label: 'Next band up', group: 'Tuning', key: 'PageUp' },
  { id: 'band.down', label: 'Next band down', group: 'Tuning', key: 'PageDown' },
  { id: 'mode.next', label: 'Next mode', group: 'Tuning', key: 'm' },
  { id: 'mode.prev', label: 'Previous mode', group: 'Tuning', key: 'Shift+M' },
  { id: 'filter.wider', label: 'Wider filter', group: 'Tuning', key: ']' },
  { id: 'filter.narrower', label: 'Narrower filter', group: 'Tuning', key: '[' },
  { id: 'rit.toggle', label: 'RIT on/off', group: 'Tuning', key: 'r' },
  { id: 'rit.clear', label: 'Clear RIT', group: 'Tuning', key: 'Shift+R' },
  { id: 'cw.zero', label: 'Zero beat: tune onto the CW signal', group: 'Tuning', key: 'z' },
  { id: 'bm.add', label: 'Bookmark this: the receiver’s frequency, mode and filter', group: 'Tuning', key: 'Shift+B' },
  { id: 'bm.next', label: 'Next bookmark up', group: 'Tuning', key: 'Shift+PageUp' },
  { id: 'bm.prev', label: 'Next bookmark down', group: 'Tuning', key: 'Shift+PageDown' },
  { id: 'bm.open', label: 'All the bookmarks', group: 'Tuning', key: 'Shift+K' },
  ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map(rx),
  { id: 'vfo.new', label: 'Make VFO B', group: 'Receivers', key: 'v' },
  { id: 'vfo.swap', label: 'Swap A and B', group: 'Receivers', key: 'x' },
  { id: 'vfo.copy', label: 'Copy the selected VFO to the other', group: 'Receivers', key: 'c' },
  { id: 'split', label: 'Split on/off', group: 'Receivers', key: 's' },
  { id: 'vfo.track', label: 'B follows A (dual watch) on/off', group: 'Receivers', key: 't' },
  { id: 'stereo', label: 'A left, B right (stereo) on/off', group: 'Receivers', key: 'l' },
  { id: 'mute', label: 'Mute the selected receiver', group: 'Receivers', key: 'u' },
  { id: 'agc.next', label: 'Next AGC speed', group: 'Receivers', key: 'g' },
  { id: 'nr', label: 'Noise reduction on/off', group: 'Noise and notches', key: 'n' },
  { id: 'nb', label: 'Noise blanker: off, NB, NB2', group: 'Noise and notches', key: 'b' },
  { id: 'anf', label: 'Automatic notch on/off', group: 'Noise and notches', key: 'a' },
  { id: 'notch.carrier', label: 'Notch the strongest carrier', group: 'Noise and notches', key: 'Shift+N' },
  { id: 'sql', label: 'Squelch on/off', group: 'Noise and notches', key: 'q' },
  { id: 'side.left', label: 'Fold or expand the left side panel (widgets: close them, or open them again)', group: 'General', key: '{' },
  { id: 'side.right', label: 'Fold or expand the right side panel (widgets: close them, or open them again)', group: 'General', key: '}' },
  { id: 'help', label: 'Show the shortcuts', group: 'General', key: '?' },
];

/** Keys the app keeps for itself (not bindable). */
export const RESERVED = ['Space', 'Tab', 'Escape', 'Enter'];

export type Keymap = Record<ActionId, string>;

export function defaults(): Keymap {
  return Object.fromEntries(ACTIONS.map((a) => [a.id, a.key])) as Keymap;
}

const MODS = new Set(['Shift', 'Control', 'Alt', 'Meta', 'CapsLock', 'AltGraph', 'Fn', 'OS']);

/** A key press as a binding; null for a modifier on its own. A digit key with a modifier is read by its place, as the
 * digit ("Shift+1", not "!" on one keyboard and '"' on another; "Alt+1", not a Mac's "¡"). */
export function chord(e: { key: string; code?: string; ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }): string | null {
  if (MODS.has(e.key) || e.key === 'Dead' || e.key === 'Unidentified') return null;
  let k = e.key === ' ' ? 'Space' : e.key;
  const digit = /^Digit([0-9])$/.exec(e.code ?? '');
  if (digit && (e.shiftKey || e.altKey)) k = digit[1]!;
  const letter = /^[a-z]$/i.test(k);
  if (letter) k = k.toLowerCase();
  const printable = k.length === 1 && !(digit && e.shiftKey);
  const parts: string[] = [];
  if (e.ctrlKey) parts.push('Ctrl');
  if (e.altKey) parts.push('Alt');
  if (e.metaKey) parts.push('Meta');
  if (e.shiftKey && (letter || !printable)) parts.push('Shift');
  parts.push(letter && e.shiftKey ? k.toUpperCase() : k);
  return parts.join('+');
}

/** Bindings are stored as typed: "Shift+m" and "Shift+M" are one. */
export function normalise(b: string): string {
  const canon: Record<string, string> = { shift: 'Shift', ctrl: 'Ctrl', control: 'Ctrl', alt: 'Alt', option: 'Alt', meta: 'Meta', cmd: 'Meta' };
  // ("+" itself as the key: "Shift++" or "+".)
  const raw = b.endsWith('++') ? [...b.slice(0, -2).split('+'), '+'] : b === '+' ? ['+'] : b.split('+');
  const k = raw.pop() ?? '';
  const parts = raw.map((p) => canon[p.toLowerCase()] ?? p);
  const shift = parts.includes('Shift');
  const letter = /^[a-z]$/i.test(k);
  const key = letter ? (shift ? k.toUpperCase() : k.toLowerCase()) : k;
  return [...['Ctrl', 'Alt', 'Meta', 'Shift'].filter((m) => parts.includes(m)), key].join('+');
}

/** For showing: "Shift+M", "PgUp", "↑". */
export function label(b: string): string {
  if (!b) return '—';
  const names: Record<string, string> = { ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→', PageUp: 'PgUp', PageDown: 'PgDn' };
  return b
    .split(/\+(?!$)/)
    .map((p) => names[p] ?? (p.length === 1 ? p.toUpperCase() : p))
    .join('+');
}

export function actionFor(map: Keymap, binding: string): ActionId | null {
  for (const a of ACTIONS) if (map[a.id] && map[a.id] === binding) return a.id;
  return null;
}

/** Binds `key` to `id`: an action that had it loses it (returned, to say so). Empty: unbinds. */
export function bind(map: Keymap, id: ActionId, key: string, extra?: Extra[]): { map: Keymap; took: ActionId | null; extra?: Extra[] } {
  const k = key ? normalise(key) : '';
  if (k && RESERVED.includes(k)) return { map, took: null };
  const out = { ...map };
  let took: ActionId | null = null;
  if (k)
    for (const a of ACTIONS)
      if (a.id !== id && out[a.id] === k) {
        out[a.id] = '';
        took = a.id;
      }
  out[id] = k;
  return { map: out, took, ...(extra ? { extra: extra.filter((x) => x.key !== k) } : {}) };
}

export function load(): Keymap {
  const map = defaults();
  try {
    const v = JSON.parse(localStorage.getItem('hl2trx.keys') ?? '{}') as Record<string, unknown>;
    // The operator's keys first (as they set them), then the defaults for the rest where still free.
    for (const a of ACTIONS) {
      const k = v[a.id];
      if (typeof k === 'string') map[a.id] = k ? normalise(k) : '';
    }
    // (an action newer than what's kept doesn't take a key the operator has given to another, or to an entry)
    const seen = new Set<string>(loadExtra().map((x) => x.key));
    const set = (a: Action) => typeof v[a.id] === 'string';
    for (const a of [...ACTIONS.filter(set), ...ACTIONS.filter((x) => !set(x))]) {
      if (!map[a.id]) continue;
      if (seen.has(map[a.id])) map[a.id] = '';
      else seen.add(map[a.id]);
    }
  } catch {
    /* the defaults */
  }
  return map;
}

/** Only what differs from the defaults is kept. */
export function save(map: Keymap): void {
  const d = defaults();
  const diff = Object.fromEntries(ACTIONS.filter((a) => map[a.id] !== d[a.id]).map((a) => [a.id, map[a.id]]));
  localStorage.setItem('hl2trx.keys', JSON.stringify(diff));
}

// ---------------------------------------------------------------------------------------------------------------
// More shortcuts: any of the catalogue's entries (engine/catalogue.ts) on a key, with how a press drives it (toggle,
// while held, step, set to, cycle, ...), as a controller's button would. Kept beside the actions' keys; a key is one
// or the other.

export interface Extra {
  key: string;
  fn: string;
  map: Mapping;
}

const EXTRA_KEY = 'hl2trx.keys.extra';

export function cleanExtra(v: unknown): Extra[] {
  if (!Array.isArray(v)) return [];
  const out: Extra[] = [];
  for (const x of v as Record<string, unknown>[]) {
    if (!x || typeof x.key !== 'string' || !x.key) continue;
    const key = normalise(x.key);
    if (RESERVED.includes(key) || out.some((o) => o.key === key)) continue;
    const b = migrate({ fn: x.fn, map: x.map }, 'button');
    if (b) out.push({ key, ...b });
  }
  return out;
}

export function loadExtra(): Extra[] {
  try {
    return cleanExtra(JSON.parse(localStorage.getItem(EXTRA_KEY) ?? '[]'));
  } catch {
    return [];
  }
}

export function saveExtra(l: Extra[]): void {
  localStorage.setItem(EXTRA_KEY, JSON.stringify(l));
}

export const extraFor = (l: Extra[], binding: string): Extra | undefined => l.find((x) => x.key === binding);

/** `key` to an entry (an action that had it, or another entry, loses it); returns both lists. */
export function bindExtra(map: Keymap, list: Extra[], key: string, b: Bound): { map: Keymap; list: Extra[] } {
  const k = normalise(key);
  if (RESERVED.includes(k)) return { map, list };
  const m = { ...map };
  for (const a of ACTIONS) if (m[a.id] === k) m[a.id] = '';
  return { map: m, list: [...list.filter((x) => x.key !== k), { key: k, fn: b.fn, map: b.map }] };
}

/** Whether a key event should be left alone: typing in a field, or a control that handled it. */
/** Typing: in a text field, a text area, a drop-down or editable text, where Space is a character (or opens the
 * list). Not a button, checkbox, radio or slider, where Space is the PTT (it's reserved for it). */
export function typingIn(target: EventTarget | null): boolean {
  const t = target as (HTMLElement & { isContentEditable?: boolean; type?: string }) | null;
  if (!t || typeof t !== 'object' || !('tagName' in t)) return false;
  const tag = String(t.tagName).toUpperCase();
  if (tag === 'TEXTAREA' || tag === 'SELECT' || t.isContentEditable) return true;
  if (tag === 'INPUT') return !['button', 'checkbox', 'radio', 'range', 'color', 'file', 'submit', 'reset', 'image'].includes(String(t.type ?? 'text'));
  return false;
}

export function ignore(e: { target: EventTarget | null; defaultPrevented: boolean }): boolean {
  if (e.defaultPrevented) return true;
  const t = e.target as (HTMLElement & { isContentEditable?: boolean; type?: string }) | null;
  if (!t || typeof t !== 'object' || !('tagName' in t)) return false;
  const tag = String(t.tagName).toUpperCase();
  if (tag === 'TEXTAREA' || tag === 'SELECT' || t.isContentEditable) return true;
  if (tag === 'INPUT') return !['button', 'checkbox', 'radio'].includes(String(t.type ?? 'text'));
  return false;
}
