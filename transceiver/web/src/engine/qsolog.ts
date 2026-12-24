// A QSO as the decoders' sequencing logs it (FT8, FT4), into the logbook (engine/logbook.ts) as ADIF fields. Before
// there were logbooks they were kept in the session (hl2trx.qsolog): read once to move them into one.

import * as LF from './logfields';
import * as LB from './logbook';

export interface Qso {
  call: string;
  grid: string;
  /** "FT8", "FT4". */
  mode: string;
  /** The transmitted frequency (dial + audio), Hz. */
  freqHz: number;
  rptSent: string;
  rptRcvd: string;
  /** UTC ms. */
  timeOn: number;
  timeOff: number;
  myCall: string;
  myGrid: string;
  /** A note (the operator's). */
  comment: string;
}

const KEY = 'hl2trx.qsolog';

const str = (v: unknown) => (typeof v === 'string' ? v : '');
const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : 0);

function clean(v: unknown): Qso | null {
  const o = v as Record<string, unknown> | null;
  if (!o || typeof o !== 'object' || !str(o.call)) return null;
  return {
    call: str(o.call),
    grid: str(o.grid),
    mode: str(o.mode),
    freqHz: num(o.freqHz),
    rptSent: str(o.rptSent),
    rptRcvd: str(o.rptRcvd),
    timeOn: num(o.timeOn),
    timeOff: num(o.timeOff),
    myCall: str(o.myCall),
    myGrid: str(o.myGrid),
    comment: str(o.comment),
  };
}

/** The QSOs kept in the session before there were logbooks. */
export function loadOld(): Qso[] {
  try {
    const j = JSON.parse(localStorage.getItem(KEY) ?? '[]') as unknown;
    return Array.isArray(j) ? j.map(clean).filter((q): q is Qso => q !== null) : [];
  } catch {
    return [];
  }
}

/** Moved into a logbook: gone from the session. */
export function clearOld(): void {
  try {
    localStorage.removeItem(KEY);
  } catch {
    /* (storage blocked) */
  }
}

/** A QSO as ADIF fields. */
export function fields(q: Qso): Record<string, string> {
  const t = (ms: number) => new Date(ms).toISOString();
  const on = t(q.timeOn);
  const off = t(q.timeOff || q.timeOn);
  const m = LF.modeFields(q.mode);
  const f: Record<string, string> = {
    CALL: q.call,
    GRIDSQUARE: q.grid,
    MODE: m.MODE,
    SUBMODE: m.SUBMODE,
    RST_SENT: q.rptSent,
    RST_RCVD: q.rptRcvd,
    QSO_DATE: on.slice(0, 10).replace(/-/g, ''),
    TIME_ON: on.slice(11, 19).replace(/:/g, ''),
    QSO_DATE_OFF: off.slice(0, 10).replace(/-/g, ''),
    TIME_OFF: off.slice(11, 19).replace(/:/g, ''),
    FREQ: q.freqHz > 0 ? (q.freqHz / 1e6).toFixed(6) : '',
    BAND: adifBand(q.freqHz),
    STATION_CALLSIGN: q.myCall,
    MY_GRIDSQUARE: q.myGrid,
    COMMENT: q.comment,
  };
  for (const k of Object.keys(f)) if (!f[k]) delete f[k];
  return f;
}

/** A QSO logged: into the logbook this session logs into. */
export function add(q: Qso): Promise<boolean> {
  return LB.logQso(fields(q));
}

const BANDS: [number, number, string][] = [
  [135.7e3, 137.8e3, '2190m'],
  [472e3, 479e3, '630m'],
  [1.8e6, 2e6, '160m'],
  [3.5e6, 4e6, '80m'],
  [5.06e6, 5.45e6, '60m'],
  [7e6, 7.3e6, '40m'],
  [10.1e6, 10.15e6, '30m'],
  [14e6, 14.35e6, '20m'],
  [18.068e6, 18.168e6, '17m'],
  [21e6, 21.45e6, '15m'],
  [24.89e6, 24.99e6, '12m'],
  [28e6, 29.7e6, '10m'],
  [50e6, 54e6, '6m'],
  [144e6, 148e6, '2m'],
];

/** An ADIF band name, or ''. */
export function adifBand(hz: number): string {
  return BANDS.find(([lo, hi]) => hz >= lo && hz <= hi)?.[2] ?? '';
}

const field = (name: string, v: string) => (v ? `<${name}:${new TextEncoder().encode(v).length}>${v} ` : '');
const date = (ms: number) => new Date(ms).toISOString().slice(0, 10).replace(/-/g, '');
const time = (ms: number) => new Date(ms).toISOString().slice(11, 19).replace(/:/g, '');

/** One QSO as an ADIF record (the fields WSJT-X writes). */
export function adifRecord(q: Qso): string {
  return (
    field('call', q.call) +
    field('gridsquare', q.grid) +
    field('mode', q.mode) +
    field('rst_sent', q.rptSent) +
    field('rst_rcvd', q.rptRcvd) +
    field('qso_date', date(q.timeOn)) +
    field('time_on', time(q.timeOn)) +
    field('qso_date_off', date(q.timeOff)) +
    field('time_off', time(q.timeOff)) +
    field('band', adifBand(q.freqHz)) +
    field('freq', (q.freqHz / 1e6).toFixed(6)) +
    field('station_callsign', q.myCall) +
    field('my_gridsquare', q.myGrid) +
    field('comment', q.comment) +
    '<eor>'
  );
}

/** The whole log as an ADIF file. */
export function adif(list: Qso[]): string {
  return `hl2trx QSO log\n<adif_ver:5>3.1.4 <programid:6>hl2trx <eoh>\n${list.map(adifRecord).join('\n')}\n`;
}
