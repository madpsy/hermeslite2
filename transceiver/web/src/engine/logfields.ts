// The logbook's parts that are only reckoning (engine/logbook.ts has the store and the server): the fields the
// entry and the list show (one table each: a field more is a line more), ADIF's modes, and the contest logger's
// recall as a call is typed: check partial (the calls in the logs with the typed part anywhere in them), N+1 (those
// one character off), what was worked before, and dupes by the logbook's rule.
//
// A QSO is its ADIF fields by name (CALL, RST_SENT, ...): every one is kept, whether a table shows it or not.

export type Fields = Record<string, string>;

/** A field of the entry: its ADIF name, its label, how wide (characters), and whether Space types a space in it
 * (a name, a QTH) or moves on (a call, a report: as a contest logger's). */
export interface FieldDef {
  adif: string;
  label: string;
  width: number;
  /** Space types in it. */
  spaces?: boolean;
  /** In capitals as typed. */
  upper?: boolean;
  /** Shown only for a contest logbook (one with a contest or an exchange). */
  contest?: boolean;
  title?: string;
}

/** The entry's fields, in order (Space and Tab go through them so). */
export const ENTRY: FieldDef[] = [
  { adif: 'CALL', label: 'Call', width: 11, upper: true },
  { adif: 'RST_SENT', label: 'Snt', width: 4, upper: true, title: 'The report sent (empty: 59, or 599 in CW and data)' },
  { adif: 'RST_RCVD', label: 'Rcv', width: 4, upper: true, title: 'The report received (empty: 59, or 599)' },
  { adif: 'STX_STRING', label: 'Exch snt', width: 9, upper: true, contest: true, title: "The exchange sent (the logbook's, with its serial)" },
  { adif: 'SRX_STRING', label: 'Exch rcv', width: 9, upper: true, contest: true, title: 'The exchange received' },
  { adif: 'NAME', label: 'Name', width: 12, spaces: true },
  { adif: 'GRIDSQUARE', label: 'Grid', width: 7, title: 'Their locator' },
  { adif: 'QTH', label: 'QTH', width: 14, spaces: true },
  { adif: 'COMMENT', label: 'Comment', width: 22, spaces: true },
];

/** The fields the entry handles itself (frequency, mode, times): not in "other fields". */
export const OWN = ['FREQ', 'BAND', 'MODE', 'SUBMODE', 'QSO_DATE', 'TIME_ON', 'QSO_DATE_OFF', 'TIME_OFF', 'NOTES'];

/** A column of the list: a field, or something worked out from the fields. */
export interface ColumnDef {
  key: string;
  label: string;
  value: (f: Fields) => string;
  contest?: boolean;
  /** Right-aligned (numbers). */
  num?: boolean;
}

export const COLUMNS: ColumnDef[] = [
  { key: 'time', label: 'UTC', value: (f) => `${dateShown(f.QSO_DATE ?? '')} ${(f.TIME_ON ?? '').slice(0, 4).replace(/^(\d\d)(\d\d)$/, '$1:$2')}` },
  { key: 'CALL', label: 'Call', value: (f) => f.CALL ?? '' },
  { key: 'BAND', label: 'Band', value: (f) => f.BAND ?? '' },
  { key: 'FREQ', label: 'MHz', value: (f) => (f.FREQ ? Number(f.FREQ).toFixed(3) : ''), num: true },
  { key: 'MODE', label: 'Mode', value: (f) => modeOf(f) },
  { key: 'RST_SENT', label: 'Snt', value: (f) => f.RST_SENT ?? '' },
  { key: 'RST_RCVD', label: 'Rcv', value: (f) => f.RST_RCVD ?? '' },
  { key: 'STX_STRING', label: 'Exch snt', value: (f) => f.STX_STRING ?? f.STX ?? '', contest: true },
  { key: 'SRX_STRING', label: 'Exch rcv', value: (f) => f.SRX_STRING ?? f.SRX ?? '', contest: true },
  { key: 'NAME', label: 'Name', value: (f) => f.NAME ?? '' },
  { key: 'GRIDSQUARE', label: 'Grid', value: (f) => f.GRIDSQUARE ?? '' },
  { key: 'COMMENT', label: 'Comment', value: (f) => f.COMMENT ?? (f.NOTES ? '📝' : '') },
];

