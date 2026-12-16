// The ELAD TM-2 (sold before 2021 as the Woodbox Radio TMate 2): a USB tuning console with a large main knob, two
// small push knobs (E1, E2), six function keys, two LEDs (green: in use; red: TUNE LOCK) and a segment LCD with an
// RGB backlight. A plain USB HID, read through WebHID in the page or by the server where it's plugged in there (its
// reports come to the page as they are; server/src/ctldev/tm2.rs reads them the same way).
//
// The protocol is the one github.com/microenh/Tmate2_C drives a unit with (its tmate2/bitfields.h gives the bit of
// every field, under ELAD's segment names; main_layout.c and smeter_layout.c the seven-segment fonts).
// tm2.vectors.json holds reports and frames produced by that code itself, and the tests hold this file to them byte
// for byte (the Rust side reads its input reports too).
//
//   Input, 9 bytes, sent continuously: [0x01] then little-endian u16 main encoder (a position, counting up
//     anticlockwise), u16 E2 (up clockwise), u16 E1 (up clockwise), then 9 bits of buttons, active low: F1..F6,
//     main push, E2 push, E1 push.
//   Output, 43 bytes (report ID 0): every segment, both LEDs, the backlight, the contrast and the main encoder's
//     acceleration. In Tmate2_C's numbering the frame is 45 bytes: byte 0 the report ID, 1..43 the report, and a
//     last field (trans_time) never sent, kept so the offsets read as bitfields.h's.
//
// No TM-2 has been seen by this code: the receive segments are as that project uses them; the transmit ones (tx,
// drv, w, mw_w, mw_m, xit) are only ELAD's names, never seen lit. The TM-2's Display test steps through them so an
// owner can tell. Pure; the page's side is ui/tm2ctl.ts.

import type { Bound } from './catalogue';
import { bound, migrate } from './catalogue';

export const VENDOR = 0x1721;
export const PRODUCT = 0x0614;
export const HID_FILTER = { vendorId: VENDOR, productId: PRODUCT };

export const FRAME_BYTES = 45;
export const OUTPUT_PAYLOAD = 43;
export const INPUT_BYTES = 9;

