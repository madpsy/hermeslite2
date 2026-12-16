// MIDI from any kind of control surface (DJ controllers, mixers, pad and knob boxes), read the same whether it comes
// from this browser's Web MIDI or from the server computer (whose messages are passed on as they are): notes (pads
// and buttons, with velocity), control changes (buttons, faders, absolute knobs, relative encoders and jog wheels in
// each of the common encodings), 14-bit controls (a CC's MSB 0..31 with its LSB 32..63, NRPN and RPN with data
// entry and increment/decrement), pitch bend (a fader, 14 bits), aftertouch (a value, or ignored), program change (a
// press). One parser a device (it keeps what a 14-bit value or an NRPN needs between messages). And the way back:
// what to send to light a button's LED, set a knob's ring or a meter. Pure; the page's side is ui/ctlctl.ts.

export type Kind = 'knob' | 'fader' | 'button';

/** How a relative control says which way it turned (n a step's size):
 *  twos: +n as n, −n as 128−n (1 / 127); offset: 64±n (65 / 63); signbit: +n as n, −n as 64+n (1 / 65);
 *  signbit2: the other way round, +n as 64+n, −n as n (65 / 1). */
export type Enc = 'twos' | 'offset' | 'signbit' | 'signbit2';
export const ENCS: Enc[] = ['twos', 'offset', 'signbit', 'signbit2'];
export const ENC_NAME: Record<Enc, string> = { twos: '1 / 127', offset: '65 / 63', signbit: '1 / 65', signbit2: '65 / 1' };

export interface Input {
  /** "midi:<device>:cc:<ch>:<n>", ":cc14:", ":nrpn:", ":rpn:", ":note:", ":pb:<ch>", ":at:<ch>", ":pat:<ch>:<n>", ":pc:<ch>:<n>". */
  id: string;
  name: string;
  kind: Kind;
}

export type Event = Input &
  ({ kind: 'knob'; delta: number } | { kind: 'fader'; value: number } | { kind: 'button'; down: boolean; velocity?: number }) & {
    /** Aftertouch: what a pad sends while held, never the control being learned. */
    aux?: boolean;
  };

/** What a control is, as learned or as its binding says. */
export interface Ctl {
  kind: Kind;
  enc?: Enc;
}

/** A relative value as detents (7 bits). */
export function relative(v: number, enc: Enc): number {
  switch (enc) {
    case 'offset':
      return v - 64;
    case 'twos':
      return v < 64 ? v : v - 128;
    case 'signbit':
      return v & 64 ? -(v & 63) : v & 63;
    case 'signbit2':
      return v & 64 ? v & 63 : -(v & 63);
  }
}

/** A 14-bit relative value (NRPN encoders) as detents. */
export function relative14(v: number, enc: Enc): number {
  switch (enc) {
    case 'offset':
      return v - 8192;
    case 'twos':
      return v < 8192 ? v : v - 16384;
    case 'signbit':
      return v & 8192 ? -(v & 8191) : v & 8191;
    case 'signbit2':
      return v & 8192 ? v & 8191 : -(v & 8191);
  }
}

/** What a run of one CC's values (as it was moved, clockwise first for a knob) says it is. Buttons send 0/127 (or
 * 0 and one value); relative knobs send small steps around 64 or 0, the same values again and again; a fader or an
 * absolute knob a sweep of values. */
export function classify(values: number[]): Ctl {
  if (!values.length) return { kind: 'fader' };
  const distinct = new Set(values);
  if (distinct.size <= 2 && values.includes(0) && values.some((v) => v >= 64)) return { kind: 'button' };
  // (a sweep: every value new, one way, in small steps: a fader, wherever it is)
  const mono =
    values.length >= 4 &&
    distinct.size === values.length &&
    values.every((v, i) => i === 0 || (Math.sign(v - values[i - 1]!) === Math.sign(values[1]! - values[0]!) && Math.abs(v - values[i - 1]!) <= 20));
  if (mono) return { kind: 'fader' };
  const first = values[0]!;
  if (values.every((v) => v >= 40 && v <= 88 && v !== 64)) return { kind: 'knob', enc: 'offset' };
  if (values.every((v) => (v >= 1 && v <= 24) || (v >= 104 && v <= 127))) return { kind: 'knob', enc: 'twos' };
  if (values.every((v) => (v >= 1 && v <= 24) || (v >= 65 && v <= 88))) return { kind: 'knob', enc: first < 64 ? 'signbit' : 'signbit2' };
  return { kind: 'fader' };
}