const dateShown = (d: string) => (d.length === 8 ? `${d.slice(0, 4)}-${d.slice(4, 6)}-${d.slice(6)}` : d);

// ---------------------------------------------------------------------------------------------------------------
// Modes

/** Submodes ADIF files under a mode (the name shown → MODE): as station/src/adif.rs. */
const SUBMODES: Record<string, string> = {
  USB: 'SSB',
  LSB: 'SSB',
  FT4: 'MFSK',
  FT2: 'MFSK',
  FST4: 'MFSK',
  FST4W: 'MFSK',
  JS8: 'MFSK',
  Q65: 'MFSK',
  MFSK16: 'MFSK',
  MFSK32: 'MFSK',
  PSK31: 'PSK',
  PSK63: 'PSK',
  PSK125: 'PSK',
  QPSK31: 'PSK',
  'OLIVIA 8/250': 'OLIVIA',
  'OLIVIA 8/500': 'OLIVIA',
  'OLIVIA 16/500': 'OLIVIA',
  'OLIVIA 32/1000': 'OLIVIA',
  DOMINOEX: 'DOMINO',
  FMHELL: 'HELL',
  FREEDV: 'DIGITALVOICE',
  DMR: 'DIGITALVOICE',
  DSTAR: 'DIGITALVOICE',
  C4FM: 'DIGITALVOICE',
  M17: 'DIGITALVOICE',
};

/** The modes offered (any other can be typed). */
export const MODES = [
  'USB',
  'LSB',
  'CW',
  'RTTY',
  'FT8',
  'FT4',
  'FT2',
  'AM',
  'FM',
  'SSB',
  'PSK31',
  'PSK63',
  'QPSK31',
  'JS8',
  'Q65',
  'FST4',
  'JT65',
  'JT9',
  'MSK144',
  'OLIVIA 8/250',
  'SSTV',
  'FREEDV',
  'DSTAR',
  'DMR',
  'C4FM',
  'HELL',
  'MFSK16',
];

/** A mode as shown ("FT4", "USB", "CW") as ADIF's MODE and SUBMODE. */
export function modeFields(name: string): { MODE: string; SUBMODE: string } {
  const n = name.trim().toUpperCase();
  const m = SUBMODES[n];
  return m ? { MODE: m, SUBMODE: n } : { MODE: n, SUBMODE: '' };
}

/** A QSO's mode as shown: its submode if it has one, else its mode. */
export function modeOf(f: Fields): string {
  return (f.SUBMODE || f.MODE || '').toUpperCase();
}

const PHONE = new Set(['SSB', 'USB', 'LSB', 'AM', 'FM', 'SAM', 'DIGITALVOICE', 'FREEDV', 'DMR', 'DSTAR', 'C4FM', 'M17']);
const DB_REPORTS = /^(FT8|FT4|FT2|FST4|FST4W|JT65|JT9|JT4|Q65|MSK144|JS8|WSPR|MFSK)$/;

/** A contest's mode group: CW, phone or data (dupes "per mode" are per group, as contest rules count them). */
export function modeGroup(mode: string): 'CW' | 'PH' | 'DG' {
  const m = mode.toUpperCase();
  return m === 'CW' ? 'CW' : PHONE.has(m) ? 'PH' : 'DG';
}

/** A mode with its data modes told apart, as contests do that count a station once on PSK63 and once on RTTY: CW, PH, or
 *  the data mode's own name, a family's speeds and submodes being one (PSK31, PSK63 and QPSK31 are PSK). */
export function modeKind(mode: string): string {
  const g = modeGroup(mode);
  if (g !== 'DG') return g;
  const m = mode.trim().toUpperCase();
  return m.includes('PSK') ? 'PSK' : (/^(MFSK|OLIVIA|CONTESTIA|DOMINO|THOR|HELL|JT65|JT4|JT9|Q65|FST4W?)(?=[^A-Z]|[A-Z]$|$)/.exec(m)?.[1] ?? m);
}