// name -> [bit offset from the start of the frame, width]. LSB first within a byte, as GCC packs bitfields.h's
// `#pragma pack(1)` bitfields with -mno-ms-bitfields (Tmate2_C's build), which the device reads.
export const FIELDS: Record<string, [number, number]> = {
  lp: [9, 1], rx: [10, 1], tx: [11, 1], s: [12, 1], vfo: [13, 1], nr: [14, 1],
  e1: [15, 1], att: [16, 1], smeter_bar_1: [17, 1], smeter_bar_2: [18, 1], smeter_bar_3: [19, 1], smeter_1: [20, 1],
  a: [21, 1], nb: [22, 1], vol: [23, 1], smeter_line: [24, 1], smeter_9: [25, 1], smeter_7: [26, 1],
  smeter_5: [27, 1], smeter_3: [28, 1], b: [29, 1], an: [30, 1], rfg: [31, 1], main_9l: [32, 4],
  sql: [36, 1], main_9r: [40, 3], underline_9: [43, 1], drv: [44, 1], main_8l: [48, 4], nr2: [52, 1],
  main_8r: [56, 3], underline_8: [59, 1], nb2: [60, 1], main_7l: [64, 4], an2: [68, 1], main_7r: [72, 3],
  underline_7: [75, 1], e2: [76, 1], smeter_10: [77, 1], main_6l: [80, 4], dot1: [84, 1], smeter_plus20: [85, 1],
  main_6r: [88, 3], underline_6: [91, 1], high: [92, 1], smeter_20: [93, 1], main_5l: [96, 4], low: [100, 1],
  main_5r: [104, 3], underline_5: [107, 1], shift: [108, 1], main_4l: [112, 4], rit: [116, 1], main_4r: [120, 3],
  underline_4: [123, 1], xit: [124, 1], main_3l: [128, 4], dot2: [132, 1], smeter_plus40: [133, 1], main_3r: [136, 3],
  underline_3: [139, 1], smeter_40: [141, 1], main_2l: [144, 4], main_2r: [152, 3], underline_2: [155, 1], smeter_plus60: [157, 1],
  main_1l: [160, 4], err: [164, 1], smeter_60: [165, 1], main_1r: [168, 3], underline_1: [171, 1], w_fm: [172, 1],
  w: [173, 1], cw_plus: [176, 1], cw_minus: [177, 1], dig_plus: [178, 1], dig_minus: [179, 1], dsb: [180, 1],
  fm: [181, 1], usb: [182, 1], sam: [183, 1], drm: [184, 1], dig: [185, 1], stereo: [186, 1],
  dbm: [188, 1], cw: [189, 1], lsb: [190, 1], am: [191, 1], hz: [192, 1], smeter_1r: [196, 4],
  smeter_1l: [205, 3], k: [208, 1], smeter_2r: [212, 4], smeter_2l: [221, 3], mw_w: [224, 1], smeter_3r: [228, 4],
  mw_m: [232, 1], smeter_db_minus: [236, 1], smeter_3l: [237, 3], smeter_bar15: [244, 1], smeter_bar14: [245, 1], smeter_bar13: [246, 1],
  smeter_bar12: [247, 1], pre_1: [248, 1], pre_2: [249, 1], smeter_bar8: [252, 1], smeter_bar9: [253, 1], smeter_bar10: [254, 1],
  smeter_bar11: [255, 1], att_2: [256, 1], pre: [257, 1], att_1: [258, 1], smeter_bar7: [260, 1], smeter_bar6: [261, 1],
  smeter_bar5: [262, 1], smeter_bar4: [263, 1], usb_led: [264, 1], lock_led: [265, 1], click: [266, 1], rgb_red: [272, 8],
  rgb_green: [280, 8], rgb_blue: [288, 8], contrast: [296, 8], refresh: [304, 8], encoder_speed1: [312, 8], encoder_speed2: [320, 8],
  encoder_speed3: [328, 8], encoder_trans12: [336, 8], encoder_trans23: [344, 8], trans_time: [352, 8],
};

const MAIN_FONT: [number, number][] = [
  [0b0000, 0b000], [0b0000, 0b010], [0b0001, 0b010], [0b0101, 0b110], [0b1011, 0b101], [0b0001, 0b100], [0b0000, 0b000], [0b0001, 0b000], [0b1101, 0b001], [0b1000, 0b111],
  [0b0111, 0b110], [0b0010, 0b110], [0b0100, 0b000], [0b0010, 0b000], [0b0100, 0b000], [0b0100, 0b010], [0b1101, 0b111], [0b0000, 0b110], [0b1110, 0b011], [0b1010, 0b111],
  [0b0011, 0b110], [0b1011, 0b101], [0b1111, 0b101], [0b0000, 0b111], [0b1111, 0b111], [0b1011, 0b111], [0b0100, 0b000], [0b0100, 0b000], [0b1101, 0b001], [0b1010, 0b000],
  [0b1000, 0b111], [0b0110, 0b111], [0b1111, 0b011], [0b0111, 0b111], [0b1111, 0b100], [0b1110, 0b000], [0b1110, 0b110], [0b1111, 0b001], [0b0111, 0b001], [0b1111, 0b101],
  [0b0111, 0b100], [0b0000, 0b100], [0b1000, 0b110], [0b0111, 0b110], [0b1101, 0b000], [0b0110, 0b100], [0b0110, 0b100], [0b1110, 0b100], [0b0111, 0b011], [0b1110, 0b100],
  [0b0110, 0b000], [0b1011, 0b101], [0b1111, 0b000], [0b1100, 0b100], [0b1100, 0b100], [0b1100, 0b100], [0b0111, 0b110], [0b0011, 0b110], [0b1110, 0b011],
];
const SMETER_FONT: [number, number][] = [
  [0b000, 0b0000], [0b000, 0b0100], [0b100, 0b0100], [0b101, 0b0110], [0b110, 0b1011], [0b100, 0b0010], [0b000, 0b0000], [0b100, 0b0000], [0b101, 0b1001], [0b000, 0b1111],
  [0b111, 0b0110], [0b010, 0b0110], [0b001, 0b0000], [0b010, 0b0000], [0b001, 0b0000], [0b001, 0b0100], [0b101, 0b1111], [0b000, 0b0110], [0b011, 0b1101], [0b010, 0b1111],
  [0b110, 0b0110], [0b110, 0b1011], [0b111, 0b1011], [0b000, 0b1110], [0b111, 0b1111], [0b110, 0b1111], [0b001, 0b0000], [0b001, 0b0000], [0b101, 0b1001], [0b010, 0b0001],
  [0b000, 0b1111], [0b011, 0b1110], [0b111, 0b1101], [0b111, 0b1110], [0b111, 0b0011], [0b011, 0b0001], [0b011, 0b0111], [0b111, 0b1001], [0b111, 0b1000], [0b111, 0b1011],
  [0b111, 0b0010], [0b000, 0b0010], [0b000, 0b0111], [0b111, 0b0110], [0b101, 0b0001], [0b011, 0b0010], [0b011, 0b0010], [0b011, 0b0011], [0b111, 0b1100], [0b011, 0b0011],
  [0b011, 0b0000], [0b110, 0b1011], [0b111, 0b0001], [0b001, 0b0011], [0b001, 0b0011], [0b001, 0b0011], [0b111, 0b0110], [0b110, 0b0110], [0b011, 0b1101],
];

