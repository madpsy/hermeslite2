// The Expert Electronics E-Coder panel: a VFO dial, three detented knobs (each pushes), 14 keys, a footswitch and a
// paddle jack; three LEDs, the dial's ring and a backlight. Read through WebHID in the page, or by the server where
// it's plugged in there (its reports come to the page as they are; server/src/ctldev/ecoder.rs reads them the same
// way, the test vectors in ecoder.vectors.json are both's). Pure here; the page's side is ui/ecoderctl.ts.
//
// Its input report (17 bytes, no report ID, ~500 a second): byte 0 always 0xff; bytes 1..3 a 24-bit word of switches
// (bits 1..14 the keys, 16..18 the knobs' pushes, 19 the footswitch, 20 the paddle's dash, 21 its dot); byte 13 the
// dial's pulses since the last report (signed, 256 a turn, + clockwise); bytes 14..16 the knobs' detents (signed).
// Its output report (1 byte): the LEDs and the backlight (OUT). It is never asked for a feature report: one wedged it.

import { type Bound, bound, migrate } from './catalogue';
import type { Family } from './tuning';

export const VENDOR = 0x1fc9;
export const PRODUCT = 0x0003;
export const HID_FILTER = { vendorId: VENDOR, productId: PRODUCT, usagePage: 0xff00 };
export const REPORT_LEN = 17;

/** The output byte's bits. */
export const OUT = { green: 0x01, orange: 0x02, red: 0x04, dial: 0x08, backlight: 0x10 } as const;
export type Led = 'green' | 'red' | 'orange' | 'dial';
export const LEDS: Led[] = ['green', 'red', 'orange', 'dial'];

/** The switch word's bits. */
export const BIT = {
  key: (n: number) => 1 << n,
  push: (i: number) => 1 << (16 + i),
  foot: 1 << 19,
  dash: 1 << 20,
  dot: 1 << 21,
} as const;
export const KEYS = 14;

export interface Report {
  /** The switches (BIT). */
  word: number;
  /** The dial's pulses (+ clockwise). */
  dial: number;
  /** The knobs' detents: left, middle, right. */
  knobs: [number, number, number];
}

const s8 = (v: number) => ((v & 0xff) << 24) >> 24;

/** An input report read (null: not one of its reports). */
export function parse(b: ArrayLike<number>): Report | null {
  if (b.length < REPORT_LEN) return null;
  return { word: (b[1]! | (b[2]! << 8) | (b[3]! << 16)) >>> 0, dial: s8(b[13]!), knobs: [s8(b[14]!), s8(b[15]!), s8(b[16]!)] };
}

/** What a control did. Keys 1..14; knobs and pushes 0..2 (left, middle, right). */
export type Ev =
  | { c: 'dial'; delta: number }
  | { c: 'knob'; i: number; delta: number }
  | { c: 'key'; n: number; down: boolean }
  | { c: 'push'; i: number; down: boolean }
  | { c: 'foot'; down: boolean }
  | { c: 'paddle'; p: 'dot' | 'dash'; down: boolean };