/** The report an empty Snt or Rcv gives: 59 in phone, 599 in CW and data, none where reports are dB (FT8...). */
export function defaultRst(mode: string): string {
  const m = mode.toUpperCase();
  if (!m || DB_REPORTS.test(m)) return '';
  return modeGroup(m) === 'PH' ? '59' : '599';
}

// ---------------------------------------------------------------------------------------------------------------
// Bands

const BANDS: [number, number, string][] = [
  [0.1357, 0.1378, '2190m'],
  [0.472, 0.479, '630m'],
  [1.8, 2.0, '160m'],
  [3.5, 4.0, '80m'],
  [5.06, 5.45, '60m'],
  [7.0, 7.3, '40m'],
  [10.1, 10.15, '30m'],
  [14.0, 14.35, '20m'],
  [18.068, 18.168, '17m'],
  [21.0, 21.45, '15m'],
  [24.89, 24.99, '12m'],
  [28.0, 29.7, '10m'],
  [40.0, 45.0, '8m'],
  [50.0, 54.0, '6m'],
  [70.0, 71.0, '4m'],
  [144.0, 148.0, '2m'],
  [222.0, 225.0, '1.25m'],
  [420.0, 450.0, '70cm'],
  [1240.0, 1300.0, '23cm'],
];

/** The ADIF band of a frequency (Hz), or ''. */
export function bandOf(hz: number): string {
  const mhz = hz / 1e6;
  return BANDS.find(([lo, hi]) => mhz >= lo && mhz <= hi)?.[2] ?? '';
}

/** The HF bands and 6 m, for the worked-before strip. */
export const STRIP = ['160m', '80m', '60m', '40m', '30m', '20m', '17m', '15m', '12m', '10m', '6m'];

// ---------------------------------------------------------------------------------------------------------------
// Times

const pad = (n: number, w = 2) => String(n).padStart(w, '0');

/** ADIF's date and time (YYYYMMDD, HHMMSS) for UTC ms. */
export function adifTime(ms: number): { date: string; time: string } {
  const d = new Date(ms);
  return { date: `${d.getUTCFullYear()}${pad(d.getUTCMonth() + 1)}${pad(d.getUTCDate())}`, time: `${pad(d.getUTCHours())}${pad(d.getUTCMinutes())}${pad(d.getUTCSeconds())}` };
}

/** UTC ms from ADIF's date and time, or NaN. */
export function fromAdif(date: string, time: string): number {
  if (!/^\d{8}$/.test(date) || !/^(\d{4}|\d{6})$/.test(time)) return NaN;
  return Date.UTC(+date.slice(0, 4), +date.slice(4, 6) - 1, +date.slice(6), +time.slice(0, 2), +time.slice(2, 4), time.length === 6 ? +time.slice(4) : 0);
}

/** A time as typed in the entry ("2026-12-11 13:45", "13:45", "1345": a time alone is today's, or yesterday's if
 * that would be in the future), as UTC ms; NaN if it isn't one. */
export function typedTime(s: string, now: number): number {
  const t = s.trim();
  if (!t) return NaN;
  const m = /^(?:(\d{4})-?(\d{2})-?(\d{2})[ T]+)?(\d{2}):?(\d{2})(?::?(\d{2}))?$/.exec(t);
  if (!m) return NaN;
  const [, y, mo, d, hh, mm, ss] = m;
  if (+hh! > 23 || +mm! > 59 || +(ss ?? 0) > 59) return NaN;
  const today = new Date(now);
  let ms = y ? Date.UTC(+y, +mo! - 1, +d!, +hh!, +mm!, +(ss ?? 0)) : Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), today.getUTCDate(), +hh!, +mm!, +(ss ?? 0));
  if (y && (+mo! < 1 || +mo! > 12 || +d! < 1 || +d! > 31)) return NaN;
  if (!y && ms > now + 60_000) ms -= 86_400_000;
  return ms;
}

