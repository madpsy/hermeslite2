// A phone's Digital view: which receiver's decoder it shows, the modes and bands it offers, and the FT decodes as rows
// for a finger (ui/Digital.tsx, ui/FtPhone.tsx).

import * as D from './decoders/spec';
import { PACKET_DIALS } from './decoders/packetopts';
import { toMe } from './ftfilter';
import { baseCallsign, senderOf } from './ftseq';
import { SPEEDS, type Speed } from './js8';

/** The receiver shown, of those decoding (`ids`): the one chosen, else the active one, else the first; null for none. */
export function current(ids: readonly number[], chosen: number | null, active: number | null): number | null {
  if (chosen !== null && ids.includes(chosen)) return chosen;
  if (active !== null && ids.includes(active)) return active;
  return ids[0] ?? null;
}

export const MODES: { id: D.AnyMode; name: string; about: string }[] = [
  { id: 'ft8', name: 'FT8', about: 'Weak signals' },
  { id: 'ft4', name: 'FT4', about: 'FT8, twice as fast' },
  { id: 'ft2', name: 'FT2', about: 'FT4, twice as fast' },
  { id: 'fst4', name: 'FST4', about: 'Slow and deep' },
  { id: 'wspr', name: 'WSPR', about: 'Beacons' },
  { id: 'fst4w', name: 'FST4W', about: 'Slower beacons' },
  { id: 'cw', name: 'CW', about: 'Morse, read' },
  { id: 'rtty', name: 'RTTY', about: 'Keyboard' },
  { id: 'psk', name: 'PSK31', about: 'Keyboard' },
  { id: 'jtty', name: 'JTTY', about: 'Keyboard' },
  { id: 'js8', name: 'JS8', about: 'Weak-signal chat' },
  { id: 'sstv', name: 'SSTV', about: 'Pictures' },
  { id: 'packet', name: 'Packet', about: 'AX.25 and APRS' },
];
export const isMode = (v: unknown): v is D.AnyMode => MODES.some((m) => m.id === v);

const trim = (hz: number, digits: number) => (hz / 1e6).toFixed(digits).replace(/0+$/, '').replace(/\.$/, '.0');

/** A packet dial's band, with who's there where that's not all the same ("40 m EU", "30 m APRS"). */
const packetBand = (hz: number): string => (PACKET_DIALS.find((d) => d.hz === hz)?.name ?? '').replace(/^\d+/, '$& m');

/** A mode's usual frequencies, Hz, each with its band and its MHz; none for a mode that has no fixed place. */
export function dials(mode: D.AnyMode): { hz: number; band: string; mhz: string }[] {
  const list = mode === 'ft8' || mode === 'ft4' || mode === 'ft2' ? D.DIALS[mode] : mode === 'fst4' ? D.DIALS['fst4-60'] : mode === 'wspr' ? D.WSPR_DIALS : mode === 'fst4w' ? D.FST4W_DIALS : mode === 'jtty' ? D.JTTY_DIALS : mode === 'psk' ? D.PSK_DIALS : mode === 'js8' ? D.JS8_DIALS : mode === 'sstv' ? D.SSTV_DIALS.map((d) => d.hz) : mode === 'packet' ? PACKET_DIALS.map((d) => d.hz) : [];
  const band = (hz: number) => (hz >= 144e6 ? '2 m' : hz >= 50e6 ? '6 m' : D.bandName(hz));
  // (packet's: two on 40 m, for who's there)
  return list.map((hz) => ({ hz, band: mode === 'packet' ? packetBand(hz) : band(hz), mhz: trim(hz, mode === 'packet' ? 5 : 4) }));
}

/** The dial a receiver is on for a mode (within 500 Hz), if it's one of the mode's. */
export const onDial = (mode: D.AnyMode, hz: number): number | null => dials(mode).find((d) => Math.abs(d.hz - hz) <= 500)?.hz ?? null;

/** The slot now, for a decoder with slots (JS8's are the speed's sent at): how far through (0 to 1) and the whole seconds left; null without. */
export function slot(s: D.DecoderSpec, nowMs: number): { frac: number; left: number } | null {
  const p = s.kind === 'ft' ? D.PERIOD_MS[s.opts.mode] : s.kind === 'wspr' ? D.WSPR_PERIOD_MS : s.kind === 'fst4w' ? s.opts.period * 1000 : s.kind === 'js8' ? SPEEDS[s.opts.speed].periodMs : 0;
  if (!p) return null;
  const into = ((nowMs % p) + p) % p;
  return { frac: into / p, left: Math.ceil((p - into) / 1000) };
}

