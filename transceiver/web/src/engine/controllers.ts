// Hardware controllers: MIDI (knobs, faders, buttons: a DJ controller's jog wheel as the VFO knob) and two HID
// tuning knobs (Contour ShuttleXpress/ShuttlePRO, Griffin PowerMate), read as one kind of input, and the operator's
// bindings of them to what they do (kept). Pure here; the page's side is ui/ctlctl.ts.

import { ACTIONS, type ActionId } from './keys';

/** A knob turns (relative), a fader sits somewhere (absolute), a button goes down and up. */
export type Kind = 'knob' | 'fader' | 'button';
/** How a relative MIDI control says which way it turned. */
export type Enc = 'offset' | 'twos' | 'signbit';

export interface Input {
  /** Which control: "midi:<device>:cc:<channel>:<number>", "hid:shuttle:jog", ... */
  id: string;
  /** For people: "Launch Control · CC 21 (ch 1)". */
  name: string;
  kind: Kind;
}

/** What one control did: a knob's detents (+ clockwise), a fader's place (0..1), a button down or up. */
export type Event = Input & ({ kind: 'knob'; delta: number } | { kind: 'fader'; value: number } | { kind: 'button'; down: boolean });

export type Target =
  | { t: 'vfo' }
  /** The shuttle ring: tunes on, faster the further it's turned. */
  | { t: 'shuttle' }
  | { t: 'volume' }
  | { t: 'filter' }
  | { t: 'band' }
  | { t: 'ptt' }
  | { t: 'action'; id: ActionId };

export interface Binding {
  input: string;
  name: string;
  kind: Kind;
  /** A relative MIDI knob's encoding (learned; can be changed). */
  enc?: Enc;
  /** Turn the other way. */
  invert?: boolean;
  target: Target;
}

/** What each kind of control can do. */
export function targetsFor(kind: Kind): { target: Target; label: string }[] {
  if (kind === 'knob')
    return [
      { target: { t: 'vfo' }, label: 'Tune (the selected receiver, a step a detent)' },
      { target: { t: 'volume' }, label: 'Volume' },
      { target: { t: 'filter' }, label: 'Filter width' },
      { target: { t: 'band' }, label: 'Band' },
    ];
  if (kind === 'fader')
    return [
      { target: { t: 'volume' }, label: 'Volume' },
      { target: { t: 'shuttle' }, label: 'Shuttle (tune on, faster further from the middle)' },
    ];
  return [{ target: { t: 'ptt' }, label: 'PTT (hold; CW: the key)' }, ...ACTIONS.filter((a) => a.id !== 'help').map((a) => ({ target: { t: 'action', id: a.id } as Target, label: a.label }))];
}

export function targetLabel(t: Target): string {
  if (t.t === 'action') return ACTIONS.find((a) => a.id === t.id)?.label ?? t.id;
  return { vfo: 'Tune', shuttle: 'Shuttle', volume: 'Volume', filter: 'Filter width', band: 'Band', ptt: 'PTT' }[t.t];
}

export const sameTarget = (a: Target, b: Target) => a.t === b.t && (a.t !== 'action' || (b as { id: ActionId }).id === a.id);

// ---------------------------------------------------------------------------------------------------------------
// MIDI

/** A relative control's value as detents. */
export function relative(v: number, enc: Enc): number {
  switch (enc) {
    case 'offset':
      return v - 64;
    case 'twos':
      return v < 64 ? v : v - 128;
    case 'signbit':
      return v & 64 ? -(v & 63) : v & 63;
  }
}

/** What a run of one CC's values (as a control was moved) says it is. Buttons send 0/127; relative knobs send
 * small steps around 64 (offset) or around 0 (two's complement); anything else is a fader. */