/** A QSO's time as the entry shows it to edit ("2026-12-11 13:45:07"). */
export function shownTime(ms: number): string {
  const d = new Date(ms);
  return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())} ${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}:${pad(d.getUTCSeconds())}`;
}

// ---------------------------------------------------------------------------------------------------------------
// The index: every QSO in every logbook, briefly, as the server gives it (column by column)

export interface Index {
  version: number;
  id: number[];
  book: number[];
  call: string[];
  at: number[];
  band: string[];
  mode: string[];
  /** Their locator as logged, or ''. */
  grid: string[];
  /** 1: confirmed (a QSL or LoTW received), 0 not; missing from an older server: none confirmed. */
  conf?: number[];
  /** Their US state or province as logged ('' none), and CQ zone (0 none); missing from an older server. */
  state?: string[];
  cqz?: number[];
  /** The exchange received, as logged. */
  exch?: string[];
}

export const EMPTY_INDEX: Index = { version: 0, id: [], book: [], call: [], at: [], band: [], mode: [], grid: [] };

/** The index made ready to look in: its rows by call, and its calls (each once, sorted). */
export interface Lookup {
  idx: Index;
  byCall: Map<string, number[]>;
  calls: string[];
}

export function lookupOf(idx: Index): Lookup {
  const byCall = new Map<string, number[]>();
  idx.call.forEach((c, i) => {
    const l = byCall.get(c);
    if (l) l.push(i);
    else byCall.set(c, [i]);
  });
  return { idx, byCall, calls: [...byCall.keys()].sort() };
}

// ---------------------------------------------------------------------------------------------------------------
// Recall

/** A typed call as matched: capitals, no spaces; '?' stands for any one character (as in a contest logger). */
const typedCall = (s: string) => s.toUpperCase().replace(/\s+/g, '');

/** Check partial: the calls with the typed part anywhere in them (from 2 characters typed), exact first, then
 * those starting with it, then the rest, each alphabetically; at most `max`. */
export function partial(calls: readonly string[], typed: string, max = 60): string[] {
  const t = typedCall(typed);
  if (t.replace(/\?/g, '').length < 2) return [];
  const re = t.includes('?') ? new RegExp(t.replace(/[.*+^${}()|[\]\\/]/g, '\\$&').replace(/\?/g, '.')) : null;
  const exact: string[] = [];
  const starts: string[] = [];
  const within: string[] = [];
  for (const c of calls) {
    if (c === t) exact.push(c);
    else if (re ? re.test(c) : c.includes(t)) (re ? re.exec(c)?.index === 0 : c.startsWith(t)) ? starts.push(c) : within.push(c);
    if (exact.length + starts.length >= max && starts.length >= max) break;
  }
  return [...exact, ...starts, ...within].slice(0, max);
}

/** Whether two calls are one edit apart (a character changed, added or left out). */
export function oneOff(a: string, b: string): boolean {
  if (a === b) return false;
  const la = a.length;
  const lb = b.length;
  if (Math.abs(la - lb) > 1) return false;
  let i = 0;
  while (i < la && i < lb && a[i] === b[i]) i++;
  if (la === lb) return a.slice(i + 1) === b.slice(i + 1);
  return la > lb ? a.slice(i + 1) === b.slice(i) : a.slice(i) === b.slice(i + 1);
}

/** N+1: the calls one character off the typed one (from 3 typed), alphabetically; at most `max`. */
export function nPlusOne(calls: readonly string[], typed: string, max = 30): string[] {
  const t = typedCall(typed);
  if (t.length < 3 || t.includes('?')) return [];
  const out: string[] = [];
  for (const c of calls) {
    if (oneOff(c, t)) {
      out.push(c);
      if (out.length >= max) break;
    }
  }
  return out;
}

/** One QSO of a call, from the index. */
export interface Worked {
  id: number;
  book: number;
  at: number;
  band: string;
  mode: string;
}

/** A call's QSOs (every logbook's), latest first. */
export function workedOf(lu: Lookup, call: string): Worked[] {
  const rows = lu.byCall.get(typedCall(call)) ?? [];
  return rows.map((i) => ({ id: lu.idx.id[i]!, book: lu.idx.book[i]!, at: lu.idx.at[i]!, band: lu.idx.band[i]!, mode: lu.idx.mode[i]! })).sort((a, b) => b.at - a.at);
}

/** How a logbook counts dupes: not at all (worked before is only shown), once a band and mode (group), once a band and
 * mode with the data modes apart, once a band, once in all. `said`: in the log window's line. */
export type DupeRule = 'none' | 'band-mode' | 'band-each' | 'band' | 'once';
export const DUPE_RULES: { id: DupeRule; label: string; said: string }[] = [
  { id: 'none', label: 'No dupes (everyday)', said: '' },
  { id: 'band-mode', label: 'Once a band on CW, phone, data', said: 'once a band on CW, phone and data' },
  { id: 'band-each', label: 'Once a band on CW, phone, each data mode', said: 'once a band on CW, phone and each data mode' },
  { id: 'band', label: 'Once a band, any mode', said: 'once a band' },
  { id: 'once', label: 'Once only', said: 'once only' },
];

/** How far back a QSO makes a dupe, in hours (0: the whole logbook), for a logbook kept for a contest that comes again. */
export const DUPE_HOURS: { h: number; label: string }[] = [
  { h: 0, label: 'The whole logbook' },
  { h: 1, label: '1 hour' },
  { h: 3, label: '3 hours' },
  { h: 12, label: '12 hours' },
  { h: 24, label: '24 hours' },
  { h: 48, label: '2 days' },
  { h: 120, label: '5 days' },
];

/** One of the RSGB's contests: its datamodes events count a station on PSK63 and on RTTY, and want PSK's own code in the
 *  Cabrillo log (rsgbcc.org's rules). */
export const isRsgb = (contest: string): boolean => /^RSGB\b/i.test(contest.trim());

/** What two QSOs with a station have in common to be dupes by a rule. */
export function dupeSlot(rule: DupeRule, band: string, mode: string): string {
  return rule === 'once' ? '' : rule === 'band' ? band : `${band}|${rule === 'band-each' ? modeKind(mode) : modeGroup(mode)}`;
}

/** A logbook's rule, and how far back it looks (hours; 0 the whole logbook) from `at`. */
export interface Dupes {
  rule: DupeRule;
  hours: number;
  at: number;
}

/** The QSO that makes this one a dupe in its logbook, or null. `except`: the QSO being edited. */
export function dupeOf(worked: readonly Worked[], book: number, band: string, mode: string, d: Dupes, except: number | null = null): Worked | null {
  if (d.rule === 'none') return null;
  const slot = dupeSlot(d.rule, band, mode);
  return worked.find((w) => w.book === book && w.id !== except && dupeSlot(d.rule, w.band, w.mode) === slot && (!d.hours || Math.abs(d.at - w.at) <= d.hours * 3_600_000)) ?? null;
}

/** A logbook's next serial: one more than its QSOs. */
export function nextSerial(idx: Index, book: number): number {
  let n = 0;
  for (const b of idx.book) if (b === book) n++;
  return n + 1;
}

/** The exchange sent from the logbook's ("#" its serial, as 001: "599 #" is a report and serial, "14" a zone). */
export function exchangeSent(template: string, serial: number): string {
  return template.trim().toUpperCase().replace(/#/g, String(serial).padStart(3, '0'));
}

// ---------------------------------------------------------------------------------------------------------------
// An entry as a QSO

/** The entry: the fields typed (every field of a QSO being edited too, those not shown among them), the mode and
 * frequency (empty, 0: the radio's as it is), the time (empty: when logged). */
export interface Draft {
  f: Fields;
  mode: string;
  freqHz: number;
  when: string;
  /** The QSO being edited (its id and logbook), or null for a new one. */
  editing: { id: number; book: number } | null;
}

export const EMPTY_DRAFT: Draft = { f: {}, mode: '', freqHz: 0, when: '', editing: null };

/** A QSO being edited as an entry. */
export function draftOf(id: number, book: number, f: Fields): Draft {
  const at = fromAdif(f.QSO_DATE ?? '', f.TIME_ON ?? '');
  return { f: { ...f }, mode: modeOf(f), freqHz: f.FREQ ? Math.round(Number(f.FREQ) * 1e6) || 0 : 0, when: Number.isFinite(at) ? shownTime(at) : '', editing: { id, book } };
}

/** What the entry is logged with besides: the radio's frequency and mode now, the station (the session's, for a
 * logbook without its own), the sent exchange's template and serial. */
export interface Context {
  now: number;
  radioHz: number;
  radioMode: string;
  myCall: string;
  myGrid: string;
  /** The logbook's own call and locator (they win; the server adds them). */
  bookCall: string;
  bookGrid: string;
  exch: string;
  serial: number;
  /** The report worked out from what the transmitting receiver heard lately (RST: "579"), or ''. */
  heardRst?: string;
  /** The logbook's own references (a park, a summit... activated), by field: put on each new QSO. */
  myRefs?: Record<string, string>;
}

/** The station's own references a logbook may give its QSOs (ADIF's MY_ fields): a park, summit, nature reserve,
 * island, or another programme's (MY_SIG: its name, MY_SIG_INFO: the reference). */
export const MY_REF_FIELDS: readonly { key: string; label: string; hint: string }[] = [
  { key: 'MY_POTA_REF', label: 'POTA park', hint: 'The park activated (US-0001; two-fers with a comma: US-0001,US-0002)' },
  { key: 'MY_SOTA_REF', label: 'SOTA summit', hint: 'The summit activated (G/LD-001)' },
  { key: 'MY_WWFF_REF', label: 'WWFF', hint: 'The WWFF area activated (GFF-0001)' },
  { key: 'MY_IOTA', label: 'IOTA', hint: 'The island group operated from (EU-005)' },
];

/** POTA references as they're kept: capitals, comma-separated without spaces, none empty ("us-0001 , us-0002" is
 *  "US-0001,US-0002"). */
export function normalizePotaRefs(v: string | undefined): string {
  return (v ?? '')
    .trim()
    .toUpperCase()
    .split(/\s*,\s*/)
    .filter((p) => p !== '')
    .join(',');
}

/** The logbook's own references (MY_REF_FIELDS) put on a QSO that doesn't give them: in capitals, the parks
 *  normalised. */
export function stampMyRefs(f: Fields, mine: Record<string, string> | undefined): void {
  for (const { key } of MY_REF_FIELDS) {
    const v = key === 'MY_POTA_REF' ? normalizePotaRefs(mine?.[key]) : (mine?.[key] ?? '').trim().toUpperCase();
    if (v && !f[key]) f[key] = v;
  }
}

/** The report sent an empty Snt gives: what was heard (RS in phone, RST in CW and data), else 59 or 599; none where
 * reports are dB (FT8...). */
export function reportSent(mode: string, heardRst = ''): string {
  const def = defaultRst(mode);
  if (!def || !/^[1-5][1-9][1-9]$/.test(heardRst)) return def;
  return modeGroup(mode) === 'PH' ? heardRst.slice(0, 2) : heardRst;
}

/** The entry as a QSO's fields, or why it can't be logged. */
export function qsoFields(d: Draft, c: Context): { fields: Fields } | { error: string } {
  const f: Fields = {};
  for (const [k, v] of Object.entries(d.f)) {
    const t = (v ?? '').trim();
    if (t) f[k] = t;
  }
  f.CALL = typedCall(f.CALL ?? '');
  if (!f.CALL) return { error: 'a call first' };
  if (f.POTA_REF) f.POTA_REF = normalizePotaRefs(f.POTA_REF);
  if (!/^[A-Z0-9/]{3,}$/.test(f.CALL) || !/\d/.test(f.CALL)) return { error: `${f.CALL} isn't a call` };
  const me = (f.STATION_CALLSIGN || c.myCall || c.bookCall).trim().toUpperCase();
  if (me && f.CALL === me) return { error: `${f.CALL} is this station's own callsign: a QSO is with another station` };
  const mode = (d.mode || c.radioMode).trim().toUpperCase();
  delete f.MODE;
  delete f.SUBMODE;
  if (mode) {
    const m = modeFields(mode);
    f.MODE = m.MODE;
    if (m.SUBMODE) f.SUBMODE = m.SUBMODE;
  }
  const hz = d.freqHz || (d.editing ? 0 : c.radioHz);
  if (hz > 0) {
    f.FREQ = (hz / 1e6).toFixed(6);
    const b = bandOf(hz);
    if (b) f.BAND = b;
    else delete f.BAND;
  } else if (!d.editing) delete f.FREQ;
  let start = c.now;
  if (d.when.trim()) {
    start = typedTime(d.when, c.now);
    if (!Number.isFinite(start)) return { error: `${d.when.trim()} isn't a time (2026-12-11 13:45, or 13:45 today)` };
  }
  // the end: when logged (a new one); an edited one keeps how long it was
  let end = c.now;
  if (d.editing) {
    const was = fromAdif(d.f.QSO_DATE ?? '', d.f.TIME_ON ?? '');
    const wasEnd = fromAdif(d.f.QSO_DATE_OFF || d.f.QSO_DATE || '', d.f.TIME_OFF ?? '');
    end = Number.isFinite(was) && Number.isFinite(wasEnd) && wasEnd >= was ? start + (wasEnd - was) : start;
  } else if (d.when.trim()) end = start;
  const s = adifTime(start);
  const e = adifTime(end);
  f.QSO_DATE = s.date;
  f.TIME_ON = s.time;
  f.QSO_DATE_OFF = e.date;
  f.TIME_OFF = e.time;
  const rst = defaultRst(mode);
  const sent = d.editing ? rst : reportSent(mode, c.heardRst);
  if (!f.RST_SENT && sent) f.RST_SENT = sent;
  if (!f.RST_RCVD && rst) f.RST_RCVD = rst;
  if (!d.editing) {
    // (the session's callsign: a logbook of another refuses it; none: the logbook's, from the server)
    if (c.myCall && !f.STATION_CALLSIGN) f.STATION_CALLSIGN = c.myCall;
    if (!c.bookGrid && c.myGrid && !f.MY_GRIDSQUARE) f.MY_GRIDSQUARE = c.myGrid;
    stampMyRefs(f, c.myRefs);
    // a serial contest: the serial sent as a number too (and received, if the exchange starts with one)
    if (c.exch.includes('#')) {
      const num = (s: string) => /^\d+/.exec(s.replace(/^5[1-9N]{1,2}\s+/i, ''))?.[0];
      const sx = num(f.STX_STRING ?? '');
      if (sx) f.STX = String(Number(sx));
      const rx = num(f.SRX_STRING ?? '');
      if (rx) f.SRX = String(Number(rx));
    }
  }
  return { fields: f };
}