const NRPN_MSB = 99;
const NRPN_LSB = 98;
const RPN_MSB = 101;
const RPN_LSB = 100;
const DATA_MSB = 6;
const DATA_LSB = 38;
const DATA_INC = 96;
const DATA_DEC = 97;

interface ChanState {
  /** The parameter data entry is for: 'nrpn:<n>' or 'rpn:<n>' (null: none chosen, or RPN null). */
  param: string | null;
  pmsb: number;
  plsb: number;
  /** A 14-bit CC's MSB, by CC number; the data entry's MSB. */
  msb: Map<number, number>;
  dmsb: number;
  /** Parameters seen sending a data LSB (wait for it before saying the value). */
  lsbParams: Set<string>;
}

/** One device's MIDI read into events. `ctl(id)` says what a control is (its binding, or what learning made of it);
 * `pair(ch, n)` whether CC n (0..31) and n+32 are one 14-bit control (absent: as seen: an LSB straight after its MSB
 * makes them one). */
export class Parser {
  private ch = new Map<number, ChanState>();
  private lastCc: { ch: number; n: number } | null = null;
  /** CCs found to be 14-bit (an LSB came straight after the MSB). */
  readonly found14 = new Set<string>();

  constructor(
    readonly device: string,
    private ctl: (id: string) => Ctl | undefined = () => undefined,
    private pair?: (ch: number, n: number) => boolean | undefined,
  ) {}

  private st(c: number): ChanState {
    let s = this.ch.get(c);
    if (!s) this.ch.set(c, (s = { param: null, pmsb: 0, plsb: 0, msb: new Map(), dmsb: 0, lsbParams: new Set() }));
    return s;
  }

  private get dev(): string {
    return this.device.replace(/:/g, ' ');
  }

  private is14(c: number, n: number): boolean {
    return this.pair?.(c, n) ?? this.found14.has(`${c}:${n}`);
  }

