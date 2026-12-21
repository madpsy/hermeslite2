// VFO A and B: the operator's pair among the receivers (the first two, lettered by creation), and what the pair's
// buttons do: swap, copy one to the other, stereo (A left, B right), and which one the transmitter is on.

import * as bandplan from './bandplan';
import { strip, type Mix } from './mixer';

/** The tuning a VFO operation moves (each receiver keeps its own DSP: NR, NB, notches, EQ, squelch). */
export interface Tuning {
  freqMhz?: bigint;
  mode?: number;
  lowHz?: number;
  highHz?: number;
  cwPitchHz?: number;
  rit?: { on: boolean; hz: number };
}

/** The server's limit on receivers. */
export const MAX_RX = 16;

export function tuningOf(p: Tuning | undefined): Tuning {
  return {
    freqMhz: p?.freqMhz,
    mode: p?.mode,
    lowHz: p?.lowHz,
    highHz: p?.highHz,
    cwPitchHz: p?.cwPitchHz,
    rit: p?.rit ? { on: !!p.rit.on, hz: p.rit.hz ?? 0 } : undefined,
  };
}

/** Receiver ids in letter order (A, B, …): by creation, as the server numbers them. */
export function order(ids: number[]): number[] {
  return [...ids].sort((a, b) => a - b);
}

export function letter(ids: number[], id: number): string {
  const i = order(ids).indexOf(id);
  return i < 0 ? '?' : String.fromCharCode(65 + i);
}

/** The pair's other VFO for the selected one: B for A (or any other), A for B; null with only one receiver. */
export function other(ids: number[], sel: number | null): number | null {
  const o = order(ids);
  if (o.length < 2) return null;
  return sel === o[0] ? o[1]! : o[0]!;
}

/** A⇄B: each gets the other's tuning. */
export function swap(a: Tuning, b: Tuning): [Tuning, Tuning] {
  return [tuningOf(b), tuningOf(a)];
}

/** Stereo for the pair: A hard left and B hard right, both heard (on: unmuted, and not silenced by another's solo);
 * or both centred (off). The rest of the mix as it was. */
export function stereo(mix: Mix, a: number, b: number, on: boolean): Mix {
  const put = (id: number, pan: number) => {
    const s = strip(mix, id);
    return on ? { ...s, pan, mute: false } : { ...s, pan: 0 };
  };
  const out: Mix = { ...mix, [a]: put(a, -1), [b]: put(b, 1) };
  // Another receiver soloed would silence the pair: on, the solo goes to the pair instead.
  if (on && Object.entries(mix).some(([id, s]) => s.solo && +id !== a && +id !== b))
    for (const id of Object.keys(out)) out[+id] = { ...out[+id]!, solo: +id === a || +id === b };
  return out;
}

export function isStereo(mix: Mix, a: number, b: number): boolean {
  return strip(mix, a).pan <= -0.99 && strip(mix, b).pan >= 0.99;
}

/** Where each receiver is heard, for its badge: L, R or C (between: the nearer). */
export function side(mix: Mix, id: number): 'L' | 'C' | 'R' {
  const p = strip(mix, id).pan;
  return p <= -0.34 ? 'L' : p >= 0.34 ? 'R' : 'C';
}

/** The receiver the transmitter is on: the one it's locked to (a pane's TX, split's B) while it exists, else the
 * selected one. */
export function txReceiver(ids: number[], sel: number | null, txRx: number | null): number | null {
  if (txRx !== null && ids.includes(txRx)) return txRx;
  return sel !== null && ids.includes(sel) ? sel : null;
}

/** Dual watch: B follows A at an offset. */
export interface Track {
  a: number;
  b: number;
  /** B's dial minus A's, Hz. */
  offset: number;
  /** Where tracking last sent B (its echo is tracking's own, not a hand on B's dial, even if A has moved on). */
  sent?: number;
}

/** What tracking does when a receiver's dial is reported: A moved, B goes along (`tune` B there); B moved on its
 * own (not where tracking put it), the offset becomes the new one. Returns the track after. */
export function follow(t: Track, id: number, dialA: number, dialB: number, tune: (hz: number) => void): Track {
  if (id === t.a) {
    const want = dialA + t.offset;
    if (Math.abs(want - dialB) < 1) return t;
    tune(want);
    return { ...t, sent: want };
  }
  if (id !== t.b) return t;
  const ours = t.sent !== undefined && Math.abs(dialB - t.sent) < 1;
  if (!ours && Math.abs(dialB - (dialA + t.offset)) >= 1) return { ...t, offset: dialB - dialA, sent: undefined };
  return t;
}

/** A second receiver made from `a`: its tuning, its own RIT off. */
export function sameAs(a: Tuning | undefined): Tuning {
  return { ...tuningOf(a), rit: { on: false, hz: 0 } };
}

/** A split VFO made from `a`: its tuning `upKhz` up (down if negative). */
export function splitFrom(a: Tuning, upKhz: number): Tuning {
  const t = tuningOf(a);
  return { ...t, freqMhz: (t.freqMhz ?? 0n) + BigInt(Math.round(upKhz * 1e6)), rit: { on: false, hz: 0 } };
}

/** What a VFO button says under its letter: its band ("20 m"), or off any band its frequency in MHz ("5.100"); nothing
 * before its frequency is known. */
export function bandTag(plan: bandplan.BandPlan, hz: number): string {
  if (!(hz > 0)) return '';
  const b = bandplan.at(plan, hz).band;
  return b ? `${b.name} m` : (hz / 1e6).toFixed(3);
}