/** A logbook's rate: its QSOs in the last 10 minutes and the last hour (by their start). */
export function rates(idx: Index, book: number, now: number): { last10: number; last60: number } {
  let last10 = 0;
  let last60 = 0;
  for (let i = idx.at.length - 1; i >= 0; i--) {
    if (idx.book[i] !== book) continue;
    const age = now - idx.at[i]!;
    if (age < 0 || age > 3_600_000) continue;
    last60++;
    if (age <= 600_000) last10++;
  }
  return { last10, last60 };
}

/** A logbook's QSOs by band, the bands in order (those with none left out). */
export function bandCounts(idx: Index, book: number): [string, number][] {
  const n = new Map<string, number>();
  idx.band.forEach((b, i) => idx.book[i] === book && n.set(b || '?', (n.get(b || '?') ?? 0) + 1));
  const order = BANDS.map((b) => b[2]);
  return [...n.entries()].sort((a, b) => (order.indexOf(a[0]) + 1 || 99) - (order.indexOf(b[0]) + 1 || 99));
}

/** How a decoded call stands against the logbook: a dupe by its rule; a new multiplier in its contest (logbook.ts says); worked on this band and mode (group) in it;
 * worked in it on another band or mode; worked only in another logbook; or null (new). */
export type Mark = 'dupe' | 'b4' | 'mult' | 'book' | 'other' | null;

