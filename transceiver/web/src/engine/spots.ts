// Spots: stations others have spotted (a DX cluster, the Reverse Beacon Network's skimmers, POTA, SOTA, WWFF,
// PSKReporter), a program has (TCI), or FreeDV Reporter lists, for the panadapter and the spot list. Pure logic here: keeping them, their ages, where their labels go, what tuning to one sets.

import { Mode } from '../wire/gen/control_pb';
import { SPOT_WORKED, type SpotWorked } from './worked';
import { cleanSig, SIG_DEFAULTS, type SigCfg } from './sigscan';
import { cleanFilter, FILTER_DEFAULTS, type SpotFilter } from './spotfilter';
import { splitOf, splitText } from './spotsplit';
import type { Prog } from './refdir';

/** (voice and qrm: the radio's signal scan, drawn as labels like spots; never in the list: the Voice scan panel lists
 * them) */
export type Source = 'cluster' | 'rbn' | 'pota' | 'sota' | 'wwff' | 'psk' | 'tci' | 'eibi' | 'freedv' | 'voice' | 'qrm';
export const SOURCES: Source[] = ['cluster', 'rbn', 'pota', 'sota', 'wwff', 'psk', 'tci', 'eibi', 'freedv'];
export const SOURCE_NAME: Record<Source, string> = {
  cluster: 'DX cluster',
  rbn: 'RBN',
  pota: 'POTA',
  sota: 'SOTA',
  wwff: 'WWFF',
  psk: 'PSKReporter',
  tci: 'Programs (TCI)',
  eibi: 'EiBi broadcasts',
  freedv: 'FreeDV Reporter',
  voice: 'Voice',
  qrm: 'QRM markers',
};
/** The telnet sources (the server follows them, and takes their commands). */
export type Telnet = 'cluster' | 'rbn';

export interface Spot {
  source: Source;
  call: string;
  hz: number;
  /** The mode it says (upper case), or ''. */
  mode: string;
  comment: string;
  spotter: string;
  timeMs: number;
  /** When it goes (Unix ms). */
  expiresMs: number;
  /** A program's colour (ARGB), 0: the source's. */
  argb: number;
  /** PSKReporter: the best SNR heard (dB). */
  snr?: number;
  /** POTA, SOTA, WWFF: the park, summit or area. */
  ref?: string;
  /** References its comment names, by programme ("also SOTA HB/FR-036"). */
  also?: Partial<Record<Prog, string>>;
  /** Where the station listens (Hz), when the comment says it works split. */
  splitHz?: number;
}

/** The spot settings, kept in this browser. */
export interface SpotCfg {
  cluster: boolean;
  /** The cluster, host:port. */
  host: string;
  pota: boolean;
  sota: boolean;
  wwff: boolean;
  psk: boolean;
  /** Programs' spots (TCI). */
  tci: boolean;
  /** Labels on the panadapters (the list has them either way). */
  labels: boolean;
  /** The Reverse Beacon Network, host:port (its skimmers' spots, a cluster of its own). */
  rbn: boolean;
  rbnHost: string;
  /** RBN spots taken a second, at most (more wait for the next second: a contest doesn't flood the panadapter). */
  rbnRate: number;
  /** Commands sent to the cluster, and to RBN, after each login (one a line: set/name, accept/spot...). */
  clusterStartup: string;
  rbnStartup: string;
  /** Labels coloured by what the logbook has worked (engine/worked.ts), and the colours. */
  worked: boolean;
  workedColours: Record<SpotWorked, string>;
  /** EiBi's shortwave broadcast schedule: the broadcasts on the air now in the panes (the server keeps the file). */
  eibi: boolean;
  /** FreeDV Reporter's stations on the air (the session's connection to it kept open meanwhile; off, those
   * transmitting are still marked while a receiver is in RADE: `fromFreedv`). */
  freedv: boolean;
  /** Voice found by the radio's signal scan, marked in the panes (engine/sigscan.ts). */
  voice: boolean;
  /** The scan's other settings: QRM markers, what voice is shown, smart spot filtering. */
  sig: SigCfg;
  /** A click on a spot whose station listens elsewhere ("UP 2") sets split. */
  split: boolean;
  /** Which spots the list and the labels leave out (engine/spotfilter.ts). */
  filter: SpotFilter;
}