/** What an FT list shows: every decode, only the CQs (and what's sent to me), the QSO's (on my Rx frequency, to me, or with the DX), who's free
 * to work, or who hears me. */
export type FtList = 'all' | 'cq' | 'qso' | 'who' | 'hears';
export const FT_LISTS: FtList[] = ['all', 'cq', 'qso', 'who', 'hears'];

export interface Heard {
  id: number;
  periodMs: number;
  message: string;
}
export interface Sent {
  periodMs: number;
  message: string;
}
/** A cycle: when it began, what this station sent in it, what was heard. */
export interface Cycle<T extends Heard, S extends Sent> {
  periodMs: number;
  sent: S[];
  heard: T[];
}

/** The decodes by cycle, the newest first, at most `max` rows of them; `sent` in their cycles (not older than the oldest
 * decode shown, when there is one). In the CQ list what was sent is left out, and what others send to `me` isn't. */
export function cycles<T extends Heard, S extends Sent>(heard: readonly T[], sent: readonly S[], list: FtList, mine: ReadonlySet<number>, max: number, me = ''): Cycle<T, S>[] {
  const rows = heard.filter((d) => (list === 'cq' ? /^CQ\b/.test(d.message) || toMe(d.message, me) : list === 'qso' ? mine.has(d.id) : true)).slice(-max);
  const from = rows.length ? rows[0]!.periodMs : -Infinity;
  const by = new Map<number, Cycle<T, S>>();
  const at = (ms: number) => {
    let c = by.get(ms);
    if (!c) by.set(ms, (c = { periodMs: ms, sent: [], heard: [] }));
    return c;
  };
  for (const d of rows) at(d.periodMs).heard.push(d);
  if (list !== 'cq') for (const t of sent) if (list === 'qso' || t.periodMs >= from) at(t.periodMs).sent.push(t);
  return [...by.values()].sort((a, b) => b.periodMs - a.periodMs);
}

/** Each station's newest decode since `sinceMs`, by its call without a /P or the like (`rows`: oldest first). */
export function latestBy<T extends Heard>(rows: readonly T[], sinceMs: number): Map<string, T> {
  const out = new Map<string, T>();
  for (let i = rows.length - 1; i >= 0 && rows[i]!.periodMs >= sinceMs; i--) {
    const c = senderOf(rows[i]!.message).call;
    const base = c && baseCallsign(c);
    if (base && !out.has(base)) out.set(base, rows[i]!);
  }
  return out;
}

/** How a decode is marked: to me, with the station I'm working, a CQ, or none of them. */
export function kindOf(message: string, me: string, dx: string): 'me' | 'dx' | 'cq' | '' {
  const words = message.split(/\s+/).map((w) => w.replace(/[<>]/g, ''));
  if (toMe(message, me)) return 'me';
  if (dx && words.includes(dx)) return 'dx';
  return words[0] === 'CQ' ? 'cq' : '';
}

/** A notice about what the decoder shown (`rx`, in `mode`, its dial at `hz`) has in its own list. For the modes with a
 * dial everyone uses, by the dial and mode it would tune to: another page of the session's (a computer beside the phone)
 * says the same of its own receiver. Else by the decoder it opens (`rx` in its window's id, "d3"). */
export function noticeOf(actions: readonly { run?: string; args?: unknown }[], shown: { rx: number; mode: string; hz: number }): boolean {
  const args = (run: string) => actions.find((a) => a.run === run)?.args as { id?: unknown; hz?: unknown; mode?: unknown } | undefined;
  if (['FT8', 'FT4', 'FT2', 'FST4', 'WSPR', 'FST4W'].includes(shown.mode)) {
    const t = args('tune');
    return t?.mode === shown.mode && typeof t.hz === 'number' && Math.abs(t.hz - shown.hz) < 50;
  }
  return args('window.focus')?.id === `d${shown.rx}`;
}

/** The on-screen keyboard is up: the part of the page to be seen (`seen` px high) is much less than the page (`page`).
 * Not by a pinch (`scale`), nor a browser bar coming or going. */
export function keyboardUp(seen: number, page: number, scale = 1): boolean {
  return Math.abs(scale - 1) < 0.05 && page - seen > 140;
}

/** A finger down on the FT waterfall at `x` px: the marker it has hold of (the nearer, within a finger's reach), if any. */
export function grabbed(x: number, rx: number, tx: number, reach = 24): 'rx' | 'tx' | null {
  const r = Math.abs(x - rx);
  const t = Math.abs(x - tx);
  if (Math.min(r, t) > reach) return null;
  return r <= t ? 'rx' : 'tx';
}