/** A report as events, against the switches the last one had. */
export function events(r: Report, was: number): Ev[] {
  const out: Ev[] = [];
  if (r.dial) out.push({ c: 'dial', delta: r.dial });
  r.knobs.forEach((d, i) => d && out.push({ c: 'knob', i, delta: d }));
  const ch = (r.word ^ was) >>> 0;
  if (!ch) return out;
  for (let n = 1; n <= KEYS; n++) if (ch & BIT.key(n)) out.push({ c: 'key', n, down: !!(r.word & BIT.key(n)) });
  for (let i = 0; i < 3; i++) if (ch & BIT.push(i)) out.push({ c: 'push', i, down: !!(r.word & BIT.push(i)) });
  if (ch & BIT.foot) out.push({ c: 'foot', down: !!(r.word & BIT.foot) });
  if (ch & BIT.dot) out.push({ c: 'paddle', p: 'dot', down: !!(r.word & BIT.dot) });
  if (ch & BIT.dash) out.push({ c: 'paddle', p: 'dash', down: !!(r.word & BIT.dash) });
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// Settings (kept with the session's, as every setting is)

export type DialRate = 'auto' | 'hz' | 'step';
export type Accel = 'off' | 'low' | 'high';
export type PaddleMode = 'iambicA' | 'iambicB' | 'straight';
export type Backlight = 'off' | 'on' | 'connected' | 'visible';
export type LedWhat =
  | 'off'
  | 'on'
  | 'connected'
  | 'tx'
  | 'split'
  | 'rit'
  | 'xit'
  | 'splitrit'
  | 'vox'
  | 'tuning'
  | 'amp'
  | 'fault'
  | 'cat'
  | 'mute'
  | 'lock'
  | 'recording'
  | 'ftrun'
  | 'cw'
  | 'shift'
  | 'second1'
  | 'second2'
  | 'second3';

export const LED_WHATS: { v: LedWhat; label: string }[] = [
  { v: 'off', label: 'Off' },
  { v: 'on', label: 'On' },
  { v: 'connected', label: 'Receiving (connected to a radio)' },
  { v: 'tx', label: 'Transmitting' },
  { v: 'split', label: 'Split' },
  { v: 'rit', label: 'RIT on' },
  { v: 'xit', label: 'XIT on' },
  { v: 'splitrit', label: 'Split or RIT on' },
  { v: 'vox', label: 'VOX on' },
  { v: 'tuning', label: 'Tuning (the ATU or the tune carrier)' },
  { v: 'amp', label: 'Amplifier in operate' },
  { v: 'fault', label: 'SWR or amplifier fault' },
  { v: 'cat', label: 'A CAT program connected' },
  { v: 'mute', label: 'The selected receiver muted' },
  { v: 'lock', label: "The selected receiver's dial locked" },
  { v: 'recording', label: 'Recording' },
  { v: 'ftrun', label: 'FT8 run mode active' },
  { v: 'cw', label: 'CW being sent' },
  { v: 'shift', label: 'Shift held' },
  { v: 'second1', label: "The left knob's second function" },
  { v: 'second2', label: "The middle knob's second function" },
  { v: 'second3', label: "The right knob's second function" },
];

export interface DialCfg {
  /** auto: by the mode (SSB ≈1 kHz a turn, CW ≈250 Hz); hz: `hz` a pulse; step: the receiver's step every `pulses`. */
  rate: DialRate;
  hz: number;
  pulses: number;
  accel: Accel;
  invert: boolean;
}
export interface KnobCfg {
  a: Bound;
  /** The second function (push switches to it, when `switches`). */
  b: Bound;
  /** The push switches the knob between a and b (else it does `push`). */
  switches: boolean;
  push: Bound | null;
  invert: boolean;
}
export interface KeyCfg {
  a: Bound | null;
  /** With Shift held. */
  b: Bound | null;
  /** Held past 600 ms: this instead (absent: nothing more). */
  hold?: Bound | null;
  /** What's printed on the key's paper insert, shown in place of the binding ('': the binding's short name). */
  label: string;
}
export interface LedCfg {
  what: LedWhat;
  blink: boolean;
}
export interface Settings {
  dial: DialCfg;
  knobs: KnobCfg[];
  keys: KeyCfg[];
  /** The key that is Shift (1..14; 0: none). */
  shift: number;
  leds: Record<Led, LedCfg>;
  backlight: Backlight;
  /** The footswitch: PTT held, toggled, an action; null: nothing. */
  foot: Bound | null;
  paddle: { mode: PaddleMode; swap: boolean };
}

const act = (id: string) => bound(id, 'button')!;
const knob = (id: string) => bound(id, 'knob')!;
/** The keys as the panel comes, by its own inserts: BAND UP, MODE UP, FILTER UP, ANF, NB1; BAND DWN, MODE DWN,
 * FILTER DWN, RIT, SPLIT; then TX PLAY (here a larger step), VFO A/B, MUTE, LOCK. */
const KEY_DEFAULTS: (Bound | null)[] = [
  act('band.up'),
  act('mode.next'),
  act('filter.wider'),
  act('anf'),
  act('nb'),
  act('band.down'),
  act('mode.prev'),
  act('filter.narrower'),
  act('rit.toggle'),
  act('split'),
  act('step.up'),
  act('vfo.swap'),
  { fn: 'rx.lock', map: { m: 'toggle' } },
  act('mute'),
];

export function defaults(): Settings {
  return {
    dial: { rate: 'auto', hz: 4, pulses: 8, accel: 'low', invert: false },
    knobs: [
      { a: knob('audio.volume'), b: knob('rx.squelch'), switches: true, push: null, invert: false },
      { a: knob('rx.width'), b: knob('rx.rit'), switches: true, push: null, invert: false },
      { a: knob('tune.step'), b: knob('rx.rfgain'), switches: true, push: null, invert: false },
    ],
    keys: KEY_DEFAULTS.map((a) => ({ a, b: null, label: '' })),
    shift: 0,
    leds: { green: { what: 'connected', blink: false }, red: { what: 'tx', blink: false }, orange: { what: 'splitrit', blink: false }, dial: { what: 'connected', blink: false } },
    backlight: 'connected',
    foot: { fn: 'tx.ptt', map: { m: 'hold' } },
    paddle: { mode: 'iambicB', swap: false },
  };
}

const oneOf = <T extends string>(v: unknown, list: readonly T[], d: T): T => (list.includes(v as T) ? (v as T) : d);
const num = (v: unknown, lo: number, hi: number, d: number) => {
  const n = Number(v);
  return v !== null && v !== '' && Number.isFinite(n) ? Math.min(hi, Math.max(lo, Math.round(n))) : d;
};
const bool = (v: unknown, d: boolean) => (typeof v === 'boolean' ? v : d);

/** Saved settings made sound: anything missing or wrong is the default. */
export function clean(j: unknown): Settings {
  const d = defaults();
  const o = (j && typeof j === 'object' ? j : {}) as Record<string, any>;
  const dl = o.dial ?? {};
  const dial: DialCfg = {
    rate: oneOf(dl.rate, ['auto', 'hz', 'step'] as const, d.dial.rate),
    hz: num(dl.hz, 1, 1000, d.dial.hz),
    pulses: num(dl.pulses, 1, 64, d.dial.pulses),
    accel: oneOf(dl.accel, ['off', 'low', 'high'] as const, d.dial.accel),
    invert: bool(dl.invert, d.dial.invert),
  };
  const knobs = d.knobs.map((k, i) => {
    const s = (Array.isArray(o.knobs) ? o.knobs[i] : null) ?? {};
    return {
      a: migrate(s.a, 'knob') ?? k.a,
      b: migrate(s.b, 'knob') ?? k.b,
      switches: bool(s.switches, k.switches),
      push: s.push === null ? null : (migrate(s.push, 'button') ?? k.push),
      invert: bool(s.invert, k.invert),
    };
  });
  const keys = d.keys.map((k, i) => {
    const s = (Array.isArray(o.keys) ? o.keys[i] : null) ?? {};
    return {
      a: s.a === null ? null : (migrate(s.a, 'button') ?? k.a),
      b: migrate(s.b, 'button'),
      ...(migrate(s.hold, 'button') ? { hold: migrate(s.hold, 'button') } : {}),
      label: typeof s.label === 'string' ? s.label.slice(0, 12) : '',
    };
  });
  const whats = LED_WHATS.map((w) => w.v);
  const leds = Object.fromEntries(
    LEDS.map((l) => {
      const s = o.leds?.[l] ?? {};
      return [l, { what: oneOf(s.what, whats, d.leds[l].what), blink: bool(s.blink, d.leds[l].blink) }];
    }),
  ) as Record<Led, LedCfg>;
  return {
    dial,
    knobs,
    keys,
    shift: num(o.shift, 0, KEYS, d.shift),
    leds,
    backlight: oneOf(o.backlight, ['off', 'on', 'connected', 'visible'] as const, d.backlight),
    foot: o.foot === null ? null : (migrate(o.foot, 'button') ?? d.foot),
    paddle: { mode: oneOf(o.paddle?.mode, ['iambicA', 'iambicB', 'straight'] as const, d.paddle.mode), swap: bool(o.paddle?.swap, d.paddle.swap) },
  };
}

const KEY = 'hl2trx.ecoder';

export function load(): Settings {
  try {
    return clean(JSON.parse(localStorage.getItem(KEY) ?? 'null'));
  } catch {
    return defaults();
  }
}

export function save(s: Settings): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (kept for the page) */
  }
}