export function markOf(worked: readonly Worked[], book: number, band: string, mode: string, d: Dupes): Mark {
  if (!worked.length) return null;
  if (dupeOf(worked, book, band, mode, d)) return 'dupe';
  const here = worked.filter((w) => w.book === book);
  const same = d.rule === 'band-each' ? modeKind : modeGroup;
  if (here.some((w) => w.band === band && same(w.mode) === same(mode))) return 'b4';
  return here.length ? 'book' : 'other';
}

export const MARK_LABEL: Record<Exclude<Mark, null>, string> = { dupe: 'DUPE', b4: 'B4', mult: 'MULT', book: 'W', other: 'w' };
export const MARK_TITLE: Record<Exclude<Mark, null>, string> = {
  dupe: 'a dupe in this logbook',
  b4: 'worked before on this band and mode, in this logbook',
  mult: 'a new multiplier in this contest',
  book: 'worked in this logbook, on another band or mode',
  other: 'worked, in another logbook',
};

/** Check partial over the logs' calls, then the Super Check Partial list's (those not in the logs): at most `max`
 * in all. */
export function partialBoth(logCalls: readonly string[], scp: readonly string[], typed: string, max = 60): { call: string; scp: boolean }[] {
  const a = partial(logCalls, typed, max);
  const seen = new Set(a);
  const b = partial(scp, typed, max * 2).filter((c) => !seen.has(c));
  return [...a.map((call) => ({ call, scp: false })), ...b.map((call) => ({ call, scp: true }))].slice(0, max);
}