// (fonts for ASCII 32 (' ') to 90 ('Z'), [left, right] as Tmate2_C's tables have them; anything else a space.
//  main digits: left bit0 f, bit1 g, bit2 e, bit3 d; right bit0 a, bit1 b, bit2 c.
//  S-meter digits: left bit0 e, bit1 g, bit2 f; right bit0 d, bit1 c, bit2 b, bit3 a.)

/** The S-meter bar, left to right (Tmate2_C names the first three smeter_bar_1..3, the rest smeter_bar4..15). */
export const BAR_FIELDS = Array.from({ length: 15 }, (_, i) => (i < 3 ? `smeter_bar_${i + 1}` : `smeter_bar${i + 1}`));

/** Main-display digit positions: 1 the rightmost (units), 9 the leftmost. */
export const MAIN_DIGITS = 9;
export const SMETER_DIGITS = 3;

export type Frame = Uint8Array;

export function newFrame(): Frame {
  return new Uint8Array(FRAME_BYTES);
}

export function setField(f: Frame, name: string, value: number): void {
  const d = FIELDS[name];
  if (!d) throw new Error(`no TM-2 field "${name}"`);
  const [offset, width] = d;
  for (let i = 0; i < width; i++) {
    const bit = offset + i;
    const mask = 1 << (bit & 7);
    if ((value >> i) & 1) f[bit >> 3]! |= mask;
    else f[bit >> 3]! &= ~mask;
  }
}

export function getField(f: Frame, name: string): number {
  const [offset, width] = FIELDS[name]!;
  let v = 0;
  for (let i = 0; i < width; i++) {
    const bit = offset + i;
    if (f[bit >> 3]! & (1 << (bit & 7))) v |= 1 << i;
  }
  return v;
}

function glyph(font: [number, number][], ch: string | undefined): [number, number] {
  const i = String(ch || ' ').toUpperCase().charCodeAt(0) - 32;
  return font[i] ?? font[0]!;
}

/** One main-display digit, `pos` 1 (rightmost) .. 9 (leftmost). update_main_digit. */
export function mainDigit(f: Frame, pos: number, ch: string | undefined): void {
  const [l, r] = glyph(MAIN_FONT, ch);
  setField(f, `main_${pos}l`, l);
  setField(f, `main_${pos}r`, r);
}

/** One S-meter digit, `pos` 1 (rightmost) .. 3. update_smeter_digit. */
export function smeterDigit(f: Frame, pos: number, ch: string | undefined): void {
  const [l, r] = glyph(SMETER_FONT, ch);
  setField(f, `smeter_${pos}l`, l);
  setField(f, `smeter_${pos}r`, r);
}

/** A number on the main display, as display_main_number: leading zeros blank, a minus in the ninth place, past nine
 * digits blank. The dots group it as MHz.kHz.Hz (lit for at least 1 000 000 and 1 000: Tmate2_C's "over" would leave
 * exactly 1 MHz without its dot). */
