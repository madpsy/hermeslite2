// The bookmarks (the server keeps them: station::bookmarks, shared by every page): what one holds, the lists' order
// and search, their markers' places over the spectrum, and files of them, ours (JSON, CSV) and other programs' CSV.

import { Mode } from '../wire/gen/control_pb';

/** What one may set besides its frequency, mode and filter; one that isn't there is left as it is at a recall. */
export interface Settings {
  /** The CW pitch, Hz. */
  pitch?: number;
  /** As the receiver's (wire Agc; the speed by its number). */
  agc?: { speed: number; gainDb?: number; hangMs?: number; recoveryDbS?: number; targetDb?: number; maxGainDb?: number };
  squelch?: { on: boolean; snrDb: number; hangMs?: number };
  nr?: { enabled: boolean; strength: number; model?: number };
  nb?: { kind: number; level: number; fill?: number };
  /** The automatic notch. */
  anf?: boolean;
  /** The tuning step (its mode's), Hz. */
  step?: number;
  rit?: { on: boolean; hz: number };
  /** The transmitter's offset, Hz (on the other VFO); 0: split off. */
  split?: number;
  /** A decoder to start (engine/decoders/spec.ts AnyMode). */
  decoder?: string;
}
export type SettingKey = keyof Settings;
export const SETTING_KEYS: SettingKey[] = ['pitch', 'agc', 'squelch', 'nr', 'nb', 'anf', 'step', 'rit', 'split', 'decoder'];

/** What the operator writes (a new one). `hz`: on the air. `mode`: by its name, '' left as it is; low and high: the
 * filter's edges, null the mode's usual one. */
export interface Draft {
  name: string;
  hz: number;
  mode: string;
  low: number | null;
  high: number | null;
  set: Settings;
  group: string;
  colour: string;
  notes: string;
  shown: boolean;
}
export interface Bookmark extends Draft {
  id: number;
  created_ms: number;
  updated_ms: number;
  used_ms: number;
}

/** As many as the server keeps. */
export const MAX_COUNT = 5000;
export const MAX_NAME = 80;
export const MAX_GROUP = 40;
export const MAX_HZ = 500e9;
export const MAX_EDGE = 24_000;
export const MODE_NAMES = ['LSB', 'USB', 'CWL', 'CWU', 'AM', 'SAM', 'FM', 'RADE', 'IQ'];
/** The colours offered, by name (never told by the colour alone), and the one a bookmark has if it says none. */
export const COLOURS: [string, string][] = [
  ['#ffb454', 'Amber'],
  ['#ff7a70', 'Red'],
  ['#ff9ad5', 'Pink'],
  ['#c4a1ff', 'Violet'],
  ['#7fb8ff', 'Blue'],
  ['#5fd7d0', 'Teal'],
  ['#8fdc7a', 'Green'],
  ['#d8dde3', 'White'],
];
export const DEFAULT_COLOUR = '#ff9ad5';

export const blank = (p: Partial<Draft> = {}): Draft => ({ name: '', hz: 0, mode: '', low: null, high: null, set: {}, group: '', colour: '', notes: '', shown: true, ...p });

export const modeOf = (name: string): Mode | null => (MODE_NAMES.includes(name) ? (Mode[name as keyof typeof Mode] as Mode) : null);
export const modeName = (m: Mode | undefined): string => (m !== undefined && MODE_NAMES.includes(Mode[m] ?? '') ? Mode[m]! : '');

/** A frequency to read, in full to the Hz where it needs it: "14.074.00", "7.100.125". */
export function fmt(hz: number): string {
  const h = Math.round(hz);
  const s = String(h % 1e6).padStart(6, '0');
  return `${Math.floor(h / 1e6)}.${s.slice(0, 3)}.${s.slice(5) === '0' ? s.slice(3, 5) : s.slice(3)}`;
}

/** As typed, to Hz: "14.074", "14.074.00", "7074", "7074 kHz", "14074000 Hz", "14,074.5". Bare: over 100 000 is Hz,
 * from 500 kHz, under MHz. Null: not one. */