/** N+1 over both, the same way. */
export function nPlusOneBoth(logCalls: readonly string[], scp: readonly string[], typed: string, max = 30): { call: string; scp: boolean }[] {
  const a = nPlusOne(logCalls, typed, max);
  const seen = new Set(a);
  const b = nPlusOne(scp, typed, max * 2).filter((c) => !seen.has(c));
  return [...a.map((call) => ({ call, scp: false })), ...b.map((call) => ({ call, scp: true }))].slice(0, max);
}

/** A name as written: QRZ's in capitals ("NATHAN") made "Nathan"; one already in mixed case left as it is. */
function nameCase(s: string): string {
  return s === s.toUpperCase() ? s.toLowerCase().replace(/(^|[\s'-])(\p{L})/gu, (_, a: string, b: string) => a + b.toUpperCase()) : s;
}

/** QRZ.com's record (its fields as it names them) into a QSO's empty fields: the name, QTH, grid (a more precise one
 * in place of a 4-character one it agrees with), country, DXCC, zones, state. */
export function qrzInto(f: Fields, r: Record<string, string>): Fields {
  const out = { ...f };
  const put = (k: string, v: string | undefined) => {
    const t = (v ?? '').trim();
    if (t && !(out[k] ?? '').trim()) out[k] = t;
  };
  const name = [r.fname, r.name]
    .map((x) => (x ?? '').trim())
    .filter(Boolean)
    .join(' ');
  put('NAME', name ? nameCase(name) : '');
  put('QTH', r.addr2);
  const g = (r.grid ?? '').trim();
  const have = (out.GRIDSQUARE ?? '').trim();
  if (g && have && g.length > have.length && g.toUpperCase().startsWith(have.toUpperCase())) out.GRIDSQUARE = g;
  else put('GRIDSQUARE', g);
  put('COUNTRY', r.country);
  put('DXCC', r.dxcc);
  put('CQZ', r.cqzone);
  put('ITUZ', r.ituzone);
  put('STATE', r.state);
  return out;
}

/** Whether a call as typed looks whole enough to look up (a digit, ending in a letter, 3 or more). */
export function lookupable(call: string): boolean {
  const c = call
    .trim()
    .toUpperCase()
    .replace(/\/(P|M|MM|AM|QRP|\d)$/, '');
  return /^[A-Z0-9/]{3,}$/.test(c) && /\d/.test(c) && /[A-Z]$/.test(c);
}