export function displayMainNumber(f: Frame, value: number): void {
  let v = Math.round(Number(value) || 0);
  const blank = v > 999999999;
  mainDigit(f, 9, v < 0 && !blank ? '-' : ' ');
  v = Math.abs(v);
  setField(f, 'dot1', v >= 1000000 && !blank ? 1 : 0);
  setField(f, 'dot2', v >= 1000 && !blank ? 1 : 0);
  for (let i = 0; i < 8; i++) {
    const n = v % 10;
    v = Math.floor(v / 10);
    mainDigit(f, i + 1, (n === 0 && v === 0 && i > 0) || blank ? ' ' : String(n));
  }
}

/** Up to nine characters, right-aligned, dots off. */
export function displayMainText(f: Frame, text: string): void {
  const s = String(text || '').toUpperCase().slice(0, MAIN_DIGITS).padStart(MAIN_DIGITS, ' ');
  setField(f, 'dot1', 0);
  setField(f, 'dot2', 0);
  for (let pos = 1; pos <= MAIN_DIGITS; pos++) mainDigit(f, pos, s[MAIN_DIGITS - pos]);
}

/** The S-meter's three digits, as display_smeter_number: its own minus for negatives, over 999 blank (1000 is
 * Tmate2_C's "nothing"); below −999 clamped. */
export function displaySmeterNumber(f: Frame, value: number): void {
  let v = Math.round(Number(value));
  if (!Number.isFinite(v)) v = 1000;
  if (v < -999) v = -999;
  const blank = v > 999;
  setField(f, 'smeter_db_minus', v < 0 && !blank ? 1 : 0);
  v = Math.abs(v);
  for (let i = 0; i < SMETER_DIGITS; i++) {
    const n = v % 10;
    v = Math.floor(v / 10);
    smeterDigit(f, i + 1, (n === 0 && v === 0 && i > 0) || blank ? ' ' : String(n));
  }
}

/** The printed S-meter scale and its line, as set_smeter_graph. */
export function setSmeterGraph(f: Frame, on: boolean): void {
  for (const n of ['smeter_line', 'smeter_1', 'smeter_3', 'smeter_5', 'smeter_7', 'smeter_9', 'smeter_10', 'smeter_20', 'smeter_40', 'smeter_60']) setField(f, n, on ? 1 : 0);
}

/** S-units, as set_smeter_s: "S" and the plus signs (20/40/60 read +20/+40/+60), "W" off; off: the other way round
 * (the scale a power scale). */
export function setSmeterS(f: Frame, on: boolean): void {
  setField(f, 'w', on ? 0 : 1);
  for (const n of ['s', 'smeter_plus20', 'smeter_plus40', 'smeter_plus60']) setField(f, n, on ? 1 : 0);
}

/** The first `n` of the 15 bar segments lit. */
export function setBars(f: Frame, n: number): void {
  const lit = Math.max(0, Math.min(BAR_FIELDS.length, Math.floor(Number(n) || 0)));
  BAR_FIELDS.forEach((b, i) => setField(f, b, i < lit ? 1 : 0));
}

export function setRgb(f: Frame, r: number, g: number, b: number): void {
  setField(f, 'rgb_red', r & 0xff);
  setField(f, 'rgb_green', g & 0xff);
  setField(f, 'rgb_blue', b & 0xff);
}

/** main_encoder_setup (each a byte: Tmate2_C's 1000 goes out as 232). */
export function encoderSetup(f: Frame, s1: number, s2: number, s3: number, t12: number, t23: number, tt: number): void {
  setField(f, 'encoder_speed1', s1 & 0xff);
  setField(f, 'encoder_speed2', s2 & 0xff);
  setField(f, 'encoder_speed3', s3 & 0xff);
  setField(f, 'encoder_trans12', t12 & 0xff);
  setField(f, 'encoder_trans23', t23 & 0xff);
  setField(f, 'trans_time', tt & 0xff);
}

