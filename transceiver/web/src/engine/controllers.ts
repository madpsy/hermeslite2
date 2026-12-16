// Hardware controllers: MIDI surfaces of every kind (knobs, faders, crossfaders, jog wheels with touch, pads, 14-bit
// controls; engine/midi.ts reads them) and two HID tuning knobs (Contour ShuttleXpress/ShuttlePRO, Griffin
// PowerMate), read as one kind of input, and the operator's bindings of them to the catalogue (engine/catalogue.ts):
// each control an entry and a mapping, with what a surface adds: a second action when held and a double press
// (buttons), the receiver it acts on (a deck), the layer it's in (a shift button's second set), a jog wheel's touch,
// its LED or ring lit from the page's state; and meters sent to a controller's level LEDs. Kept with the session's
// settings; a device's bindings exported and imported as a file (its profile). Pure; the page's side is ui/ctlctl.ts.

import * as Cat from './catalogue';
import { type Bound, type Kind, type Mapping } from './catalogue';
import { classify, type Enc } from './midi';

export type { Kind, Bound, Mapping } from './catalogue';
export type { Enc, Event, Input } from './midi';
export { classify, fromMidi, relative } from './midi';

/** What an LED (or a knob's ring) shows: one of the states the E-Coder's LEDs show (engine/ecoder.ts LED_WHATS), 'fn'
 * the bound entry's own (on, chosen, held), 'value' its value as a ring (a CC's 0..127). */
export interface LedOut {
  when: string;
  blink?: boolean;
  /** The values sent lit and dark (a note's velocity, a CC's value: many controllers read a colour there). */
  on?: number;
  off?: number;
  /** Sent to another control's id (absent: the control's own). */
  to?: string;
}

export type MeterWhat = 'smeter' | 'snr' | 'power' | 'swr';
export const METER_WHATS: { v: MeterWhat; label: string; lo: number; hi: number }[] = [
  { v: 'smeter', label: 'S-meter (S0 to S9+60)', lo: -127, hi: -13 },
  { v: 'snr', label: 'SNR (0 to 40 dB)', lo: 0, hi: 40 },
  { v: 'power', label: 'Forward power (0 to 5 W)', lo: 0, hi: 5 },
  { v: 'swr', label: 'SWR (1:1 to 3:1)', lo: 1, hi: 3 },
];

/** A meter sent to a controller's level LEDs (a CC or a note's value; `segments` its LEDs, 0 smooth). */
export interface MeterOut {
  to: string;
  name: string;
  what: MeterWhat;
  segments?: number;
}

export interface Binding extends Bound {
  input: string;
  name: string;
  kind: Kind;
  /** A relative CC's encoding (learned; can be changed). */
  enc?: Enc;
  /** Turn the other way (a knob, a fader). */
  invert?: boolean;
  /** Held past 600 ms: this instead (a button). */
  second?: Bound;
  /** Pressed twice quickly: this (a button; a single press then waits 300 ms to be sure). */
  double?: Bound;
  /** The receiver it acts on: 0 the selected one, 1 A, 2 B, ... (deck A and deck B as two receivers). */
  deck?: number;
  /** The layer it's in: 0 the base; in another, it takes the control's place while that layer is on. */
  layer?: number;
  /** A jog wheel's touch-sensitive top (that control's id): touched, the wheel goes fine, or turns only then. */
  touch?: string;
  touchMode?: 'fine' | 'only';
  led?: LedOut;
}

export const DECKS = 4;

// ---------------------------------------------------------------------------------------------------------------
// HID tuning knobs

export const HID_FILTERS = [
  { vendorId: 0x0b33 }, // Contour: ShuttleXpress, ShuttlePRO
  { vendorId: 0x077d, productId: 0x0410 }, // Griffin PowerMate
];

export interface HidState {
  jog?: number;
  ring?: number;
  buttons?: number;
}

type Ev = import('./midi').Event;

/** A report from a known HID knob as events (`s`: what the last one said, updated). */
export function fromHid(vendorId: number, productId: number, b: Uint8Array, s: HidState): Ev[] {
  const out: Ev[] = [];
  if (vendorId === 0x0b33 && b.length >= 5) {
    const dev = productId === 0x0020 ? 'ShuttleXpress' : 'ShuttlePRO';
    const ring = (b[0]! << 24) >> 24;
    const jog = b[1]!;
    const buttons = b[3]! | (b[4]! << 8);
    if (s.jog !== undefined && jog !== s.jog) {
      const d = (((jog - s.jog) & 0xff) << 24) >> 24;
      if (d) out.push({ id: 'hid:shuttle:jog', name: `${dev} · jog wheel`, kind: 'knob', delta: d });
    }
    if (ring !== (s.ring ?? 0)) out.push({ id: 'hid:shuttle:ring', name: `${dev} · shuttle ring`, kind: 'fader', value: (ring + 7) / 14 });
    const was = s.buttons ?? 0;
    for (let i = 0; i < 16; i++) {
      const m = 1 << i;
      if ((buttons & m) !== (was & m)) out.push({ id: `hid:shuttle:btn${i + 1}`, name: `${dev} · button ${i + 1}`, kind: 'button', down: !!(buttons & m) });
    }
    Object.assign(s, { jog, ring, buttons });
  } else if (vendorId === 0x077d && b.length >= 2) {
    const down = b[0]! & 1;
    const d = (b[1]! << 24) >> 24;
    if (d) out.push({ id: 'hid:powermate:knob', name: 'PowerMate · knob', kind: 'knob', delta: d });
    if (down !== (s.buttons ?? 0)) out.push({ id: 'hid:powermate:btn', name: 'PowerMate · press', kind: 'button', down: !!down });
    s.buttons = down;
  }
  return out;
}

