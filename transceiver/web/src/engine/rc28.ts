// The Icom RC-28: a USB tuning dial (no detents) with three buttons (TX, F1, F2) and four LEDs (TX red; F1, F2 and
// Link green). A plain USB HID, read through WebHID in the page or by the server where it's plugged in there
// (server/src/ctldev/rc28.rs reads the same reports, and keys its TX button there).
//
// The protocol is the one FlexRC-28 took from a USB capture (github.com/CerberusSolutions/FlexRC-28, README "RC-28
// HID Protocol"), and that sdroxide drives a unit with over WebHID:
//
//   Input, 32 bytes, every 10 ms or so while anything moves: [0] 0x01; [1] dial counts since the last report (about
//     670 a turn); [3] direction, 0x01 clockwise, 0x02 anticlockwise; [5] buttons, active low: bit 0 TX, bit 1 F1,
//     bit 2 F2 (0x07 idle). Or, answering the firmware query: [0x02] then text.
//   Output, 32 bytes: [0x01][LEDs, active low: bit 0 TX, bit 1 F1, bit 2 F2, bit 3 Link (0x0F all off)]; [0x02]
//     asks for the firmware version.
//
// rc28.vectors.json holds those reports and the LED table; the tests here and in Rust read them. No RC-28 has been
// seen by this code. Pure; the page's side is ui/rc28ctl.ts.

import { type Bound, migrate } from './catalogue';
import { LED_WHATS, type LedWhat } from './ecoder';

export const VENDOR = 0x0c26;
export const PRODUCT = 0x001e;
export const HID_FILTER = { vendorId: VENDOR, productId: PRODUCT };

export const REPORT_BYTES = 32;
/** A press held this long is a hold (FlexRC-28's). */
export const HOLD_MS = 600;
export const BLINK_MS = 500;
/** Ten counts a detent (about 67 a turn), as sdroxide has it. */
export const COUNTS_PER_DETENT = 10;
/** The counts gathered and sent at this pace (summed, so none is lost). */
export const DIAL_FLUSH_MS = 50;
export const BUTTONS_IDLE = 0x07;

export type Button = 'ptt' | 'f1' | 'f2';
export const BUTTON_BIT: Record<Button, number> = { ptt: 0, f1: 1, f2: 2 };
export const BUTTONS = Object.keys(BUTTON_BIT) as Button[];
const LED_LINK = 3;

export interface Report {
  speed: number;
  direction: number;
  buttons: number;
}

/** A state report; with report ID 1 taken off by WebHID, one place earlier. */
export function parseReport(b: ArrayLike<number> | null, reportId = 0): Report | null {
  if (!b) return null;
  const off = reportId === 1 ? -1 : 0;
  if (off === 0 && b[0] !== 0x01) return null;
  if (b.length < 6 + off) return null;
  const dir = b[3 + off]!;
  return { speed: b[1 + off]!, direction: dir === 0x01 ? 1 : dir === 0x02 ? -1 : 0, buttons: b[5 + off]! & BUTTONS_IDLE };
}

/** The firmware version, if this is the answer to the query. */
export function parseFirmware(b: ArrayLike<number> | null, reportId = 0): string | null {
  if (!b) return null;
  let start: number;
  if (reportId === 2) start = 0;
  else if (reportId === 0 && b[0] === 0x02) start = 1;
  else return null;
  let s = '';
  for (let i = start; i < b.length && b[i] !== 0; i++) s += String.fromCharCode(b[i]!);
  return s.trim();
}

/** Whole detents out of counts, toward zero, the rest carried (a wiggle nets out). */
export function takeDetents(carry: number): { detents: number; carry: number } {
  const detents = Math.trunc(carry / COUNTS_PER_DETENT) || 0;
  return { detents, carry: carry - detents * COUNTS_PER_DETENT };
}

export interface Lights {
  ptt?: boolean;
  f1?: boolean;
  f2?: boolean;
  link?: boolean;
}

/** The LED byte, active low: 0x0F all off. */
export function ledByte(l: Lights = {}): number {
  let b = 0x0f;
  if (l.ptt) b &= ~(1 << BUTTON_BIT.ptt);
  if (l.f1) b &= ~(1 << BUTTON_BIT.f1);
  if (l.f2) b &= ~(1 << BUTTON_BIT.f2);
  if (l.link) b &= ~(1 << LED_LINK);
  return b;
}

/** The output report for an LED byte (32 bytes, 0x01 first). */
export function ledReport(byte: number): Uint8Array {
  const r = new Uint8Array(REPORT_BYTES);
  r[0] = 0x01;
  r[1] = byte & 0x0f;
  return r;
}
/** The firmware query. */
export function queryReport(): Uint8Array {
  const r = new Uint8Array(REPORT_BYTES);
  r[0] = 0x02;
  return r;
}