/** The report as sent: the frame after its report-ID byte (padded to `length` if a longer one is declared). */
export function payload(f: Frame, length = OUTPUT_PAYLOAD): Uint8Array {
  const p = new Uint8Array(Math.max(OUTPUT_PAYLOAD, length | 0));
  p.set(f.subarray(1, 1 + OUTPUT_PAYLOAD));
  return p;
}

export function framesEqual(a: Frame | null, b: Frame | null): boolean {
  if (!a || !b || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

// ---------------------------------------------------------------------------------------------------------------
// Input

export type Button = 'f1' | 'f2' | 'f3' | 'f4' | 'f5' | 'f6' | 'main' | 'e2' | 'e1';
/** Bits as bitfields.h has them (its readme has E1 and E2 the other way; the code is right). */
export const BUTTON_BIT: Record<Button, number> = { f1: 0, f2: 1, f3: 2, f4: 3, f5: 4, f6: 5, main: 6, e2: 7, e1: 8 };
export const BUTTONS = Object.keys(BUTTON_BIT) as Button[];
export const BUTTONS_IDLE = 0x1ff;

export interface Input {
  main: number;
  e1: number;
  e2: number;
  /** The nine button bits, active low. */
  buttons: number;
}

/** An input report: [0x01] then the words and the buttons; with report ID 1 taken off by WebHID, from byte 0. */
export function parseInput(b: ArrayLike<number> | null, reportId = 0): Input | null {
  if (!b) return null;
  let off: number;
  if (reportId === 0) {
    if (b.length < INPUT_BYTES || b[0] !== 0x01) return null;
    off = 1;
  } else {
    if (b.length < INPUT_BYTES - 1) return null;
    off = 0;
  }
  const word = (i: number) => b[off + 2 * i]! | (b[off + 2 * i + 1]! << 8);
  return { main: word(0), e2: word(1), e1: word(2), buttons: (b[off + 6]! | (b[off + 7]! << 8)) & BUTTONS_IDLE };
}

/** How far a 16-bit position moved, the short way round. */
export function encoderDelta(prev: number, now: number): number {
  let d = (now - prev) & 0xffff;
  if (d >= 0x8000) d -= 0x10000;
  return d;
}

export const isDown = (buttons: number, b: Button) => (buttons & (1 << BUTTON_BIT[b])) === 0;

export type Ev = { c: 'turn'; knob: 'main' | 'e1' | 'e2'; delta: number } | { c: 'btn'; b: Button; down: boolean };

/** A report as events against the last one (the main knob clockwise positive, as the others). */
export function events(now: Input, was: Input): Ev[] {
  const out: Ev[] = [];
  for (const k of ['main', 'e1', 'e2'] as const) {
    const d = encoderDelta(was[k], now[k]);
    if (d) out.push({ c: 'turn', knob: k, delta: k === 'main' ? -d : d });
  }
  for (const b of BUTTONS) if (isDown(now.buttons, b) !== isDown(was.buttons, b)) out.push({ c: 'btn', b, down: isDown(now.buttons, b) });
  return out;
}

/** The main display read back as text (a drawing of what's sent): each digit's character (the first in the font
 * with its segments; '?' none), the dots as '.'. */
export function readMain(f: Frame): string {
  let s = '';
  for (let pos = MAIN_DIGITS; pos >= 1; pos--) {
    const l = getField(f, `main_${pos}l`);
    const r = getField(f, `main_${pos}r`);
    const i = MAIN_FONT.findIndex(([a, b]) => a === l && b === r);
    s += i < 0 ? '?' : String.fromCharCode(32 + i);
    if ((pos === 7 && getField(f, 'dot1')) || (pos === 4 && getField(f, 'dot2'))) s += '.';
  }
  return s;
}

/** The S-meter's digits read back likewise (with its minus). */
export function readSmeter(f: Frame): string {
  let s = getField(f, 'smeter_db_minus') ? '-' : '';
  for (let pos = SMETER_DIGITS; pos >= 1; pos--) {
    const l = getField(f, `smeter_${pos}l`);
    const r = getField(f, `smeter_${pos}r`);
    const i = SMETER_FONT.findIndex(([a, b]) => a === l && b === r);
    s += i < 0 ? '?' : String.fromCharCode(32 + i);
  }
  return s;
}