  /** A message (one, as Web MIDI and midir hand them over) as events (none: what controls don't send). */
  read(data: ArrayLike<number>): Event[] {
    const [st = 0, d1 = 0, d2 = 0] = Array.from(data);
    const type = st & 0xf0;
    const c = (st & 0x0f) + 1;
    const dev = this.dev;
    const name = this.device;
    const was = this.lastCc;
    this.lastCc = null;
    switch (type) {
      case 0x80:
      case 0x90: {
        const down = type === 0x90 && d2 > 0;
        return [{ id: `midi:${dev}:note:${c}:${d1}`, name: `${name} · note ${d1} (ch ${c})`, kind: 'button', down, ...(down ? { velocity: d2 } : {}) }];
      }
      case 0xa0:
        return [{ id: `midi:${dev}:pat:${c}:${d1}`, name: `${name} · aftertouch ${d1} (ch ${c})`, kind: 'fader', value: d2 / 127, aux: true }];
      case 0xd0:
        return [{ id: `midi:${dev}:at:${c}`, name: `${name} · aftertouch (ch ${c})`, kind: 'fader', value: d1 / 127, aux: true }];
      case 0xe0:
        return [{ id: `midi:${dev}:pb:${c}`, name: `${name} · pitch bend (ch ${c})`, kind: 'fader', value: ((d2 << 7) | d1) / 16383 }];
      case 0xc0: {
        const id = `midi:${dev}:pc:${c}:${d1}`;
        const n = `${name} · program ${d1} (ch ${c})`;
        return [
          { id, name: n, kind: 'button', down: true },
          { id, name: n, kind: 'button', down: false },
        ];
      }
      case 0xb0:
        break;
      default:
        return [];
    }
    const s = this.st(c);
    // NRPN / RPN: the parameter chosen, then its data.
    if (d1 === NRPN_MSB || d1 === NRPN_LSB || d1 === RPN_MSB || d1 === RPN_LSB) {
      const nrpn = d1 === NRPN_MSB || d1 === NRPN_LSB;
      if (d1 === NRPN_MSB || d1 === RPN_MSB) s.pmsb = d2;
      else s.plsb = d2;
      const p = (s.pmsb << 7) | s.plsb;
      s.param = !nrpn && p === 0x3fff ? null : `${nrpn ? 'nrpn' : 'rpn'}:${p}`;
      return [];
    }
    if (s.param && (d1 === DATA_MSB || d1 === DATA_LSB || d1 === DATA_INC || d1 === DATA_DEC)) {
      const [kindName, p] = s.param.split(':') as [string, string];
      const id = `midi:${dev}:${kindName}:${c}:${p}`;
      const nm = `${name} · ${kindName.toUpperCase()} ${p} (ch ${c})`;
      if (d1 === DATA_INC || d1 === DATA_DEC) return [{ id, name: nm, kind: 'knob', delta: d1 === DATA_INC ? Math.max(1, d2) : -Math.max(1, d2) }];
      if (d1 === DATA_MSB) {
        s.dmsb = d2;
        // (a parameter that sends its LSB too is said once that comes)
        if (s.lsbParams.has(s.param)) return [];
        return [this.value14(id, nm, d2 << 7)];
      }
      s.lsbParams.add(s.param);
      return [this.value14(id, nm, (s.dmsb << 7) | d2)];
    }
    // A 14-bit CC: its MSB (0..31), then its LSB (32..63).
    if (d1 >= 32 && d1 < 64 && was && was.ch === c && was.n === d1 - 32 && this.pair?.(c, d1 - 32) !== false) this.found14.add(`${c}:${d1 - 32}`);
    if (d1 < 32 && this.is14(c, d1)) {
      s.msb.set(d1, d2);
      this.lastCc = { ch: c, n: d1 };
      return [this.value14(`midi:${dev}:cc14:${c}:${d1}`, `${name} · CC ${d1}/${d1 + 32} (ch ${c})`, d2 << 7)];
    }
    if (d1 >= 32 && d1 < 64 && this.is14(c, d1 - 32)) {
      const n = d1 - 32;
      return [this.value14(`midi:${dev}:cc14:${c}:${n}`, `${name} · CC ${n}/${d1} (ch ${c})`, ((s.msb.get(n) ?? 0) << 7) | d2)];
    }
    this.lastCc = { ch: c, n: d1 };
    const id = `midi:${dev}:cc:${c}:${d1}`;
    const nm = `${name} · CC ${d1} (ch ${c})`;
    const k = this.ctl(id);
    if (k?.kind === 'knob') return [{ id, name: nm, kind: 'knob', delta: relative(d2, k.enc ?? 'twos') }];
    if (k?.kind === 'button') return [{ id, name: nm, kind: 'button', down: d2 >= 64, ...(d2 ? { velocity: d2 } : {}) }];
    return [{ id, name: nm, kind: 'fader', value: d2 / 127 }];
  }

  private value14(id: string, name: string, v: number): Event {
    const k = this.ctl(id);
    if (k?.kind === 'knob') return { id, name, kind: 'knob', delta: relative14(v, k.enc ?? 'offset') };
    if (k?.kind === 'button') return { id, name, kind: 'button', down: v >= 8192 };
    return { id, name, kind: 'fader', value: v / 16383 };
  }
}

/** The first event of a message, for a device parsed afresh each time (no 14-bit or NRPN state kept). */
export function fromMidi(data: ArrayLike<number>, device: string, kindOf: (id: string) => Ctl | undefined): Event | null {
  return new Parser(device, kindOf, () => false).read(data)[0] ?? null;
}

// ---------------------------------------------------------------------------------------------------------------
// Back to the controller: LEDs, rings, meters

/** A control's id taken apart (null: not a MIDI one). */
export function idParts(id: string): { device: string; type: string; ch: number; n: number } | null {
  const m = /^midi:(.*):(note|cc|cc14|nrpn|rpn|pb|at|pat|pc):(\d+)(?::(\d+))?$/.exec(id);
  if (!m) return null;
  return { device: m[1]!, type: m[2]!, ch: Number(m[3]), n: Number(m[4] ?? 0) };
}