export function parseHz(text: string): number | null {
  const m = /^([\d.,' ]*\d)\s*(hz|khz|mhz|ghz|k|m)?$/i.exec(text.trim());
  if (!m) return null;
  const unit = (m[2] ?? '').toLowerCase();
  let n = m[1]!.replace(/[ ']/g, '');
  const dots = n.split('.');
  // (the dial's own grouping: 14.074.00)
  if (dots.length === 3 && !unit && !n.includes(',')) {
    if (!/^\d+\.\d{3}\.\d{1,3}$/.test(n)) return null;
    return ok(Number(dots[0]) * 1e6 + Number(dots[1]) * 1e3 + Number(dots[2]!.padEnd(3, '0')));
  }
  if (dots.length > 2) return null;
  // (a comma: the decimal one alone, "7,074"; the thousands' beside a point, or twice)
  if (n.includes(',')) n = dots.length === 1 && n.split(',').length === 2 ? n.replace(',', '.') : n.replace(/,/g, '');
  const v = Number(n);
  if (!Number.isFinite(v)) return null;
  const k = unit === 'hz' ? 1 : unit === 'ghz' ? 1e9 : unit[0] === 'k' ? 1e3 : unit[0] === 'm' ? 1e6 : v > 100_000 ? 1 : v >= 500 ? 1e3 : 1e6;
  return ok(v * k);
}
const ok = (hz: number): number | null => (Math.round(hz) >= 1 && hz <= MAX_HZ ? Math.round(hz) : null);

/** What's wrong with one, by the field it's in ({}: nothing); as the server checks. */
export function problems(d: Draft): Partial<Record<'name' | 'hz' | 'filter' | 'group', string>> {
  const e: ReturnType<typeof problems> = {};
  if (!d.name.trim()) e.name = 'It needs a name';
  else if (d.name.trim().length > MAX_NAME) e.name = `At most ${MAX_NAME} characters`;
  if (!(d.hz >= 1 && d.hz <= MAX_HZ)) e.hz = 'Not a frequency: 14.074, 7074 kHz…';
  if (d.group.trim().length > MAX_GROUP) e.group = `At most ${MAX_GROUP} characters`;
  if (d.mode && (d.low !== null || d.high !== null)) {
    if (d.low === null || d.high === null || Number.isNaN(d.low) || Number.isNaN(d.high)) e.filter = 'Both edges, or neither (the mode’s usual filter)';
    else if (d.low >= d.high) e.filter = 'The low edge must be under the high one';
    else if (d.low < -MAX_EDGE || d.high > MAX_EDGE) e.filter = 'At most 24 kHz either side';
  }
  return e;
}

/** One as the server sends it, or null: anything missing filled in, so an older or newer server's doesn't break the page. */
export function fromServer(v: unknown): Bookmark | null {
  const b = v as Partial<Bookmark> | null;
  if (!b || typeof b !== 'object' || typeof b.id !== 'number' || !(Number(b.hz) > 0)) return null;
  const n = (x: unknown) => (typeof x === 'number' && Number.isFinite(x) ? x : 0);
  return {
    ...blank(),
    id: b.id,
    name: String(b.name ?? ''),
    hz: Number(b.hz),
    mode: modeOf(String(b.mode ?? '')) === null ? '' : b.mode!,
    low: typeof b.low === 'number' ? b.low : null,
    high: typeof b.high === 'number' ? b.high : null,
    set: b.set && typeof b.set === 'object' ? b.set : {},
    group: String(b.group ?? ''),
    colour: String(b.colour ?? ''),
    notes: String(b.notes ?? ''),
    shown: b.shown !== false,
    created_ms: n(b.created_ms),
    updated_ms: n(b.updated_ms),
    used_ms: n(b.used_ms),
  };
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** What an edit changed, and nothing else: another page's change to the rest of it stands. The mode and the filter's
 * edges go together (edges are a mode's); a setting taken off is null. */
export function patchOf(was: Draft, now: Draft): Record<string, unknown> {
  const p: Record<string, unknown> = {};
  for (const k of ['name', 'hz', 'group', 'colour', 'notes', 'shown'] as const) if (!same(was[k], now[k])) p[k] = now[k];
  if (was.mode !== now.mode || was.low !== now.low || was.high !== now.high) Object.assign(p, { mode: now.mode, low: now.low, high: now.high });
  const set: Record<string, unknown> = {};
  for (const k of SETTING_KEYS) if (!same(was.set[k], now.set[k])) set[k] = now.set[k] ?? null;
  if (Object.keys(set).length) p.set = set;
  return p;
}

// ---- the lists

export type SortBy = 'freq' | 'name' | 'recent';
/** When it was last used, or else made. */
export const recent = (b: Pick<Bookmark, 'used_ms' | 'created_ms'>) => Math.max(b.used_ms, b.created_ms);

export function sorted(list: readonly Bookmark[], by: SortBy): Bookmark[] {
  const f = (a: Bookmark, b: Bookmark) => a.hz - b.hz || a.id - b.id;
  return [...list].sort(by === 'name' ? (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }) || f(a, b) : by === 'recent' ? (a, b) => recent(b) - recent(a) || f(a, b) : f);
}

/** Every word typed is in its name, group, notes, mode or frequency ("7.1", "7100"). */
export function matches(b: Bookmark, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const text = `${b.name} ${b.group} ${b.notes} ${b.mode} ${fmt(b.hz)} ${b.hz / 1e6} ${b.hz / 1e3}`.toLowerCase();
  return words.every((w) => text.includes(w));
}

/** The groups there are, by name, with how many are in each; those in none last, as ''. */
export function groupsOf(list: readonly Bookmark[]): { name: string; count: number }[] {
  const n = new Map<string, number>();
  for (const b of list) n.set(b.group, (n.get(b.group) ?? 0) + 1);
  return [...n].map(([name, count]) => ({ name, count })).sort((a, b) => Number(!a.name) - Number(!b.name) || a.name.localeCompare(b.name));
}

/** The next one up (1) or down (-1) from a frequency, round at the ends. `last`: the one last tuned to, while the
 * receiver is still on it (several on one frequency are gone through in turn). */
export function nextOf(list: readonly Bookmark[], hz: number, dir: number, last: number | null = null): Bookmark | null {
  const l = sorted(list, 'freq');
  if (!l.length) return null;
  const at = l.findIndex((b) => b.id === last && Math.abs(b.hz - hz) < 1);
  if (at >= 0) return l[(at + Math.sign(dir) + l.length) % l.length]!;
  return dir > 0 ? (l.find((b) => b.hz > hz + 0.5) ?? l[0]!) : (l.findLast((b) => b.hz < hz - 0.5) ?? l[l.length - 1]!);
}

/** Its filter's width to read ("2.7k", "500"), '' without one. */
export function widthText(b: Pick<Draft, 'low' | 'high'>): string {
  if (b.low === null || b.high === null) return '';
  const w = b.high - b.low;
  return w >= 1000 ? `${+(w / 1000).toFixed(2)}k` : String(w);
}

const AGC_NAMES: Record<number, string> = { 1: 'off', 2: 'fast', 3: 'medium', 4: 'slow' };
const signed = (hz: number) => (Math.abs(hz) >= 1000 ? `${hz < 0 ? '−' : '+'}${+(Math.abs(hz) / 1000).toFixed(3)} kHz` : `${hz < 0 ? '−' : '+'}${Math.abs(hz)} Hz`);
/** What else it sets, a few words each. */
export function settingsText(s: Settings): string[] {
  const out: string[] = [];
  if (s.pitch) out.push(`CW pitch ${s.pitch} Hz`);
  if (s.agc) out.push(`AGC ${AGC_NAMES[s.agc.speed] ?? 'set'}`);
  if (s.squelch) out.push(s.squelch.on ? `squelch ${Math.round(s.squelch.snrDb)} dB` : 'squelch off');
  if (s.nr) out.push(s.nr.enabled ? `NR ${Math.round(s.nr.strength * 100)}%` : 'NR off');
  if (s.nb) out.push(s.nb.kind ? `NB${s.nb.kind === 2 ? '2' : ''} ${Math.round(s.nb.level)}` : 'NB off');
  if (s.anf !== undefined) out.push(`auto notch ${s.anf ? 'on' : 'off'}`);
  if (s.step) out.push(`step ${s.step >= 1000 ? `${s.step / 1000} kHz` : `${s.step} Hz`}`);
  if (s.rit) out.push(s.rit.on ? `RIT ${signed(s.rit.hz)}` : 'RIT off');
  if (s.split !== undefined) out.push(s.split ? `split ${signed(s.split)}` : 'split off');
  if (s.decoder) out.push(`${s.decoder.toUpperCase()} decoder`);
  return out;
}

// ---- the markers over the spectrum

/** One to mark, where it is on the pane's frequencies (a transverter's: its IF). */
export interface Mark {
  id: number;
  name: string;
  hz: number;
  /** The filter's edges there, or null. */
  band: [number, number] | null;
  colour: string;
  /** Which keeps its label where they crowd (the most lately used). */
  rank: number;
  /** What its tooltip says. */
  title: string;
}

/** A marker placed: its x, and its label's box in a row (up from the foot), or, with no room for one, null. */
export interface PlacedMark {
  mark: Mark;
  at: number;
  label: { x: number; w: number; row: number } | null;
}

export const LABEL_CHARS = 18;
export const labelOf = (name: string) => (name.length > LABEL_CHARS ? `${name.slice(0, LABEL_CHARS - 1).trimEnd()}…` : name);

/** The marks in view (`marks` by frequency), with labels in up to `rows` rows, none touching another: the highest
 * ranked first, whatever's in view, so a label doesn't come and go as the pane pans. */
export function layoutMarks(marks: readonly Mark[], f0: number, hzpp: number, w: number, rows: number, width: (m: Mark) => number): PlacedMark[] {
  const first = (hz: number) => {
    let lo = 0;
    let hi = marks.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (marks[mid]!.hz < hz) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  };
  const out: PlacedMark[] = [];
  for (let i = first(f0 - hzpp); i < marks.length && marks[i]!.hz <= f0 + (w + 1) * hzpp; i++) out.push({ mark: marks[i]!, at: (marks[i]!.hz - f0) / hzpp + 0.5, label: null });
  const used: [number, number][][] = Array.from({ length: Math.max(0, rows) }, () => []);
  for (const p of [...out].sort((a, b) => b.mark.rank - a.mark.rank || a.mark.id - b.mark.id)) {
    const lw = width(p.mark);
    const x = Math.max(0, Math.min(w - lw, p.at - lw / 2));
    const row = used.findIndex((r) => r.every(([a, b]) => x >= b + 3 || x + lw <= a - 3));
    if (row < 0) continue;
    used[row]!.push([x, x + lw]);
    p.label = { x, w: lw, row };
  }
  return out;
}

/** The markers at a point, the nearest first: a label's box, or, on the line of ticks (`y0`..`y1`), those within
 * `slop` px. `rowTop`: the top of a row of labels, `rowH` high. */
export function marksAt(placed: readonly PlacedMark[], x: number, y: number, rowTop: (row: number) => number, rowH: number, y0: number, y1: number, slop: number): Mark[] {
  const on = placed.find((p) => p.label && x >= p.label.x - 1 && x <= p.label.x + p.label.w + 1 && y >= rowTop(p.label.row) && y < rowTop(p.label.row) + rowH);
  if (on) return [on.mark];
  if (y < y0 || y > y1) return [];
  return placed
    .filter((p) => Math.abs(p.at - x) <= slop)
    .sort((a, b) => Math.abs(a.at - x) - Math.abs(b.at - x) || b.mark.rank - a.mark.rank)
    .map((p) => p.mark);
}

// ---- files

export const FORMAT = 'hl2trx.bookmarks';

/** What a file or a copy holds of one: all but what's this server's (its id and times). */
export function draftOf(b: Draft): Draft {
  const { name, hz, mode, low, high, set, group, colour, notes, shown } = b;
  return { name, hz, mode, low, high, set, group, colour, notes, shown };
}

export function toJson(list: readonly Bookmark[], exportedAt: string): string {
  return JSON.stringify({ format: FORMAT, version: 1, exportedAt, bookmarks: list.map(draftOf) }, null, 2);
}

const CSV_HEAD = ['Name', 'Frequency (Hz)', 'Mode', 'Filter low (Hz)', 'Filter high (Hz)', 'Group', 'Colour', 'Notes', 'Shown', 'Settings'];
const cell = (v: unknown) => {
  const s = String(v ?? '');
  return /[",;\t\r\n]|^\s|\s$/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
};
export function toCsv(list: readonly Bookmark[]): string {
  const rows = list.map((b) => [b.name, b.hz, b.mode, b.low, b.high, b.group, b.colour, b.notes, b.shown ? 'yes' : 'no', Object.keys(b.set).length ? JSON.stringify(b.set) : '']);
  return [CSV_HEAD, ...rows].map((r) => r.map(cell).join(',')).join('\r\n') + '\r\n';
}

/** A CSV text's rows (quotes, newlines inside them, a BOM), parted by whichever of , ; tab | its first line has most. */
export function csvRows(text: string): string[][] {
  const t = text.replace(/^\uFEFF/, '');
  const line = /^[^\r\n]*/.exec(t.trimStart())![0].replace(/"[^"]*"/g, '');
  const sep = [',', ';', '\t', '|'].map((c) => ({ c, n: line.split(c).length })).sort((a, b) => b.n - a.n)[0]!.c;
  const rows: string[][] = [];
  let row: string[] = [];
  let v = '';
  let quoted = false;
  for (let i = 0; i < t.length; i++) {
    const c = t[i]!;
    if (quoted) {
      if (c !== '"') v += c;
      else if (t[i + 1] === '"') v += t[++i];
      else quoted = false;
    } else if (c === '"' && !v.trim()) {
      quoted = true;
      v = '';
    } else if (c === sep || c === '\n' || c === '\r') {
      row.push(v.trim());
      v = '';
      if (c !== sep) {
        if (row.some(Boolean)) rows.push(row);
        row = [];
      }
    } else v += c;
  }
  row.push(v.trim());
  if (row.some(Boolean)) rows.push(row);
  return rows;
}

export type Unit = 'Hz' | 'kHz' | 'MHz';
const UNIT: Record<Unit, number> = { Hz: 1, kHz: 1e3, MHz: 1e6 };

/** A file read: its bookmarks, those that can't come in (and why), and what its frequencies were taken to be in (null:
 * it says so itself). */
export interface Import {
  rows: ImportRow[];
  unit: Unit | null;
  /** The file as a whole couldn't be read. */
  error: string;
}
export interface ImportRow {
  /** Its place in the file, from 1. */
  line: number;
  draft: Draft;
  /** Why it can't come in ('': it can). */
  problem: string;
  /** What came in otherwise than it said ('': nothing). */
  note: string;
}

const HEADS: Record<string, RegExp> = {
  name: /^(name|title|label|station|memory ?name|alpha ?tag|bookmark|callsign|call)$/,
  hz: /^(frequency|freq|rx ?freq(uency)?|receive ?freq(uency)?|f)$/,
  mode: /^(mode|modulation|demod(ulator)?|mod|rx ?mode|type)$/,
  low: /^(filter ?low|low ?cut|low|low ?edge|lo)$/,
  high: /^(filter ?high|high ?cut|high|high ?edge|hi)$/,
  width: /^(bandwidth|band ?width|bw|width|filter|filter ?width)$/,
  group: /^(group|folder|category|bank|tag|tags|list)$/,
  colour: /^(colou?r)$/,
  notes: /^(notes?|comments?|description|remarks?|info)$/,
  shown: /^(shown|show|visible|enabled)$/,
  set: /^settings$/,
};

/** A heading's column, and the unit it names. */
function head(h: string): { col: string | null; unit: Unit | null } {
  const u = /\b(hz|khz|mhz)\b/i.exec(h.replace(/_/g, ' '));
  const unit = u ? (['Hz', 'kHz', 'MHz'] as const).find((x) => x.toLowerCase() === u[1]!.toLowerCase())! : null;
  const t = h.replace(/[([].*|_/g, ' ').replace(/\b(hz|khz|mhz)\b/i, ' ').replace(/\s+/g, ' ').trim().toLowerCase();
  // (a column headed "kHz" alone is the frequency)
  return { col: !t && unit ? 'hz' : (Object.keys(HEADS).find((k) => HEADS[k]!.test(t)) ?? null), unit };
}

/** A number and the unit after it, if any. */
function amount(s: string): { v: number; unit: Unit | null } | null {
  const m = /^([\d.,' ]*\d)\s*(hz|khz|mhz)?$/i.exec(s.trim());
  if (!m) return null;
  let n = m[1]!.replace(/[ ']/g, '');
  // (14.074.000: grouped by points; 7,074: a decimal comma; 7,074,000 or 14,074.5: thousands)
  if (n.split('.').length > 2) n = n.replace(/\./g, '');
  else if (n.includes(',')) n = !n.includes('.') && n.split(',').length === 2 ? n.replace(',', '.') : n.replace(/,/g, '');
  const unit = m[2] ? (['Hz', 'kHz', 'MHz'] as const).find((x) => x.toLowerCase() === m[2]!.toLowerCase())! : null;
  return Number.isFinite(Number(n)) ? { v: Number(n), unit } : null;
}

/** What a column of bare frequencies is in, by their size: a list is all in one unit. */
export function guessUnit(vs: readonly number[]): Unit {
  const max = Math.max(...vs);
  if (max >= 2e6 || (vs.length > 0 && Math.min(...vs) >= 100_000 && vs.every((v) => v % 1000 === 0))) return 'Hz';
  return max >= 1000 ? 'kHz' : 'MHz';
}

const DIGITAL = /^(ft8|ft4|ft2|fst4w?|js8|rtty|psk\d*|psk|data|digi|digital|dig|digu|data-?u|usb-?d|usb-?data|pkt-?usb|pktu|wspr|jt65|jt9|sstv|olivia|mfsk|jtty)$/;
/** Another program's word for a mode: ours, or null. */
export function modeWord(word: string, hz: number): string | null {
  const w = word.trim().toLowerCase().replace(/\s+/g, '');
  if (!w) return '';
  const up = w.toUpperCase();
  if (MODE_NAMES.includes(up)) return up;
  if (w === 'ssb' || w === 'phone' || w === 'voice') return hz < 10e6 && !(hz >= 5.25e6 && hz <= 5.45e6) ? 'LSB' : 'USB';
  if (/^(cw|cw-?u|cw-?n|cwn|morse|cwusb)$/.test(w)) return 'CWU';
  if (/^(cw-?r|cw-?l|cwlsb)$/.test(w)) return 'CWL';
  if (/^(ams|sync|sync-?am|am-?s|am-?sync)$/.test(w)) return 'SAM';
  if (/^(am-?n|amn|am-?w|amw)$/.test(w)) return 'AM';
  if (/^(nfm|fm-?n|fmn|wfm|w-?fm|n-?fm|nbfm)$/.test(w)) return 'FM';
  if (/^(raw|i\/q|raw-?iq|drm)$/.test(w)) return 'IQ';
  if (/^(freedv|fdv)/.test(w)) return 'RADE';
  if (/^(dig-?l|data-?l|lsb-?d|lsb-?data|pkt-?lsb|pktl)$/.test(w)) return 'LSB';
  return DIGITAL.test(w) ? 'USB' : null;
}

const cleanColour = (s: string) => (/^#[0-9a-f]{6}$/i.test(s) ? s.toLowerCase() : '');
const cleanSet = (v: unknown): Settings => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {};
  return Object.fromEntries(SETTING_KEYS.filter((k) => (v as Settings)[k] != null).map((k) => [k, (v as Settings)[k]]));
};

function checked(line: number, draft: Draft, note = ''): ImportRow {
  return { line, draft, problem: Object.values(problems(draft))[0] ?? '', note };
}

/** A file's bookmarks: ours (JSON or CSV), or any CSV with a frequency and, if it has them, name and mode columns
 * (without headings: found by what's in them). `unit`: what bare frequencies are in, if not as guessed. `passband`: a
 * mode's edges for a width. */
export function parseFile(text: string, passband: (mode: Mode, width: number) => [number, number], unit?: Unit): Import {
  const fail = (error: string): Import => ({ rows: [], unit: null, error });
  if (!text.trim()) return fail('The file is empty');
  if (/^[\s\uFEFF]*[{[]/.test(text)) {
    let v: unknown;
    try {
      v = JSON.parse(text.replace(/^\uFEFF/, ''));
    } catch {
      return fail('It looks like JSON but can’t be read: is the file complete?');
    }
    const list = Array.isArray(v) ? v : (v as { bookmarks?: unknown }).bookmarks;
    if (!Array.isArray(list)) return fail('There are no bookmarks in it');
    const rows = list.map((x, i) => {
      const b = fromServer({ ...(x as object), id: 1, hz: Number((x as Draft)?.hz) || NaN });
      if (!b) return checked(i + 1, blank({ name: String((x as Draft)?.name ?? '') || '?' }));
      return checked(i + 1, { ...draftOf(b), set: cleanSet(b.set), colour: cleanColour(b.colour), name: b.name.trim() || fmt(b.hz) });
    });
    return rows.length ? { rows, unit: null, error: '' } : fail('There are no bookmarks in it');
  }
  const all = csvRows(text);
  const heads = all[0]!.map(head);
  let col: Record<string, number> = {};
  let said: Unit | null = null;
  heads.forEach((h, i) => {
    if (h.col && !(h.col in col)) {
      col[h.col] = i;
      if (h.col === 'hz') said = h.unit;
    }
  });
  let body = all.slice(1);
  if (!('hz' in col)) {
    // No headings: the first column of numbers all through is the frequency, one of modes' words the mode, the first
    // other the name.
    if (heads.some((h) => h.col)) return fail('It has no frequency column (headed Frequency, Freq, kHz…)');
    body = all;
    const n = Math.max(...all.map((r) => r.length));
    const every = (f: (s: string) => boolean) => [...Array(n).keys()].find((i) => all.every((r) => f(r[i] ?? '')));
    const hz = every((s) => amount(s) !== null);
    if (hz === undefined) return fail('No frequencies found in it: a CSV file needs a column of them, and best a first line that names the columns');
    const mode = [...Array(n).keys()].find((i) => i !== hz && all.some((r) => r[i]) && all.every((r) => !!r[i] && modeWord(r[i]!, 1) !== null));
    const name = [...Array(n).keys()].find((i) => i !== hz && i !== mode && all.some((r) => /\p{L}/u.test(r[i] ?? '')));
    col = { hz, ...(mode !== undefined ? { mode } : {}), ...(name !== undefined ? { name } : {}) };
  }
  if (!body.length) return fail('It has headings, but no bookmarks under them');
  const at = (r: string[], k: string) => (col[k] === undefined ? '' : (r[col[k]!] ?? ''));
  const amounts = body.map((r) => amount(at(r, 'hz')));
  const bare = amounts.filter((a) => a && !a.unit).map((a) => a!.v);
  const use = said ?? (bare.length ? (unit ?? guessUnit(bare)) : null);
  const rows = body.map((r, i): ImportRow => {
    const line = i + 1 + (all.length - body.length);
    const a = amounts[i];
    const hz = a ? Math.round(a.v * UNIT[a.unit ?? use!]) : 0;
    const word = at(r, 'mode');
    const mode = modeWord(word, hz);
    const m = modeOf(mode ?? '');
    const num = (k: string) => {
      const s = at(r, k).replace(/\s*hz$/i, '');
      return s && Number.isFinite(Number(s)) ? Math.round(Number(s)) : null;
    };
    let [low, high] = [num('low'), num('high')];
    const w = amount(at(r, 'width'));
    if (m !== null && (low === null || high === null)) [low, high] = w && w.v > 0 ? passband(m, w.v * UNIT[w.unit ?? 'Hz']) : [null, null];
    if (m === null) [low, high] = [null, null];
    let set: Settings = {};
    try {
      set = cleanSet(at(r, 'set') ? JSON.parse(at(r, 'set')) : null);
    } catch {
      /* (not ours) */
    }
    const draft = blank({
      name: at(r, 'name').slice(0, MAX_NAME) || (hz ? fmt(hz) : '?'),
      hz,
      mode: mode ?? '',
      low,
      high,
      set,
      group: at(r, 'group').slice(0, MAX_GROUP),
      colour: cleanColour(at(r, 'colour')),
      notes: at(r, 'notes'),
      shown: !/^(no|false|0)$/i.test(at(r, 'shown')),
    });
    const row = checked(line, draft, mode === null ? `no mode ${word.slice(0, 20)} here: its mode is left as it is` : '');
    return a ? row : { ...row, problem: at(r, 'hz') ? `“${at(r, 'hz').slice(0, 20)}” isn’t a frequency` : 'No frequency' };
  });
  return { rows, unit: said || !bare.length ? null : use, error: '' };
}

/** The one each is a copy of (its frequency and mode the same): one here already, or an earlier one of the file. */
export function duplicates(rows: readonly ImportRow[], have: readonly Draft[]): (string | null)[] {
  const key = (d: Draft) => `${d.hz}|${d.mode}`;
  const seen = new Map(have.map((d) => [key(d), `“${d.name}” is here already`]));
  return rows.map((r) => {
    if (r.problem) return null;
    const k = key(r.draft);
    const was = seen.get(k) ?? null;
    if (!was) seen.set(k, `the same as line ${r.line}`);
    return was;
  });
}