export type Ev = { c: 'turn'; detents: number } | { c: 'btn'; b: Button; down: boolean };

/** Button changes between two reports. */
export function buttonEvents(was: number, now: number): Ev[] {
  const out: Ev[] = [];
  for (const b of BUTTONS) {
    const w = (was & (1 << BUTTON_BIT[b])) === 0;
    const n = (now & (1 << BUTTON_BIT[b])) === 0;
    if (w !== n) out.push({ c: 'btn', b, down: n });
  }
  return out;
}

/** Dial counts gathered between flushes. */
export class Dial {
  counts = 0;
  feed(r: Report): void {
    if (r.speed && r.direction) this.counts += r.speed * r.direction;
  }
  /** Whole detents now, the rest kept. */
  take(): number {
    const t = takeDetents(this.counts);
    this.counts = t.carry;
    return t.detents;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// Settings

export type Link = 'connected' | 'blinkdown' | 'on' | 'off';
export interface Settings {
  /** The dial (a knob binding: the frequency by default). */
  dial: Bound;
  invert: boolean;
  /** TX: PTT while held, or on/off a press. */
  ptt: 'hold' | 'toggle';
  /** F1/F2: a tap, and a hold past 600 ms. */
  f1: Bound | null;
  f1Hold: Bound | null;
  f2: Bound | null;
  f2Hold: Bound | null;
  /** What F1's and F2's LEDs show: their binding's state ('fn'), or one of the E-Coder's list. */
  f1Led: LedWhat | 'fn';
  f2Led: LedWhat | 'fn';
  /** Link: lit while connected to a radio (blinking while not), always, or off. */
  link: Link;
  /** A button's LED flips once a press is a hold. */
  holdFlash: boolean;
}

export const DEFAULTS: Settings = {
  dial: { fn: 'tune.vfo', map: { m: 'adjust' } },
  invert: false,
  ptt: 'hold',
  f1: { fn: 'tune.step', map: { m: 'step', by: 1 } },
  f1Hold: { fn: 'rx.lock', map: { m: 'toggle' } },
  f2: { fn: 'split', map: { m: 'toggle' } },
  f2Hold: { fn: 'vfo.swap', map: { m: 'press' } },
  f1Led: 'fn',
  f2Led: 'fn',
  link: 'blinkdown',
  holdFlash: true,
};

const LEDW = new Set<string>(['fn', ...LED_WHATS.map((w) => w.v)]);

export function clean(raw: unknown): Settings {
  const o = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>;
  const btn = (v: unknown, d: Bound | null) => (v === null ? null : v === undefined ? d : (migrate(v, 'button') ?? d));
  return {
    dial: (o.dial !== undefined && migrate(o.dial, 'knob')) || DEFAULTS.dial,
    invert: o.invert === true,
    ptt: o.ptt === 'toggle' ? 'toggle' : 'hold',
    f1: btn(o.f1, DEFAULTS.f1),
    f1Hold: btn(o.f1Hold, DEFAULTS.f1Hold),
    f2: btn(o.f2, DEFAULTS.f2),
    f2Hold: btn(o.f2Hold, DEFAULTS.f2Hold),
    f1Led: typeof o.f1Led === 'string' && LEDW.has(o.f1Led) ? (o.f1Led as LedWhat) : 'fn',
    f2Led: typeof o.f2Led === 'string' && LEDW.has(o.f2Led) ? (o.f2Led as LedWhat) : 'fn',
    link: o.link === 'connected' || o.link === 'on' || o.link === 'off' ? o.link : 'blinkdown',
    holdFlash: o.holdFlash !== false,
  };
}

const KEY = 'hl2trx.rc28';
export function load(): Settings {
  try {
    return clean(JSON.parse(localStorage.getItem(KEY) ?? 'null'));
  } catch {
    return clean(null);
  }
}
export function save(s: Settings): void {
  localStorage.setItem(KEY, JSON.stringify(s));
}

/** The LEDs for this moment: TX red while keyed, F1/F2 as chosen (a held press flips its own), Link as chosen. */
export function lights(s: Settings, st: { keyed: boolean; connected: boolean; f1: boolean; f2: boolean; held: Set<Button>; blinkOn: boolean }): Lights {
  const link = s.link === 'on' || (s.link === 'connected' && st.connected) || (s.link === 'blinkdown' && (st.connected || st.blinkOn));
  const flip = (b: Button, v: boolean) => (s.holdFlash && st.held.has(b) ? !v : v);
  return { ptt: st.keyed, f1: flip('f1', st.f1), f2: flip('f2', st.f2), link };
}
