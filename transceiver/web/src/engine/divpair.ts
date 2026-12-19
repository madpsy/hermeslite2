// Diversity's two radios: which radios qualify, which one is paired with which, how the pair is wired to share one
// clock (the wiring the operator confirms, sent as DivPairSet's string), what each radio's clock settings must be
// for that wiring, the wiring guessed from the settings they have now, and the one arrangement worth a warning: the
// radio that transmits clocked from one that only receives.
//
// The clock settings are RadioInfo's: clock_in (CL1) "crystal", "10m" (10 MHz in) or "76.8m" (another HL2's CL2);
// clock_out (CL2) "off", "10m" or "76.8m".

import type { DivPair, RadioInfo } from '../wire/gen/control_pb';
import { macKey } from './kept';

export type RadioLike = Pick<RadioInfo, 'radioId' | 'name' | 'mac' | 'clockIn' | 'clockOut' | 'capabilities' | 'removed'> & Partial<Pick<RadioInfo, 'diversityWith'>>;

/** How the two are clocked together: one's CL2 into the other's CL1 (`from` feeds), one reference (a GPSDO, any
 * 10 MHz) into both CL1s, a reference into one (`via`) whose CL2 feeds the other's CL1, or not linked at all. */
export type Wiring = { kind: 'hl2'; from: number } | { kind: 'gpsdo' } | { kind: 'gpsdo-via'; via: number } | { kind: 'none' };

export interface Clock {
  clockIn: string;
  clockOut: string;
}

/** The radio may transmit (RadioInfo capabilities bit 0: transmit, and not marked receive only). */
export const canTx = (r: Pick<RadioInfo, 'capabilities'>): boolean => (r.capabilities & 1) !== 0;

/** The radios the server knows (those removed aren't). */
export const known = <R extends Pick<RadioInfo, 'removed'>>(radios: R[]): R[] => radios.filter((r) => !r.removed);

/** Diversity is offered on a receiver: one of the radio's own (not a remote one), with at least two radios known. */
export function toggleShown(radios: RadioLike[], bound: number | null, remote: boolean): boolean {
  if (remote || bound === null) return false;
  const k = known(radios);
  return k.length >= 2 && k.some((r) => r.radioId === bound);
}

/** The radios that could be the partner of `bound`. */
export const candidates = (radios: RadioLike[], bound: number | null): RadioLike[] => known(radios).filter((r) => r.radioId !== bound);

/** The radio `id` is paired with and the pair's wiring ('' unknown: the server holds a partner without saying how),
 * or null when it has none. */
export function pairOf(pairs: readonly Pick<DivPair, 'radioA' | 'radioB' | 'wiring'>[], radios: RadioLike[], id: number | null): { partner: number; wiring: string } | null {
  if (id === null) return null;
  const p = pairs.find((x) => (x.radioA === id || x.radioB === id) && x.radioA !== x.radioB);
  if (p) return { partner: p.radioA === id ? p.radioB : p.radioA, wiring: p.wiring };
  const w = radios.find((r) => r.radioId === id)?.diversityWith ?? 0;
  return w && w !== id ? { partner: w, wiring: '' } : null;
}

/** DivPairSet's wiring string ("" unpairs; not made here). */
export function wiringString(w: Wiring, radios: RadioLike[]): string {
  const mac = (id: number) => {
    const r = radios.find((x) => x.radioId === id);
    return r ? macKey(r.mac) : '';
  };
  switch (w.kind) {
    case 'hl2':
      return `hl2:${mac(w.from)}`;
    case 'gpsdo':
      return 'gpsdo';
    case 'gpsdo-via':
      return `gpsdo:${mac(w.via)}`;
    case 'none':
      return 'none';
  }
}

const normMac = (s: string) =>
  s
    .trim()
    .toLowerCase()
    .split(/[:-]/)
    .map((p) => p.padStart(2, '0'))
    .join(':');

/** A wiring string read for the pair `a`, `b` (null: not one, or naming another radio). */
export function parseWiring(s: string, a: RadioLike, b: RadioLike): Wiring | null {
  const t = s.trim().toLowerCase();
  if (t === 'gpsdo') return { kind: 'gpsdo' };
  if (t === 'none') return { kind: 'none' };
  const m = /^(hl2|gpsdo):(.+)$/.exec(t);
  if (!m) return null;
  const mac = normMac(m[2]!);
  const who = [a, b].find((r) => macKey(r.mac) === mac);
  if (!who) return null;
  return m[1] === 'hl2' ? { kind: 'hl2', from: who.radioId } : { kind: 'gpsdo-via', via: who.radioId };
}

export function sameWiring(x: Wiring | null, y: Wiring | null): boolean {
  if (!x || !y || x.kind !== y.kind) return false;
  if (x.kind === 'hl2') return x.from === (y as typeof x).from;
  if (x.kind === 'gpsdo-via') return x.via === (y as typeof x).via;
  return true;
}

/** Every wiring for the pair, in the order the dialog offers them. */
export const wirings = (a: RadioLike, b: RadioLike): Wiring[] => [
  { kind: 'hl2', from: a.radioId },
  { kind: 'hl2', from: b.radioId },
  { kind: 'gpsdo' },
  { kind: 'gpsdo-via', via: a.radioId },
  { kind: 'gpsdo-via', via: b.radioId },
  { kind: 'none' },
];

/** A radio's clock settings as they stand (empty: the defaults). */
export const clockOf = (r: Pick<RadioInfo, 'clockIn' | 'clockOut'>): Clock => ({ clockIn: r.clockIn || 'crystal', clockOut: r.clockOut || 'off' });

