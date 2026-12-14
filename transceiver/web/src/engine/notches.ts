// Manual notches: the operator's list for a receiver (absolute frequencies, so they stay on a carrier while tuning),
// the master switch and the automatic notch, and the editing rules the panadapter and the panels share.

import { Mode } from '../wire/gen/control_pb';

export interface NotchItem {
  /** Absolute Hz. */
  hz: number;
  /** −3 dB width, Hz. */
  width: number;
  on: boolean;
}

export interface NotchState {
  on: boolean;
  anf: boolean;
  list: NotchItem[];
}

export const NOTCH_MAX = 16;
export const WIDTH_MIN = 10;
export const WIDTH_MAX = 3000;

/** A new notch's width: narrow for a carrier in CW (where the wanted signal is close by), wider in voice modes. */
export function defaultWidth(mode: Mode | undefined): number {
  return mode === Mode.CWU || mode === Mode.CWL ? 25 : 60;
}

export function clampWidth(w: number): number {
  return Math.round(Math.max(WIDTH_MIN, Math.min(WIDTH_MAX, w)));
}

/** The notch already covering `hz` (within half its width, or 10 Hz), or -1. */
export function covering(list: NotchItem[], hz: number): number {
  return list.findIndex((n) => Math.abs(n.hz - hz) <= Math.max(10, n.width / 2));
}

/** Add one at `hz`: null if one already covers it or the list is full (the caller says why). */
export function add(list: NotchItem[], hz: number, width: number): NotchItem[] | null {
  if (list.length >= NOTCH_MAX || covering(list, hz) >= 0) return null;
  return [...list, { hz: Math.round(hz), width: clampWidth(width), on: true }];
}

export function move(list: NotchItem[], i: number, hz: number): NotchItem[] {
  return list.map((n, k) => (k === i ? { ...n, hz: Math.round(hz) } : n));
}

export function remove(list: NotchItem[], i: number): NotchItem[] {
  return list.filter((_, k) => k !== i);
}

export function setWidth(list: NotchItem[], i: number, w: number): NotchItem[] {
  return list.map((n, k) => (k === i ? { ...n, width: clampWidth(w) } : n));
}

export function toggle(list: NotchItem[], i: number): NotchItem[] {
  return list.map((n, k) => (k === i ? { ...n, on: !n.on } : n));
}

/** One wheel or key step wider (dir > 0) or narrower: about 25 % a step, on round numbers (5 Hz under 100, 10 under
 * 500, then 50). */
export function widthStep(w: number, dir: number): number {
  const raw = dir > 0 ? Math.max(w * 1.25, w + 5) : Math.min(w / 1.25, w - 5);
  const q = raw < 100 ? 5 : raw < 500 ? 10 : 50;
  return clampWidth(Math.round(raw / q) * q);
}

/** The notch under pixel x (view from f0, hzpp Hz a pixel): within its drawn width or `slop` px of its centre, the
 * nearest; -1 for none. */
export function notchAt(x: number, f0: number, hzpp: number, list: NotchItem[], slop: number): number {
  let best = -1;
  let d = Infinity;
  list.forEach((n, i) => {
    const dx = Math.abs((n.hz - f0) / hzpp - x);
    if (dx <= Math.max(slop, n.width / 2 / hzpp) && dx < d) {
      d = dx;
      best = i;
    }
  });
  return best;
}

/** From the receiver's parameters (absent: none). */
export function fromWire(p: { on?: boolean; anf?: boolean; list?: { freqMhz?: bigint; widthHz?: number; on?: boolean }[] } | undefined): NotchState {
  return {
    on: !!p?.on,
    anf: !!p?.anf,
    list: (p?.list ?? []).map((n) => ({ hz: Number(n.freqMhz ?? 0n) / 1000, width: n.widthHz || 100, on: !!n.on })),
  };
}

export function toWire(s: NotchState) {
  return {
    on: s.on,
    anf: s.anf,
    list: s.list.map((n) => ({ freqMhz: BigInt(Math.round(n.hz * 1000)), widthHz: clampWidth(n.width), on: n.on })),
  };
}

/** How a notch reads: its offset from the dial in the receiver's terms ("+1,240 Hz") and its width. */
export function describe(n: NotchItem, dialHz: number): string {
  const d = Math.round(n.hz - dialHz);
  return `${d >= 0 ? '+' : '−'}${Math.abs(d).toLocaleString('en-GB')} Hz · ${n.width} Hz wide`;
}