/** The footswitch as the server keys it (CtlKeyer.foot): 1 PTT held, 2 toggled, 0 the page's (sent on). */
export const footCode = (f: Bound | null): number => (f?.fn === 'tx.ptt' ? (f.map.m === 'toggle' ? 2 : 1) : 0);

// ---------------------------------------------------------------------------------------------------------------
// The dial

/** Hz a pulse by the mode, for 'auto': SSB 4 (≈1 kHz a turn), CW 1 (≈250 Hz), AM 20, FM 50. */
export const AUTO_HZ: Record<Family, number> = { ssb: 4, cw: 1, am: 20, fm: 50 };

/** How much further a fast spin tunes: 1 slow; low: from 200 pulses a second (≈¾ turn) up to 4×; high: from 100 up
 * to 10×. */
export function accelFactor(pulsesPerS: number, a: Accel): number {
  if (a === 'off') return 1;
  const [from, max] = a === 'low' ? [200, 4] : [100, 10];
  return Math.min(max, 1 + Math.max(0, pulsesPerS - from) / from);
}

/** The dial turned into tuning: Hz to move by, or steps of the receiver's step, as the settings say. Keeps the
 * fractions between reports, and how fast it's spinning. */
export class Dial {
  private frac = 0;
  private rate = 0;
  private at = -Infinity;

