// FT decodes as callsigns on the main waterfall: each in the rows of the slot it was heard in, at its frequency,
// in up to three rows of labels a slot; where they'd overlap, the weakest are left out (messages to this station
// always shown first). A click answers it, as a double-click in the decoder window does (its cycle, its frequency).

import type { FtDecode } from './decoders/ft';
import * as P from './prefs';
import { PERIOD_MS } from './decoders/spec';
import { senderOf } from './ftseq';

export interface FtCall {
  /** The receiver whose decoder heard it. */
  rx: number;
  /** Its frequency on air (the dial and its audio frequency; USB), Hz. */
  rf: number;
  call: string;
  snr: number;
  periodMs: number;
  periodLen: number;
  /** me: sent to this station; cq: a CQ; else the rest. */
  kind: 'me' | 'cq' | 'other';
  decode: FtDecode;
}

export interface Placed {
  c: FtCall;
  x: number;
  y: number;
  w: number;
  h: number;
}

export const LAYERS = 3;
export const ROW_H = 13;
const GAP = 4;

/** The labels from a decoder's decodes (each one's sender), the newest `keepMs` of them. */
export function callsOf(rx: number, decodes: readonly FtDecode[], me: string, nowMs: number, keepMs = 10 * 60_000): FtCall[] {
  const mine = me.trim().toUpperCase();
  const out: FtCall[] = [];
  for (let i = decodes.length - 1; i >= 0; i--) {
    const d = decodes[i]!;
    if (d.periodMs < nowMs - keepMs) break;
    const call = senderOf(d.message).call;
    if (!call || call === mine) continue;
    const first = d.message.replace(/[<>]/g, '').split(' ')[0] ?? '';
    const kind = mine && first === mine ? 'me' : /^CQ\b/.test(d.message) ? 'cq' : 'other';
    out.push({ rx, rf: d.dialHz + d.freq, call, snr: d.snr, periodMs: d.periodMs, periodLen: PERIOD_MS[d.mode], kind, decode: d });
  }
  return out;
}

/** The last cycle's decodes (the period decoded last, `periodMs`; none if it had none). */
export function lastCycle(decodes: readonly FtDecode[], periodMs: number | undefined): FtDecode[] {
  if (periodMs === undefined) return [];
  let i = decodes.length;
  while (i > 0 && decodes[i - 1]!.periodMs > periodMs) i--;
  let j = i;
  while (j > 0 && decodes[j - 1]!.periodMs === periodMs) j--;
  return decodes.slice(j, i);
}

/** A label's width for the decoder window's labels (10 px mono: 6 px a character, and its padding). */
export const labelWidth = (call: string) => call.length * 6 + 8;

/** The waterfall rows (by age, 0 the newest) a slot spans: the newest row inside it and the oldest; null if none of
 *  its rows is shown. `at(age)`: a row's time (0: none). */
export function slotRows(start: number, len: number, rows: number, at: (age: number) => number): [number, number] | null {
  let top = -1;
  let bottom = -1;
  for (let a = 0; a < rows; a++) {
    const t = at(a);
    if (t === 0) break;
    if (t < start) break;
    if (t < start + len) {
      if (top < 0) top = a;
      bottom = a;
    }
  }
  return top < 0 ? null : [top, bottom];
}

/** A slot's labels laid out: messages to this station first, then the strongest; each in the first of up to
 *  `layers` rows (from `y0` down) where it doesn't touch another; those that fit nowhere left out. `xOf`: a call's
 *  x (its frequency's), `widthOf`: its label's width. */
export function layoutSlot(calls: readonly FtCall[], xOf: (c: FtCall) => number, widthOf: (c: FtCall) => number, y0: number, layers: number, width: number): Placed[] {
  const order = [...calls].sort((a, b) => (a.kind === 'me' ? 0 : 1) - (b.kind === 'me' ? 0 : 1) || b.snr - a.snr || a.rf - b.rf);
  const taken: [number, number][][] = Array.from({ length: layers }, () => []);
  const out: Placed[] = [];
  const seen = new Set<string>();
  for (const c of order) {
    // (one label a call a slot: the same station decoded twice, the stronger)
    const k = `${c.rx}|${c.call}`;
    if (seen.has(k)) continue;
    const at = xOf(c);
    const w = widthOf(c);
    if (at + w < 0 || at > width) continue;
    // (one at an edge slid inside: a label sticking out of a decoder window's waterfall widened the window's page,
    // its scrollbars then narrowed the waterfall, the labels were laid out again inside it, the scrollbars went, and
    // round again, many times a second)
    const x = Math.max(0, Math.min(at, width - w));
    for (let l = 0; l < layers; l++) {
      const row = taken[l]!;
      if (row.some(([a, b]) => x < b + GAP && x + w + GAP > a)) continue;
      row.push([x, x + w]);
      out.push({ c, x, y: y0 + l * ROW_H, w, h: ROW_H - 1 });
      seen.add(k);
      break;
    }
  }
  return out;
}

/** How many rows of labels fit in a slot `rows` tall (at least one). */
export const layersFor = (rows: number) => Math.max(1, Math.min(LAYERS, Math.floor(rows / ROW_H)));

/** The label under a point. */
export function hitLabel(placed: readonly Placed[], x: number, y: number): FtCall | null {
  for (const p of placed) if (x >= p.x && x <= p.x + p.w && y >= p.y && y <= p.y + p.h) return p.c;
  return null;
}

/** Where the calls are shown: the decoder windows' waterfalls, the main waterfall (each switched in the decoder
 *  window). */
export type Where = 'wf' | 'pan';
const PREF = { wf: 'ftCallsWf', pan: 'ftCallsPan' } as const;
const watchers = new Set<() => void>();
export const shownOn = (w: Where): boolean => P.get(PREF[w]);
export function showOn(w: Where, on: boolean): void {
  P.put(PREF[w], on);
  for (const f of watchers) f();
}
export function onShown(fn: () => void): () => void {
  watchers.add(fn);
  return () => watchers.delete(fn);
}