const b7 = (v: number) => Math.max(0, Math.min(127, Math.round(v)));

/** The message(s) that put `value` on a control's LED or ring: 0..1 of its range (a note: its velocity, 0 off; a CC:
 * its value; 14-bit: both halves; NRPN: the parameter, then its data; pitch bend: a motor fader). Null: nothing to
 * send it with. */
export function out(id: string, value: number): number[][] | null {
  const p = idParts(id);
  if (!p) return null;
  const c = (p.ch - 1) & 0x0f;
  const v = Math.max(0, Math.min(1, value));
  switch (p.type) {
    case 'note':
      return [[0x90 | c, p.n & 0x7f, b7(v * 127)]];
    case 'cc':
      return [[0xb0 | c, p.n & 0x7f, b7(v * 127)]];
    case 'cc14': {
      const x = Math.round(v * 16383);
      return [
        [0xb0 | c, p.n & 0x1f, x >> 7],
        [0xb0 | c, (p.n & 0x1f) + 32, x & 0x7f],
      ];
    }
    case 'nrpn':
    case 'rpn': {
      const x = Math.round(v * 16383);
      const [hi, lo] = p.type === 'nrpn' ? [NRPN_MSB, NRPN_LSB] : [RPN_MSB, RPN_LSB];
      return [
        [0xb0 | c, hi, (p.n >> 7) & 0x7f],
        [0xb0 | c, lo, p.n & 0x7f],
        [0xb0 | c, DATA_MSB, x >> 7],
        [0xb0 | c, DATA_LSB, x & 0x7f],
      ];
    }
    case 'pb': {
      const x = Math.round(v * 16383);
      return [[0xe0 | c, x & 0x7f, x >> 7]];
    }
    default:
      return null;
  }
}

/** An LED's message: lit or not, with the values the controller wants for each (its velocity or CC value: many
 * controllers take a colour or a brightness there, and a third value to blink by themselves). */
export function led(id: string, lit: boolean, on = 127, off = 0): number[][] | null {
  return out(id, (lit ? b7(on) : b7(off)) / 127);
}

/** A meter's level (`v` in `lo`..`hi`) as 0..1 for out(); `segments` (0: a smooth value) rounds it to a segment. */
export function meterValue(v: number, lo: number, hi: number, segments = 0): number {
  if (!Number.isFinite(v) || hi === lo) return 0;
  const t = Math.max(0, Math.min(1, (v - lo) / (hi - lo)));
  return segments > 0 ? Math.round(t * segments) / segments : t;
}

/** Output messages coalesced per control: only a change goes, at most one every `minMs` per control, the last change
 * kept for its turn (so a meter or a fast-changing ring never floods a controller). */
export class OutLimiter {
  private sent = new Map<string, string>();
  private at = new Map<string, number>();
  private pending = new Map<string, number[][]>();
  constructor(private minMs = 50) {}

  /** `msgs` wanted for `key` now: what to send now (null: nothing now; `due()` later). */
  offer(key: string, msgs: number[][], now: number): number[][] | null {
    const k = JSON.stringify(msgs);
    if (this.sent.get(key) === k) {
      this.pending.delete(key);
      return null;
    }
    if (now - (this.at.get(key) ?? -Infinity) >= this.minMs) {
      this.sent.set(key, k);
      this.at.set(key, now);
      this.pending.delete(key);
      return msgs;
    }
    this.pending.set(key, msgs);
    return null;
  }

  /** What has waited its turn by now. */
  due(now: number): number[][] {
    const outs: number[][] = [];
    for (const [key, msgs] of [...this.pending]) {
      const o = this.offer(key, msgs, now);
      if (o) outs.push(...o);
    }
    return outs;
  }

  get waiting(): boolean {
    return this.pending.size > 0;
  }

  /** A device opened again: everything is sent afresh. */
  reset(): void {
    this.sent.clear();
    this.at.clear();
    this.pending.clear();
  }
}