const CFG_KEY = 'hl2trx.spots';
/** The cluster followed unless another is chosen. */
export const CLUSTER = 'cluster.ubersdr.org:7000';
export const RBN = 'telnet.reversebeacon.net:7000';
export const RBN_RATE = 10;
/** The worked colours unless others are chosen: bright red, orange, gold, dim grey. */
export const WORKED_COLOURS: Record<SpotWorked, string> = { dxcc: '#ff3030', band: '#ff8c00', mode: '#ffd700', worked: '#606060' };
export const CFG_DEFAULTS: SpotCfg = { cluster: true, host: CLUSTER, pota: false, sota: false, wwff: false, psk: false, tci: true, labels: true, rbn: false, rbnHost: RBN, rbnRate: RBN_RATE, clusterStartup: '', rbnStartup: '', worked: false, workedColours: WORKED_COLOURS, eibi: false, freedv: false, voice: true, sig: SIG_DEFAULTS, split: true, filter: FILTER_DEFAULTS };

const colour = (v: unknown, def: string) => (typeof v === 'string' && /^#[0-9a-f]{6}$/i.test(v) ? v.toLowerCase() : def);
const startup = (v: unknown) => (typeof v === 'string' ? v.slice(0, 2000) : '');

export function loadCfg(): SpotCfg {
  try {
    const j = JSON.parse(localStorage.getItem(CFG_KEY) ?? 'null') as Partial<SpotCfg> | null;
    const c = { ...CFG_DEFAULTS, ...(j ?? {}) };
    // (saved with no cluster ever named, before there was a default: the default, followed)
    if (!String(c.host).trim()) Object.assign(c, { cluster: CFG_DEFAULTS.cluster, host: CFG_DEFAULTS.host });
    const rate = Math.round(Number(c.rbnRate));
    const wc = (c.workedColours ?? {}) as Partial<Record<SpotWorked, unknown>>;
    return {
      cluster: !!c.cluster,
      host: String(c.host).slice(0, 260),
      pota: !!c.pota,
      sota: !!c.sota,
      wwff: !!c.wwff,
      psk: !!c.psk,
      tci: !!c.tci,
      labels: !!c.labels,
      rbn: !!c.rbn,
      rbnHost: String(c.rbnHost).trim().slice(0, 260) || RBN,
      rbnRate: Number.isFinite(rate) ? Math.max(1, Math.min(100, rate)) : RBN_RATE,
      clusterStartup: startup(c.clusterStartup),
      rbnStartup: startup(c.rbnStartup),
      worked: !!c.worked,
      workedColours: Object.fromEntries(SPOT_WORKED.map((k) => [k, colour(wc[k], WORKED_COLOURS[k])])) as Record<SpotWorked, string>,
      eibi: !!c.eibi,
      freedv: !!c.freedv,
      voice: c.voice !== false,
      sig: cleanSig(c.sig),
      split: c.split !== false,
      filter: cleanFilter(c.filter),
    };
  } catch {
    return { ...CFG_DEFAULTS };
  }
}

/** Startup commands as sent: each line trimmed, the empty ones left out, at most 20. */
export function startupLines(text: string): string[] {
  return text
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
    .slice(0, 20);
}

export function saveCfg(c: SpotCfg): void {
  try {
    localStorage.setItem(CFG_KEY, JSON.stringify(c));
  } catch {
    /* (kept for the page) */
  }
}

/** How long a spot stays without news of it (POTA says for itself). */
export const LIFETIME_MS: Record<Source, number> = { cluster: 30 * 60_000, rbn: 30 * 60_000, pota: 30 * 60_000, sota: 60 * 60_000, wwff: 60 * 60_000, psk: 15 * 60_000, tci: 60 * 60_000, eibi: 60 * 60_000, freedv: 24 * 3600_000, voice: 300_000, qrm: 60_000 };
const MAX_SPOTS = 3000;

/** (a broadcaster is on several frequencies at once: each is a spot of its own) */
export const key = (s: Pick<Spot, 'source' | 'call' | 'hz'>) => `${s.source}:${s.call}${s.source === 'eibi' ? `@${s.hz}` : ''}`;

/** The list with `add` in it (a newer spot of the same call from the same source replaces it), the expired gone. */
export function merge(list: Spot[], add: Spot[], now: number): Spot[] {
  const by = new Map<string, Spot>();
  for (const s of list) if (s.expiresMs > now) by.set(key(s), s);
  for (const s of add) {
    if (s.expiresMs <= now || !(s.hz > 0) || !s.call) continue;
    const k = key(s);
    const old = by.get(k);
    if (!old || s.timeMs >= old.timeMs) by.set(k, s);
  }
  let out = [...by.values()];
  if (out.length > MAX_SPOTS) out = out.sort((a, b) => b.timeMs - a.timeMs).slice(0, MAX_SPOTS);
  return out;
}

/** The list without a source's spot of `call` ('': all of the source's). */
export function remove(list: Spot[], source: Source, call: string): Spot[] {
  return list.filter((s) => s.source !== source || (call !== '' && s.call !== call));
}

/** The list with a source's spots replaced (a fetch's answer is the whole of what it knows). */
export function replaceSource(list: Spot[], source: Source, add: Spot[], now: number): Spot[] {
  return merge(
    list.filter((s) => s.source !== source),
    add,
    now,
  );
}

export function prune(list: Spot[], now: number): Spot[] {
  return list.some((s) => s.expiresMs <= now) ? list.filter((s) => s.expiresMs > now) : list;
}

/** The server's answer for EiBi (/api/eibi): the broadcasts on the air, as spots. */
export function fromEibi(json: unknown, now: number): Spot[] {
  const b = (json as { broadcasts?: unknown })?.broadcasts;
  if (!Array.isArray(b)) return [];
  const out: Spot[] = [];
  for (const j of b as Record<string, unknown>[]) {
    const hz = Number(j?.hz);
    const call = String(j?.station ?? '').trim();
    if (!(hz > 0) || !call) continue;
    out.push({ source: 'eibi', call, hz, mode: String(j.mode ?? 'AM').toUpperCase(), comment: String(j.comment ?? ''), spotter: 'EiBi', timeMs: now, expiresMs: now + LIFETIME_MS.eibi, argb: 0 });
  }
  return out;
}

/** The ranges EiBi is asked about: each pane up to 3 MHz wide (a wider one is a whole range of bands), and the
 * selected receiver ±30 kHz (from its 10 kHz); "lo-hi,..." (Hz), at most 16. */
export function eibiRanges(panes: { center: number; span: number }[], rx: number | null): string {
  const r: [number, number][] = panes.filter((p) => p.span <= 3e6).map((p) => [Math.round(p.center - p.span / 2), Math.round(p.center + p.span / 2)]);
  // (to 10 kHz, so tuning about doesn't ask again each step)
  const c = rx !== null && rx > 0 ? Math.round(rx / 10_000) * 10_000 : 0;
  if (c > 0) r.push([c - 30_000, c + 30_000]);
  return r
    .slice(0, 16)
    .map(([a, b]) => `${a}-${b}`)
    .join(',');
}

/** References named in a comment: a summit ("HB/FR-036") and a WWFF area ("DLFF-0413") by their shape, a park only
 * where the comment says POTA ("POTA US-0001": other programmes number theirs the same way). The first of each. */
export function refsNamed(comment: string): Partial<Record<Prog, string>> {
  const t = comment.toUpperCase();
  const out: Partial<Record<Prog, string>> = {};
  const sota = /(?<![A-Z0-9/-])[A-Z0-9]{1,3}\/[A-Z]{2}-\d{3}(?![A-Z0-9-])/.exec(t)?.[0];
  const wwff = /(?<![A-Z0-9/-])[A-Z0-9]{1,3}FF-\d{4}(?![A-Z0-9-])/.exec(t)?.[0];
  const pota = /\bPOTA\b/.test(t) ? [...t.matchAll(/(?<![A-Z0-9/-])[A-Z0-9]{1,4}-\d{4,5}(?![A-Z0-9-])/g)].map((m) => m[0]).find((r) => !/FF-/.test(r)) : undefined;
  if (sota) out.sota = sota;
  if (wwff) out.wwff = wwff;
  if (pota) out.pota = pota;
  return out;
}

/** What a comment says besides: the split, and the references it names. */
function said(comment: string, hz: number, mode: string): Pick<Spot, 'also' | 'splitHz'> {
  const splitHz = splitOf(comment, hz, mode);
  const also = refsNamed(comment);
  return { ...(splitHz !== null ? { splitHz } : {}), ...(Object.keys(also).length ? { also } : {}) };
}

/** The reference a spot gives in a programme: its own feed's, or one its comment names. */
export const refOf = (s: Pick<Spot, 'source' | 'ref' | 'also'>, prog: Prog): string => ((s.source === prog ? s.ref : undefined) ?? s.also?.[prog] ?? '').toUpperCase();

/** POTA's activator spots. */
export function fromPota(json: unknown, now: number): Spot[] {
  if (!Array.isArray(json)) return [];
  const out: Spot[] = [];
  for (const j of json as Record<string, unknown>[]) {
    const call = String(j?.activator ?? '').toUpperCase();
    const khz = Number(j?.frequency);
    if (!/^[A-Z0-9/]{3,15}$/.test(call) || !(khz > 0)) continue;
    // (spotTime is UTC without a zone)
    const t = Date.parse(String(j.spotTime ?? '') + 'Z');
    const expire = Number(j.expire);
    const ref = String(j.reference ?? '');
    const name = String(j.name ?? '');
    out.push({
      source: 'pota',
      call,
      hz: Math.round(khz * 1000),
      mode: String(j.mode ?? '').toUpperCase(),
      comment: [ref, name, String(j.comments ?? '')].filter(Boolean).join(' · '),
      spotter: String(j.spotter ?? '').toUpperCase(),
      timeMs: Number.isFinite(t) ? t : now,
      expiresMs: now + (expire > 0 ? expire * 1000 : LIFETIME_MS.pota),
      argb: 0,
      ref,
      ...said(String(j.comments ?? ''), Math.round(khz * 1000), String(j.mode ?? '')),
    });
  }
  return out;
}

const ACTIVATOR = /^[A-Z0-9/]{3,20}$/;
const QRT = /\bQRT\b/i;

/** Each call's newest spot, and none for one whose newest says it has closed down (these feeds keep every spot). */
function stillOn(spots: { spot: Spot; off: boolean }[], now: number): Spot[] {
  const by = new Map<string, { spot: Spot; off: boolean }>();
  for (const x of spots) {
    const was = by.get(x.spot.call);
    if (!was || x.spot.timeMs > was.spot.timeMs) by.set(x.spot.call, x);
  }
  return [...by.values()].filter((x) => !x.off && x.spot.hz > 0 && x.spot.expiresMs > now).map((x) => x.spot);
}

/** An activator's spot from SOTA or WWFF, or null: not a call, a reference or a time. */
function activator(source: 'sota' | 'wwff', a: { call: unknown; ref: unknown; name: unknown; hz: number; mode: unknown; words: unknown; by: unknown; t: number }): Spot | null {
  const call = String(a.call ?? '').toUpperCase();
  const ref = String(a.ref ?? '').toUpperCase();
  const shape = source === 'sota' ? /^[A-Z0-9]{1,8}\/[A-Z0-9]{2}-\d{3}$/ : /^[A-Z0-9]{1,4}FF-\d{4}$/;
  if (!ACTIVATOR.test(call) || !shape.test(ref) || !(a.t > 0)) return null;
  const hz = Number.isFinite(a.hz) ? Math.round(a.hz) : 0;
  const mode = String(a.mode ?? '').toUpperCase();
  const words = String(a.words ?? '');
  const comment = [ref, String(a.name ?? ''), words].filter(Boolean).join(' · ');
  return { source, call, hz, mode, comment, spotter: String(a.by ?? '').toUpperCase(), timeMs: a.t, expiresMs: a.t + LIFETIME_MS[source], argb: 0, ref, ...said(words, hz, mode) };
}

/** SOTA's spots: the frequency in MHz, a call spotted many times over, its going QRT a spot too (with no frequency). */
export function fromSota(json: unknown, now: number): Spot[] {
  if (!Array.isArray(json)) return [];
  const out: { spot: Spot; off: boolean }[] = [];
  for (const j of json as Record<string, unknown>[]) {
    if (!j) continue;
    const spot = activator('sota', { call: j.activatorCallsign, ref: j.summitCode, name: j.summitName, hz: Number(j.frequency) * 1e6, mode: j.mode, words: j.comments, by: j.callsign, t: Date.parse(String(j.timeStamp ?? '')) });
    if (spot) out.push({ spot, off: String(j.type ?? '').toUpperCase() === 'QRT' || QRT.test(String(j.comments ?? '')) });
  }
  return stillOn(out, now);
}

/** SOTA's answer when it has retired the address asked: a list of one row that says so, and no spots. */
export function sotaRetired(json: unknown): boolean {
  const rows = Array.isArray(json) ? (json as (Record<string, unknown> | null)[]) : [];
  return rows.some((r) => /^deprecated$/i.test(String(r?.activatorCallsign ?? '').trim()) || /^deprecated$/i.test(String(r?.summitCode ?? '').trim()) || /\bdeprecated\b/i.test(String(r?.comments ?? '')));
}

/** WWFF's spots (spots.wwff.co: the last day's). */
export function fromWwff(json: unknown, now: number): Spot[] {
  if (!Array.isArray(json)) return [];
  const out: { spot: Spot; off: boolean }[] = [];
  for (const j of json as Record<string, unknown>[]) {
    if (!j) continue;
    const spot = activator('wwff', { call: j.activator, ref: j.reference, name: j.reference_name, hz: Number(j.frequency_khz) * 1000, mode: j.mode, words: j.remarks, by: j.spotter, t: Number(j.spot_time) * 1000 });
    if (spot) out.push({ spot, off: QRT.test(String(j.remarks ?? '')) });
  }
  return stillOn(out, now);
}

/** The server's PSKReporter answer (each sender heard on the band, once). */
export function fromPsk(json: unknown, now: number): Spot[] {
  if (!Array.isArray(json)) return [];
  return (json as Record<string, unknown>[])
    .filter((j) => typeof j?.call === 'string' && Number(j.hz) > 0)
    .map((j) => {
      const t = Number(j.timeMs) || now;
      return {
        source: 'psk' as const,
        call: String(j.call),
        hz: Number(j.hz),
        mode: String(j.mode ?? '').toUpperCase(),
        comment: `${String(j.locator ?? '')}${Number.isFinite(Number(j.snr)) && Number(j.snr) > -99 ? ` ${Number(j.snr) > 0 ? '+' : ''}${Number(j.snr)} dB` : ''}`.trim(),
        spotter: '',
        timeMs: t,
        expiresMs: t + LIFETIME_MS.psk,
        argb: 0,
        snr: Number(j.snr),
      };
    });
}

/** A FreeDV Reporter station transmitting now: its label's colour (ARGB). */
export const FREEDV_TX_ARGB = 0xfff2555a;

/** FreeDV Reporter's stations (its list, as the server keeps it: the whole of what it knows, so each change replaces
 * the source's spots, and they last as long as they're listed) as spots: every one with a frequency (`all`, the
 * source switched on), or only those transmitting now (off, while a receiver is in RADE). Its mode as the station's
 * program says it ("RADEV1"); the comment its locator, that it's transmitting, what it last heard, its message. */
export function fromFreedv(
  stations: readonly { callsign: string; grid: string; freqHz: bigint | number; mode: string; transmitting: boolean; lastTx: string; lastUpdate: string; message: string; rxCallsign: string; rxSnr: number; version: string }[],
  all: boolean,
  now: number,
): Spot[] {
  const out: Spot[] = [];
  for (const st of stations) {
    const hz = Number(st.freqHz);
    const call = st.callsign.trim().toUpperCase();
    if (!(hz > 0) || !/^[A-Z0-9/]{3,15}$/.test(call) || (!all && !st.transmitting)) continue;
    const t = Date.parse(st.transmitting ? st.lastTx || st.lastUpdate : st.lastUpdate || st.lastTx);
    const heard = st.rxCallsign ? `heard ${st.rxCallsign.toUpperCase()}${Number.isFinite(st.rxSnr) ? ` ${st.rxSnr > 0 ? '+' : ''}${Math.round(st.rxSnr)} dB` : ''}` : '';
    out.push({
      source: 'freedv',
      call,
      hz,
      mode: st.mode.trim().toUpperCase(),
      comment: [st.grid, st.transmitting ? 'transmitting' : '', heard, st.message.trim()].filter(Boolean).join(' · '),
      spotter: '',
      timeMs: Number.isFinite(t) ? Math.min(t, now) : now,
      expiresMs: now + LIFETIME_MS.freedv,
      // (transmitting: in the transmit colour, as the RADE panel's table shows them)
      argb: st.transmitting ? FREEDV_TX_ARGB : 0,
    });
  }
  return out;
}

/** A spot from the server (the cluster, RBN, or a program's through TCI). */
export function fromWire(w: { source: string; call: string; hz: bigint | number; mode: string; comment: string; spotter: string; timeMs: bigint | number; argb: number }, now: number): Spot | null {
  const source = (SOURCES as string[]).includes(w.source) ? (w.source as Source) : null;
  if (!source) return null;
  const t = Number(w.timeMs) || now;
  return { source, call: w.call, hz: Number(w.hz), mode: w.mode, comment: w.comment, spotter: w.spotter, timeMs: t, expiresMs: Math.max(now, t) + LIFETIME_MS[source], argb: w.argb, ...said(w.comment, Number(w.hz), w.mode) };
}

/** The bands PSKReporter is asked about (the server's names) and their edges. */
export const PSK_BANDS: [string, number, number][] = [
  ['2200m', 135_700, 137_800],
  ['160m', 1_800_000, 2_000_000],
  ['80m', 3_500_000, 4_000_000],
  ['60m', 5_250_000, 5_450_000],
  ['40m', 7_000_000, 7_300_000],
  ['30m', 10_100_000, 10_150_000],
  ['20m', 14_000_000, 14_350_000],
  ['17m', 18_068_000, 18_168_000],
  ['15m', 21_000_000, 21_450_000],
  ['12m', 24_890_000, 24_990_000],
  ['10m', 28_000_000, 29_700_000],
  ['6m', 50_000_000, 54_000_000],
];

/** The bands a span of frequencies touches. */
export function bandsIn(lo: number, hi: number): string[] {
  return PSK_BANDS.filter(([, a, b]) => b >= lo && a <= hi).map(([n]) => n);
}

/** What tuning to a spot sets: the receiver's mode (null: leave it), and whether the transmitter sends data. Voice
 * below 10 MHz is LSB (60 m, USB, apart). */
export function tuneFor(s: Pick<Spot, 'hz' | 'mode'>): { mode: Mode | null; data: boolean } {
  const m = s.mode.toUpperCase();
  const sideband = s.hz < 10e6 && !(s.hz >= 5.25e6 && s.hz <= 5.45e6) ? Mode.LSB : Mode.USB;
  if (m === 'CW') return { mode: Mode.CWU, data: false };
  if (m === 'SSB' || m === 'PHONE') return { mode: sideband, data: false };
  if (m === 'USB') return { mode: Mode.USB, data: false };
  if (m === 'LSB') return { mode: Mode.LSB, data: false };
  if (m === 'AM') return { mode: Mode.AM, data: false };
  if (m === 'FM') return { mode: Mode.FM, data: false };
  // FreeDV's digital voice (its programs report FREEDV; only RADE is received here)
  if (m === 'FREEDV' || m.startsWith('RADE') || m === 'FDV') return { mode: Mode.RADE, data: false };
  if (['FT8', 'FT4', 'FT2', 'FST4', 'FST4W', 'JTTY', 'JS8', 'RTTY', 'PSK', 'PSK31', 'OLIVIA', 'SSTV', 'DATA', 'DIGI', 'JT65', 'JT9', 'WSPR', 'MFSK', 'VARAC'].includes(m)) return { mode: Mode.USB, data: true };
  return { mode: null, data: false };
}

/** A spot's tooltip: who, where, the mode it says, who spotted it and their words, where it listens, and what a click
 * does (`split`: it sets split when the station works split). */
export function spotTitle(s: Spot, split = true): string {
  const t = tuneFor(s);
  const mode = t.mode === null ? '' : t.data ? ' in USB, data' : ` in ${Mode[t.mode]}`;
  const by = s.spotter ? ` (${s.spotter})` : '';
  return [
    `${s.call} · ${(s.hz / 1e3).toFixed(1)} kHz · ${s.mode || 'no mode given'}`,
    `${SOURCE_NAME[s.source]}${by}${s.comment ? `: ${s.comment}` : ''}`,
    ...(s.splitHz ? [`Listens on ${(s.splitHz / 1e3).toFixed(1)} kHz (${splitText(s.hz, s.splitHz)})`] : []),
    `Click: tune to it${mode || ' (the mode stays as it is)'}${s.splitHz && split ? ', and set split to transmit where it listens' : ''}`,
  ].join('\n');
}

/** A label placed: its spot, its left edge, its row and width (px). */
export interface Placed {
  spot: Spot;
  x: number;
  /** The spot's own x (the tick). */
  at: number;
  row: number;
  w: number;
}

/** What a spot's label says: the call, and the split if it works split ("3Y0K UP 5"). */
export const labelOf = (s: Pick<Spot, 'call' | 'hz' | 'splitHz'>): string => (s.splitHz ? `${s.call} ${splitText(s.hz, s.splitHz)}` : s.call);

/** Labels for the spots in view, newest placed first, each in the first of `rows` rows it fits without touching
 * another (2 px apart); those that fit nowhere are left out (the list has them). */
export function layout(spots: Spot[], f0: number, hzpp: number, w: number, rows: number, width: (s: Spot) => number): Placed[] {
  const inView = spots.filter((s) => {
    const x = (s.hz - f0) / hzpp;
    return x >= -1 && x <= w + 1;
  });
  inView.sort((a, b) => b.timeMs - a.timeMs);
  const used: [number, number][][] = Array.from({ length: rows }, () => []);
  const out: Placed[] = [];
  for (const s of inView) {
    const at = (s.hz - f0) / hzpp;
    const lw = width(s);
    const x = Math.max(0, Math.min(w - lw, at - lw / 2));
    for (let r = 0; r < rows; r++) {
      if (used[r]!.some(([a, b]) => x < b + 2 && x + lw > a - 2)) continue;
      used[r]!.push([x, x + lw]);
      out.push({ spot: s, x, at, row: r, w: lw });
      break;
    }
  }
  return out;
}

/** The label at a point: [x, y] in px, rows `rowH` apart from `top`. */
export function hit(placed: Placed[], x: number, y: number, top: number, rowH: number): Spot | null {
  const row = Math.floor((y - top) / rowH);
  if (row < 0) return null;
  return placed.find((p) => p.row === row && x >= p.x - 2 && x <= p.x + p.w + 2)?.spot ?? null;
}

/** An ARGB colour as CSS (null: none given). */
export function argbCss(argb: number): string | null {
  if (!argb) return null;
  const a = ((argb >>> 24) & 255) / 255;
  return `rgba(${(argb >>> 16) & 255},${(argb >>> 8) & 255},${argb & 255},${a > 0 ? a.toFixed(2) : 1})`;
}

/** How long ago, briefly: "now", "4m", "2h". */
export function age(ms: number): string {
  const m = Math.floor(Math.max(0, ms) / 60_000);
  return m < 1 ? 'now' : m < 60 ? `${m}m` : `${Math.floor(m / 60)}h`;
}

// ---------------------------------------------------------------------------------------------------------------
// RBN's rate, the clusters' consoles, and posting a spot.

/** Spots waiting their turn, the oldest first: `add` after them, at most `max` kept (the oldest go). */
export function enqueue(q: Spot[], add: Spot[], max = 2000): Spot[] {
  const out = q.concat(add);
  return out.length > max ? out.slice(out.length - max) : out;
}

/** The first `n` waiting, and the rest. */
export function dequeue(q: Spot[], n: number): [Spot[], Spot[]] {
  const k = Math.max(0, Math.floor(n));
  return [q.slice(0, k), q.slice(k)];
}

/** A console's lines: `add` after them, the last `max` kept. */
export function appendLines(lines: string[], add: string[], max = 500): string[] {
  const out = lines.concat(add);
  return out.length > max ? out.slice(out.length - max) : out;
}

/** A command a cluster is sent: printable, one line, at most 240 characters ('' if it isn't one). */
export function cleanCommand(text: string): string {
  const t = text.trim();
  return t.length <= 240 && /^[\x20-\x7e]+$/.test(t) ? t : '';
}

/** A callsign that can be spotted. */
export const spottable = (call: string): boolean => /^[A-Z0-9/]{3,15}$/.test(call) && /\d/.test(call);

/** The cluster's command posting a spot: "DX 14025.0 DL1ABC remark" ('' if the frequency or call isn't one). A
 * remark is always sent (DX Spider drops a spot without one). */
export function dxCommand(khz: number, call: string, remark: string): string {
  const c = call.trim().toUpperCase();
  if (!(khz >= 1 && khz < 500_000_000) || !spottable(c)) return '';
  const r = remark.replace(/\s+/g, ' ').trim() || 'Spotted via hl2trx';
  return cleanCommand(`DX ${khz.toFixed(1)} ${c} ${r}`);
}