const press = (fn: string): Bound => Cat.bound(fn, 'button')!;

/** Bindings a known HID knob starts with (until the operator changes them). */
export function hidDefaults(vendorId: number): Binding[] {
  if (vendorId === 0x077d)
    return [
      { input: 'hid:powermate:knob', name: 'PowerMate · knob', kind: 'knob', fn: 'tune.vfo', map: { m: 'adjust' } },
      { input: 'hid:powermate:btn', name: 'PowerMate · press', kind: 'button', ...press('step.up') },
    ];
  if (vendorId === 0x0b33) {
    const b = (n: number, fn: string): Binding => ({ input: `hid:shuttle:btn${n}`, name: `Shuttle · button ${n}`, kind: 'button', ...press(fn) });
    return [
      { input: 'hid:shuttle:jog', name: 'Shuttle · jog wheel', kind: 'knob', fn: 'tune.vfo', map: { m: 'adjust' } },
      { input: 'hid:shuttle:ring', name: 'Shuttle · shuttle ring', kind: 'fader', fn: 'tune.shuttle', map: { m: 'set', takeover: false } },
      b(1, 'band.down'),
      b(2, 'band.up'),
      b(3, 'mode.next'),
      b(4, 'filter.narrower'),
      b(5, 'filter.wider'),
    ];
  }
  return [];
}

/** The shuttle: a fader's place (0..1, the middle still) as steps every 100 ms (doubling each notch of seven). */
export function shuttleRate(value: number): number {
  const n = Math.round((value - 0.5) * 14);
  if (n === 0) return 0;
  return Math.sign(n) * 2 ** (Math.abs(n) - 1);
}

// ---------------------------------------------------------------------------------------------------------------
// Bindings

/** The binding a control has now: the one in its device's layer, else the base one. */
export function bindingFor(list: Binding[], input: string, layer: number): Binding | undefined {
  let base: Binding | undefined;
  for (const b of list) {
    if (b.input !== input) continue;
    if ((b.layer ?? 0) === layer) return b;
    if (!b.layer) base = b;
  }
  return base;
}

/** The bindings with `b` in place of any other of its input in its layer. */
export function bind(list: Binding[], b: Binding): Binding[] {
  return [...list.filter((x) => x.input !== b.input || (x.layer ?? 0) !== (b.layer ?? 0)), b];
}

/** A control's device as its id names it ("midi:<device>:...", "hid:shuttle:..."). */
export function deviceOf(input: string): string {
  const m = /^(midi|hid):([^:]*):/.exec(input);
  return m ? `${m[1]}:${m[2]}` : input;
}

/** What learning makes of a CC's values, with what its binding already says. */
export function learned(values: number[]): { kind: Kind; enc?: Enc } {
  return classify(values);
}

const str = (v: unknown, max = 200) => (typeof v === 'string' ? v.slice(0, max) : undefined);

function cleanBound(v: unknown, kind: Kind): Bound | undefined {
  return Cat.migrate(v, kind) ?? undefined;
}

/** A saved binding made sound (today's, or as kept before the catalogue: { target: {...} }); null: means nothing. */
export function cleanBinding(v: unknown): Binding | null {
  const o = (v && typeof v === 'object' ? v : {}) as Record<string, any>;
  const input = str(o.input);
  const kind = o.kind === 'knob' || o.kind === 'fader' || o.kind === 'button' ? (o.kind as Kind) : null;
  if (!input || !kind) return null;
  const main = cleanBound(o.fn !== undefined ? { fn: o.fn, map: o.map } : o.target, kind);
  if (!main) return null;
  const b: Binding = { input, name: str(o.name) ?? input, kind, ...main };
  if (o.enc === 'twos' || o.enc === 'offset' || o.enc === 'signbit' || o.enc === 'signbit2') b.enc = o.enc;
  if (o.invert === true) b.invert = true;
  if (kind === 'button') {
    const s = cleanBound(o.second, 'button');
    const d = cleanBound(o.double, 'button');
    if (s) b.second = s;
    if (d) b.double = d;
  }
  const deck = Number(o.deck);
  if (Number.isInteger(deck) && deck > 0 && deck <= DECKS) b.deck = deck;
  const layer = Number(o.layer);
  if (Number.isInteger(layer) && layer > 0 && layer < Cat.LAYERS) b.layer = layer;
  if (str(o.touch)) {
    b.touch = str(o.touch);
    b.touchMode = o.touchMode === 'only' ? 'only' : 'fine';
  }
  if (o.led && typeof o.led === 'object' && str(o.led.when)) {
    const l: LedOut = { when: str(o.led.when, 40)! };
    if (o.led.blink === true) l.blink = true;
    for (const k of ['on', 'off'] as const) if (Number.isFinite(o.led[k])) l[k] = Math.max(0, Math.min(127, Math.round(o.led[k])));
    if (str(o.led.to)) l.to = str(o.led.to);
    b.led = l;
  }
  return b;
}