/** The radio that gives the other its clock (a CL2 into the other's CL1), if one does. */
export function sourceOf(w: Wiring): number | null {
  return w.kind === 'hl2' ? w.from : w.kind === 'gpsdo-via' ? w.via : null;
}

/** What radio `r`'s clock settings must be for the wiring (with `other` its partner): what it has, changed only
 * where the wiring needs it. A radio giving the other its clock may itself take one on its CL1 from elsewhere (a
 * chain): its own input is left as it is. */
export function clockFor(w: Wiring, r: RadioLike, other: RadioLike): Clock {
  const c = clockOf(r);
  switch (w.kind) {
    case 'hl2':
      if (w.from === r.radioId) return { ...c, clockOut: '76.8m' };
      if (w.from === other.radioId) return { ...c, clockIn: '76.8m' };
      return c;
    case 'gpsdo':
      return { ...c, clockIn: '10m' };
    case 'gpsdo-via':
      if (w.via === r.radioId) return { clockIn: '10m', clockOut: '76.8m' };
      if (w.via === other.radioId) return { ...c, clockIn: '76.8m' };
      return c;
    case 'none':
      return c;
  }
}

export interface ClockChange extends Clock {
  radioId: number;
  name: string;
  was: Clock;
}

/** The radios whose clock settings don't match the wiring, and what they'd be set to (RadioClockSet's). */
export function clockChanges(w: Wiring, a: RadioLike, b: RadioLike): ClockChange[] {
  const out: ClockChange[] = [];
  for (const [r, o] of [
    [a, b],
    [b, a],
  ] as const) {
    const was = clockOf(r);
    const want = clockFor(w, r, o);
    if (want.clockIn !== was.clockIn || want.clockOut !== was.clockOut) out.push({ radioId: r.radioId, name: r.name, ...want, was });
  }
  return out;
}

/** The wiring to offer first: the one saved for the pair if it reads; else the one the radios' clock settings
 * match without doubt. One radio's CL2 out at 76.8 MHz and the other's CL1 taking it is that one feeding the other,
 * whatever its own CL1 takes (it may be fed from elsewhere: a chain); on 10 MHz itself, the GPSDO through it. Both
 * CL1s on 10 MHz (neither feeding) is one reference into both. Null when nothing matches, or both ways do: the
 * operator chooses. A direction is never guessed from a radio's input alone. */
export function preselect(a: RadioLike, b: RadioLike, saved = ''): Wiring | null {
  const s = saved ? parseWiring(saved, a, b) : null;
  if (s) return s;
  const ca = clockOf(a);
  const cb = clockOf(b);
  const feeds = (src: Clock, dst: Clock) => src.clockOut === '76.8m' && dst.clockIn === '76.8m';
  const ab = feeds(ca, cb);
  const ba = feeds(cb, ca);
  if (ab && ba) return null;
  if (ab) return ca.clockIn === '10m' ? { kind: 'gpsdo-via', via: a.radioId } : { kind: 'hl2', from: a.radioId };
  if (ba) return cb.clockIn === '10m' ? { kind: 'gpsdo-via', via: b.radioId } : { kind: 'hl2', from: b.radioId };
  if (ca.clockIn === '10m' && cb.clockIn === '10m') return { kind: 'gpsdo' };
  return null;
}

/** The radio that can transmit would take its clock from one that only receives: restarting, flashing or
 * unplugging that one takes the transmitter's clock away. The two, or null when the wiring doesn't do that. */
export function txWarning(w: Wiring, a: RadioLike, b: RadioLike): { tx: RadioLike; source: RadioLike } | null {
  const src = sourceOf(w);
  if (src === null) return null;
  const source = src === a.radioId ? a : b;
  const dep = src === a.radioId ? b : a;
  return canTx(dep) && !canTx(source) ? { tx: dep, source } : null;
}

/** The same wiring the other way round (the other radio feeding), where there is one. */
export function reversed(w: Wiring, a: RadioLike, b: RadioLike): Wiring | null {
  const other = (id: number) => (id === a.radioId ? b.radioId : a.radioId);
  if (w.kind === 'hl2') return { kind: 'hl2', from: other(w.from) };
  if (w.kind === 'gpsdo-via') return { kind: 'gpsdo-via', via: other(w.via) };
  return null;
}

/** The wiring in a few words, the radios named. */
export function wiringTitle(w: Wiring, a: RadioLike, b: RadioLike): string {
  const name = (id: number) => (id === a.radioId ? a.name : b.name);
  const other = (id: number) => (id === a.radioId ? b.name : a.name);
  switch (w.kind) {
    case 'hl2':
      return `${name(w.from)}'s CL2 into ${other(w.from)}'s CL1`;
    case 'gpsdo':
      return 'One 10 MHz reference into both CL1s';
    case 'gpsdo-via':
      return `10 MHz into ${name(w.via)}, its CL2 into ${other(w.via)}'s CL1`;
    case 'none':
      return 'Not linked';
  }
}

/** A clock setting in words. */
export function clockText(c: Clock): string {
  const cin = c.clockIn === '10m' ? '10 MHz in' : c.clockIn === '76.8m' ? '76.8 MHz in' : 'crystal';
  const cout = c.clockOut === '10m' ? '10 MHz out' : c.clockOut === '76.8m' ? '76.8 MHz out' : 'off';
  return `CL1 ${cin}, CL2 ${cout}`;
}
