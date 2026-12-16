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
  /** A knob's other continuous targets (the catalogue's KNOBS). */
  | { t: 'knob'; id: KnobId }
  | { t: 'ptt' }
  /** PTT pressed on, pressed again off (never in CW: the key is held only while pressed). */
  | { t: 'pttToggle' }
  /** The tune carrier on or off. */
  | { t: 'tune' }
  /** The selected receiver's dial locked or unlocked. */
  | { t: 'lock' }
  | { t: 'action'; id: ActionId };

export type KnobId = 'step' | 'rit' | 'afgain' | 'squelch' | 'nr' | 'rfgain' | 'cwspeed' | 'drive';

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

// ---------------------------------------------------------------------------------------------------------------
// The catalogue: everything a control can be bound to, for MIDI, the HID knobs and the E-Coder alike. An entry is
// its target, its label and its category (the picker groups and searches by them). Continuous targets (a knob's
// turn, a fader's place) are carried out by ui/ctltargets.ts knob()/fader(), momentary and toggle ones (a button)
// by its button(); a new entry goes here and its case there (ctltargets.test.ts checks every entry has one).

export interface Entry {
  target: Target;
  label: string;
  category: string;
}

const KNOBS: Entry[] = [
  { target: { t: 'vfo' }, label: 'Tune (the selected receiver, a step a detent)', category: 'Tuning' },
  { target: { t: 'knob', id: 'step' }, label: 'Tuning step size', category: 'Tuning' },
  { target: { t: 'band' }, label: 'Band', category: 'Tuning' },
  { target: { t: 'knob', id: 'rit' }, label: 'RIT offset (10 Hz a detent; turns RIT on)', category: 'Tuning' },
  { target: { t: 'volume' }, label: 'Volume', category: 'Audio' },
  { target: { t: 'knob', id: 'afgain' }, label: "The selected receiver's level (AF gain)", category: 'Audio' },
  { target: { t: 'filter' }, label: 'Filter width', category: 'Receiver' },
  { target: { t: 'knob', id: 'squelch' }, label: 'Squelch threshold (1 dB a detent)', category: 'Receiver' },
  { target: { t: 'knob', id: 'nr' }, label: 'Noise reduction strength', category: 'Receiver' },
  { target: { t: 'knob', id: 'rfgain' }, label: 'RF gain (1 dB a detent; manual)', category: 'Receiver' },
  { target: { t: 'knob', id: 'cwspeed' }, label: 'CW speed (1 WPM a detent)', category: 'Transmit' },
  { target: { t: 'knob', id: 'drive' }, label: 'Drive level (0.5 dB a detent)', category: 'Transmit' },
];

const FADERS: Entry[] = [
  { target: { t: 'volume' }, label: 'Volume', category: 'Audio' },
  { target: { t: 'shuttle' }, label: 'Shuttle (tune on, faster further from the middle)', category: 'Tuning' },
];

const BUTTONS: Entry[] = [
  { target: { t: 'ptt' }, label: 'PTT (hold; CW: the key)', category: 'Transmit' },
  { target: { t: 'pttToggle' }, label: 'PTT on/off (press to talk, press again to stop; not CW)', category: 'Transmit' },
  { target: { t: 'tune' }, label: 'Tune carrier on/off', category: 'Transmit' },
  { target: { t: 'lock' }, label: "Lock the selected receiver's dial on/off", category: 'Tuning' },
];

/** What each kind of control can do, in catalogue order. */
export function targetsFor(kind: Kind): Entry[] {
  if (kind === 'knob') return KNOBS;
  if (kind === 'fader') return FADERS;
  return [...BUTTONS, ...ACTIONS.filter((a) => a.id !== 'help').map((a) => ({ target: { t: 'action', id: a.id } as Target, label: a.label, category: a.group }))];
}

/** A target's one-word key (for lists and comparing). */
export const targetKey = (t: Target): string => (t.t === 'action' ? `action:${t.id}` : t.t === 'knob' ? `knob:${t.id}` : t.t);

export function targetLabel(t: Target): string {
  const k = targetKey(t);
  for (const kind of ['knob', 'fader', 'button'] as Kind[]) {
    const e = targetsFor(kind).find((x) => targetKey(x.target) === k);
    if (e) return e.label.replace(/ \(.*\)$/, '');
  }
  return t.t === 'action' ? t.id : t.t;
}

/** A short name for a keycap: "Band ↑", "Split". */
export function shortLabel(t: Target | null): string {
  if (!t) return '';
  const short: Record<string, string> = {
    ptt: 'PTT', pttToggle: 'PTT ⇅', tune: 'TUNE', lock: 'LOCK', 'action:band.up': 'BAND ↑', 'action:band.down': 'BAND ↓', 'action:mode.next': 'MODE ↑',
    'action:mode.prev': 'MODE ↓', 'action:filter.wider': 'FILT ↑', 'action:filter.narrower': 'FILT ↓', 'action:anf': 'ANF', 'action:nb': 'NB',
    'action:nr': 'NR', 'action:rit.toggle': 'RIT', 'action:rit.clear': 'RIT 0', 'action:split': 'SPLIT', 'action:vfo.swap': 'A/B',
    'action:vfo.copy': 'A→B', 'action:vfo.new': 'VFO B', 'action:mute': 'MUTE', 'action:step.up': 'STEP ↑', 'action:step.down': 'STEP ↓',
    'action:tune.up': 'UP', 'action:tune.down': 'DOWN', 'action:agc.next': 'AGC', 'action:sql': 'SQL', 'action:cw.zero': 'ZERO',
    'action:notch.carrier': 'NOTCH', 'action:vfo.track': 'TRACK', 'action:stereo': 'STEREO',
  };
  const k = targetKey(t);
  if (short[k]) return short[k]!;
  if (t.t === 'action' && t.id.startsWith('rx.')) return `RX ${String.fromCharCode(64 + Number(t.id.slice(3)))}`;
  return targetLabel(t).split(' ').slice(0, 2).join(' ').toUpperCase();
}

export const sameTarget = (a: Target, b: Target) => targetKey(a) === targetKey(b);

/** Whether `t` is in the catalogue for `kind` (a saved binding still means something). */
export function validTarget(t: unknown, kind: Kind): t is Target {
  if (!t || typeof t !== 'object' || typeof (t as Target).t !== 'string') return false;
  return targetsFor(kind).some((e) => sameTarget(e.target, t as Target));
}

/** Entries matching what's typed (label or category, every word), for the picker. */
export function search(list: Entry[], q: string): Entry[] {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return list;
  return list.filter((e) => {
    const s = `${e.label} ${e.category}`.toLowerCase();
    return words.every((w) => s.includes(w));
  });
}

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