export function cleanMeter(v: unknown): MeterOut | null {
  const o = (v && typeof v === 'object' ? v : {}) as Record<string, any>;
  const to = str(o.to);
  if (!to || !METER_WHATS.some((w) => w.v === o.what)) return null;
  return { to, name: str(o.name) ?? to, what: o.what, ...(Number.isInteger(o.segments) && o.segments > 0 && o.segments <= 127 ? { segments: o.segments } : {}) };
}

// ---------------------------------------------------------------------------------------------------------------
// Kept

const KEY = 'hl2trx.controllers';

export interface Saved {
  midi: boolean;
  bindings: Binding[];
  meters: MeterOut[];
}

export function clean(j: unknown): Saved {
  const o = (j && typeof j === 'object' ? j : {}) as Partial<Record<keyof Saved, unknown>>;
  const bindings = Array.isArray(o.bindings) ? o.bindings.map(cleanBinding).filter((b): b is Binding => !!b) : [];
  const meters = Array.isArray(o.meters) ? o.meters.map(cleanMeter).filter((m): m is MeterOut => !!m) : [];
  return { midi: !!o.midi, bindings, meters };
}

export function load(): Saved {
  try {
    return clean(JSON.parse(localStorage.getItem(KEY) ?? 'null'));
  } catch {
    return { midi: false, bindings: [], meters: [] };
  }
}

export function save(s: Saved): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (kept for the page) */
  }
}

// ---------------------------------------------------------------------------------------------------------------
// A device's profile: its bindings and meters as a file, to keep, share, or load on another computer (where the
// same controller may have another name: its controls' ids are kept without it)

export const PROFILE_FORMAT = 'hl2trx-controller-profile';

const swapDevice = (id: string, from: string, to: string) => (id.startsWith(`${from}:`) ? `${to}:${id.slice(from.length + 1)}` : id);

/** The device's bindings and meters (`device`: "midi:<name>", "hid:shuttle") as a profile's JSON. */
export function exportProfile(s: Saved, device: string, name: string): string {
  const mine = (id: string | undefined) => !!id && deviceOf(id) === device;
  const kind = device.slice(0, device.indexOf(':'));
  const any = `${kind}:*`;
  const bindings = s.bindings
    .filter((b) => mine(b.input))
    .map((b) => ({
      ...b,
      input: swapDevice(b.input, device, any),
      ...(b.touch ? { touch: swapDevice(b.touch, device, any) } : {}),
      ...(b.led?.to ? { led: { ...b.led, to: swapDevice(b.led.to, device, any) } } : {}),
    }));
  const meters = s.meters.filter((m) => mine(m.to)).map((m) => ({ ...m, to: swapDevice(m.to, device, any) }));
  return JSON.stringify({ format: PROFILE_FORMAT, version: 1, device: name, bindings, meters }, null, 1);
}

/** A profile's bindings and meters for `device`, in place of the ones it had (the rest kept). Throws: not one. */
export function importProfile(s: Saved, device: string, text: string): Saved {
  const j = JSON.parse(text) as Record<string, unknown>;
  if (j?.format !== PROFILE_FORMAT || !Array.isArray(j.bindings)) throw new Error('not a controller profile');
  const kind = device.slice(0, device.indexOf(':'));
  const any = `${kind}:*`;
  const dev = (id: unknown) => (typeof id === 'string' ? swapDevice(id, any, device) : id);
  const bindings = (j.bindings as Record<string, any>[])
    .map((b) => cleanBinding({ ...b, input: dev(b?.input), touch: dev(b?.touch), led: b?.led ? { ...b.led, to: dev(b.led.to) } : undefined }))
    .filter((b): b is Binding => !!b && deviceOf(b.input) === device);
  const meters = (Array.isArray(j.meters) ? j.meters : []).map((m: Record<string, any>) => cleanMeter({ ...m, to: dev(m?.to) })).filter((m: MeterOut | null): m is MeterOut => !!m && deviceOf(m.to) === device);
  return {
    ...s,
    bindings: [...s.bindings.filter((b) => deviceOf(b.input) !== device), ...bindings],
    meters: [...s.meters.filter((m) => deviceOf(m.to) !== device), ...meters],
  };
}

/** The devices the bindings and meters name (for exporting a profile). */
export function devicesIn(s: Saved): string[] {
  return [...new Set([...s.bindings.map((b) => deviceOf(b.input)), ...s.meters.map((m) => deviceOf(m.to))])].filter((d) => d.includes(':'));
}