export function classify(values: number[]): { kind: Kind; enc?: Enc } {
  if (!values.length) return { kind: 'fader' };
  if (values.every((v) => v === 0 || v === 127) && values.includes(127)) return { kind: 'button' };
  if (values.every((v) => v >= 56 && v <= 72 && v !== 64)) return { kind: 'knob', enc: 'offset' };
  if (values.every((v) => (v >= 1 && v <= 15) || (v >= 113 && v <= 127))) return { kind: 'knob', enc: 'twos' };
  if (values.every((v) => (v >= 1 && v <= 15) || (v >= 65 && v <= 79))) return { kind: 'knob', enc: 'signbit' };
  return { kind: 'fader' };
}

/** A MIDI message as an event: note on/off as a button, pitch bend as a fader, a control change as its binding (or
 * `learned`) says (unknown: a fader). Null for what controls don't send (clock, sysex, ...). */
export function fromMidi(data: ArrayLike<number>, device: string, kindOf: (id: string) => { kind: Kind; enc?: Enc } | undefined): Event | null {
  const [st = 0, d1 = 0, d2 = 0] = Array.from(data);
  const type = st & 0xf0;
  const ch = (st & 0x0f) + 1;
  const dev = device.replace(/:/g, ' ');
  if (type === 0x90 || type === 0x80) {
    const id = `midi:${dev}:note:${ch}:${d1}`;
    return { id, name: `${device} · note ${d1} (ch ${ch})`, kind: 'button', down: type === 0x90 && d2 > 0 };
  }
  if (type === 0xe0) {
    const id = `midi:${dev}:pb:${ch}`;
    return { id, name: `${device} · pitch bend (ch ${ch})`, kind: 'fader', value: ((d2 << 7) | d1) / 16383 };
  }
  if (type === 0xb0) {
    const id = `midi:${dev}:cc:${ch}:${d1}`;
    const name = `${device} · CC ${d1} (ch ${ch})`;
    const k = kindOf(id);
    if (k?.kind === 'knob') return { id, name, kind: 'knob', delta: relative(d2, k.enc ?? 'twos') };
    if (k?.kind === 'button') return { id, name, kind: 'button', down: d2 >= 64 };
    return { id, name, kind: 'fader', value: d2 / 127 };
  }
  return null;
}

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

/** A report from a known HID knob as events (`s`: what the last one said, updated). */
export function fromHid(vendorId: number, productId: number, b: Uint8Array, s: HidState): Event[] {
  const out: Event[] = [];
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

/** Bindings a known HID knob starts with (until the operator changes them). */
export function hidDefaults(vendorId: number): Binding[] {
  if (vendorId === 0x077d)
    return [
      { input: 'hid:powermate:knob', name: 'PowerMate · knob', kind: 'knob', target: { t: 'vfo' } },
      { input: 'hid:powermate:btn', name: 'PowerMate · press', kind: 'button', target: { t: 'action', id: 'step.up' } },
    ];
  if (vendorId === 0x0b33) {
    const b = (n: number, id: ActionId): Binding => ({ input: `hid:shuttle:btn${n}`, name: `Shuttle · button ${n}`, kind: 'button', target: { t: 'action', id } });
    return [
      { input: 'hid:shuttle:jog', name: 'Shuttle · jog wheel', kind: 'knob', target: { t: 'vfo' } },
      { input: 'hid:shuttle:ring', name: 'Shuttle · shuttle ring', kind: 'fader', target: { t: 'shuttle' } },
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
// Kept

const KEY = 'hl2trx.controllers';

export interface Saved {
  midi: boolean;
  bindings: Binding[];
}

export function load(): Saved {
  try {
    const j = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<Saved> | null;
    const bindings = Array.isArray(j?.bindings) ? j.bindings.filter((b) => typeof b?.input === 'string' && b.target && typeof b.target.t === 'string') : [];
    return { midi: !!j?.midi, bindings };
  } catch {
    return { midi: false, bindings: [] };
  }
}

export function save(s: Saved): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (kept for the page) */
  }
}

/** The bindings with `b` in place of any other of its input. */
export function bind(list: Binding[], b: Binding): Binding[] {
  return [...list.filter((x) => x.input !== b.input), b];
}