  turn(pulses: number, now: number, cfg: DialCfg, fam: Family): { hz: number } | { steps: number } {
    const p = cfg.invert ? -pulses : pulses;
    // (the speed: smoothed over reports; a pause of a tenth of a second starts slow again)
    const dt = now - this.at;
    this.at = now;
    const inst = dt > 100 ? 0 : (Math.abs(p) * 1000) / Math.max(5, dt);
    this.rate = dt > 100 ? inst : 0.6 * this.rate + 0.4 * inst;
    const f = p * accelFactor(this.rate, cfg.accel);
    if (cfg.rate === 'step') {
      this.frac += f / cfg.pulses;
      const n = Math.trunc(this.frac);
      this.frac -= n;
      return { steps: n };
    }
    this.frac += f * (cfg.rate === 'hz' ? cfg.hz : AUTO_HZ[fam]);
    const hz = Math.trunc(this.frac);
    this.frac -= hz;
    return { hz };
  }

  reset(): void {
    this.frac = 0;
    this.rate = 0;
    this.at = -Infinity;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The LEDs and the backlight

/** The page's states the LEDs can show. */
export interface Lit {
  connected: boolean;
  visible: boolean;
  tx: boolean;
  split: boolean;
  rit: boolean;
  xit: boolean;
  vox: boolean;
  tuning: boolean;
  amp: boolean;
  fault: boolean;
  cat: boolean;
  mute: boolean;
  lock: boolean;
  recording: boolean;
  ftrun: boolean;
  cw: boolean;
  shift: boolean;
  second: [boolean, boolean, boolean];
}

export const UNLIT: Lit = {
  connected: false,
  visible: false,
  tx: false,
  split: false,
  rit: false,
  xit: false,
  vox: false,
  tuning: false,
  amp: false,
  fault: false,
  cat: false,
  mute: false,
  lock: false,
  recording: false,
  ftrun: false,
  cw: false,
  shift: false,
  second: [false, false, false],
};

export function shows(w: LedWhat, s: Lit): boolean {
  switch (w) {
    case 'off':
      return false;
    case 'on':
      return true;
    case 'splitrit':
      return s.split || s.rit;
    case 'second1':
    case 'second2':
    case 'second3':
      return s.second[Number(w.slice(6)) - 1]!;
    default:
      return s[w];
  }
}

/** The output byte: each LED as its setting says (blinking ones lit in the `blink` half of the cycle), the backlight. */
export function outBits(cfg: Settings, s: Lit, blink: boolean): number {
  let b = 0;
  for (const l of LEDS) {
    const c = cfg.leds[l];
    if (shows(c.what, s) && (!c.blink || blink)) b |= OUT[l];
  }
  const bl = cfg.backlight === 'on' || (cfg.backlight === 'connected' && s.connected) || (cfg.backlight === 'visible' && s.visible);
  if (bl) b |= OUT.backlight;
  return b;
}

/** Whether any LED blinks now (the blink's timer runs only then). */
export const blinking = (cfg: Settings, s: Lit) => LEDS.some((l) => cfg.leds[l].blink && shows(cfg.leds[l].what, s));

/** Output reports coalesced: only a change goes, at most one every `minMs` (the last change waits its turn). */
export class OutQueue {
  private sent: number | null = null;
  private at = -Infinity;
  private pending: number | null = null;
  constructor(private minMs = 50) {}

  /** `bits` wanted now: what to send now (null: nothing now; `wait()` says when to ask `due()`). */
  offer(bits: number, now: number): number | null {
    if (bits === this.sent) {
      this.pending = null;
      return null;
    }
    if (now - this.at >= this.minMs) {
      this.sent = bits;
      this.at = now;
      this.pending = null;
      return bits;
    }
    this.pending = bits;
    return null;
  }

  /** Ms until the waiting change may go (null: none waiting). */
  wait(now: number): number | null {
    return this.pending === null ? null : Math.max(0, this.minMs - (now - this.at));
  }

  due(now: number): number | null {
    const p = this.pending;
    return p === null ? null : this.offer(p, now);
  }

  /** A new device (or the same opened again): the next offer goes whatever was sent before. */
  reset(): void {
    this.sent = null;
    this.at = -Infinity;
    this.pending = null;
  }

  get last(): number | null {
    return this.sent;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// What the page drew last: the drawing in the Controllers window follows it (subscribed only while it's open)

export interface LiveState {
  word: number;
  /** Each knob's detents turned since the page opened (the pointer's angle), and its last move. */
  knobs: [number, number, number];
  last: { i: number; delta: number; at: number } | null;
  /** The dial's pulses turned (its angle: 256 a turn), and the Hz it tuned in its last spin. */
  dial: number;
  tuned: { hz: number; at: number } | null;
  /** The output byte as the panel shows it now. */
  out: number;
  source: 'browser' | 'server' | null;
}

export class Live {
  s: LiveState = { word: 0, knobs: [0, 0, 0], last: null, dial: 0, tuned: null, out: 0, source: null };
  private subs = new Set<() => void>();

  private emit(): void {
    for (const f of this.subs) f();
  }

  /** A report's events (the switches as they are now) from either source. */
  feed(word: number, evs: Ev[], source: 'browser' | 'server', now: number): void {
    if (!evs.length && word === this.s.word && source === this.s.source) return;
    const knobs = [...this.s.knobs] as [number, number, number];
    let { dial, last, tuned } = this.s;
    for (const e of evs) {
      if (e.c === 'knob') {
        knobs[e.i] = knobs[e.i]! + e.delta;
        last = { i: e.i, delta: last && last.i === e.i && now - last.at < 1000 ? last.delta + e.delta : e.delta, at: now };
      } else if (e.c === 'dial') {
        dial += e.delta;
        if (tuned && now - tuned.at > 1500) tuned = null;
      }
    }
    this.s = { ...this.s, word, knobs, dial, last, tuned, source };
    this.emit();
  }

  /** The dial tuned `hz` (summed over a spin). */
  tune(hz: number, now: number): void {
    const t = this.s.tuned;
    this.s = { ...this.s, tuned: { hz: (t && now - t.at < 1500 ? t.hz : 0) + hz, at: now } };
    this.emit();
  }

  output(bits: number): void {
    if (bits === this.s.out) return;
    this.s = { ...this.s, out: bits };
    this.emit();
  }

  /** The device went: nothing held. */
  gone(): void {
    this.s = { ...this.s, word: 0, source: null, out: 0 };
    this.emit();
  }

  subscribe(f: () => void): () => void {
    this.subs.add(f);
    return () => void this.subs.delete(f);
  }

  get watched(): boolean {
    return this.subs.size > 0;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The drawing's layout (front on): what each part is, where, and what lights it

export type Part = { k: 'key'; n: number } | { k: 'knob'; i: number } | { k: 'dial' } | { k: 'led'; l: Led } | { k: 'foot' } | { k: 'paddle' } | { k: 'backlight' };

export const partId = (p: Part): string => (p.k === 'key' ? `key${p.n}` : p.k === 'knob' ? `knob${p.i}` : p.k === 'led' ? `led-${p.l}` : p.k);

/** The drawing's size, and where each part sits (centres; keys are KEY_W square). */
export const PANEL = { w: 400, h: 410 };
export const KEY_W = 46;
const KX = (i: number) => 64 + i * 68;
export const KEY_AT: Record<number, { x: number; y: number }> = {
  ...Object.fromEntries([1, 2, 3, 4, 5].map((n) => [n, { x: KX(n - 1), y: 122 }])),
  ...Object.fromEntries([6, 7, 8, 9, 10].map((n) => [n, { x: KX(n - 6), y: 178 }])),
  11: { x: KX(0), y: 234 },
  12: { x: KX(4), y: 234 },
  // 13 under 11, below left of the dial (LOCK on the maker's inserts); 14 under 12, right of the dial (MUTE): level.
  13: { x: KX(0), y: 344 },
  14: { x: KX(4), y: 344 },
};
export const KNOB_AT = [
  { x: 110, y: 62 },
  { x: 200, y: 62 },
  { x: 290, y: 62 },
];
/** Each knob's LED, above it. */
export const LED_AT: Record<Exclude<Led, 'dial'>, { x: number; y: number }> = { green: { x: 110, y: 26 }, red: { x: 200, y: 26 }, orange: { x: 290, y: 26 } };
export const LED_COLOUR: Record<Led, string> = { green: '#3ddc84', red: '#ff4d4d', orange: '#ffa630', dial: '#3ddc84' };
export const DIAL_AT = { x: 200, y: 300, r: 72 };

/** Whether a part shows pressed (a key, a knob's push, the footswitch, either paddle contact) in `word`. */
export function pressed(p: Part, word: number): boolean {
  switch (p.k) {
    case 'key':
      return !!(word & BIT.key(p.n));
    case 'knob':
      return !!(word & BIT.push(p.i));
    case 'foot':
      return !!(word & BIT.foot);
    case 'paddle':
      return !!(word & (BIT.dot | BIT.dash));
    default:
      return false;
  }
}

/** Whether a light is on in the output byte. */
export function lightOn(p: Part, out: number): boolean {
  if (p.k === 'led') return !!(out & OUT[p.l]);
  if (p.k === 'dial') return !!(out & OUT.dial);
  if (p.k === 'backlight') return !!(out & OUT.backlight);
  return false;
}
