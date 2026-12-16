// The net scheduler: the nets the operator checks into (a name, when it meets, where and in what mode), kept in the
// session (on the server, as memories are), and a reminder a few minutes before each with Tune now. When a net meets
// is a recurrence rule (RFC 5545's RRULE: daily, weekly on chosen days, monthly on the nth weekday, every N), a local
// time and its time zone (IANA, as the browser knows them), so a net at 20:00 local stays at 20:00 across summer
// time. The file a schedule is exported to and imported from is JSON (the same fields other programs' net lists use).

export interface Preset {
  /** MHz. */
  freq: number;
  mode: string;
  step?: number;
  rxFilterLow: number;
  rxFilterHigh: number;
  /** Fields of other programs' presets (repeater offsets, tones): kept, exported again, not used. */
  [k: string]: unknown;
}

export interface Net {
  id: string;
  name: string;
  enabled: boolean;
  /** "FREQ=WEEKLY;BYDAY=TU"; empty: once, on startDate. */
  rrule: string;
  /** yyyy-MM-dd: anchors an every-N rule's phase (and a one-off's day). */
  startDate: string;
  /** HH:mm in `timezone`. */
  timeOfDay: string;
  timezone: string;
  reminderLeadMinutes: number;
  durationMinutes: number;
  notes: string;
  sourceUrl: string;
  preset: Preset;
}

export interface Store {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
}

const KEY = 'hl2trx.nets';
export const MAX_NETS = 500;
export const FORMAT = 'hl2trx.nets';
export const VERSION = 1;
/** Far enough to cross any interval offered (52 weeks, a sparse monthly), bounded so a rule that never fires ends. */
const HORIZON_DAYS = 800;
export const LEADS = [0, 5, 10, 15, 30, 60];
export const MODES = ['LSB', 'USB', 'CW', 'CWL', 'CWU', 'AM', 'SAM', 'FM', 'NFM', 'DIGL', 'DIGU', 'RTTY', 'FDVU', 'FDVL'];
export const WEEKDAY_CODES = ['MO', 'TU', 'WE', 'TH', 'FR', 'SA', 'SU'];
export const WEEKDAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'];
export const ORDINALS: [number, string][] = [
  [1, 'first'],
  [2, 'second'],
  [3, 'third'],
  [4, 'fourth'],
  [5, 'fifth'],
  [-1, 'last'],
];

export type Freq = 'daily' | 'weekly' | 'monthly';
export interface Rule {
  freq: Freq | null;
  interval: number;
  /** 1 Monday .. 7 Sunday. */
  weekdays: number[];
  monthlyOrdinal: number;
  monthlyWeekday: number;
}

const weekdayOf = (code: string) => WEEKDAY_CODES.indexOf(code.trim().toUpperCase()) + 1;

export function parseRule(rrule: string): Rule {
  const r: Rule = { freq: null, interval: 1, weekdays: [], monthlyOrdinal: 0, monthlyWeekday: 0 };
  let byDay = '';
  for (const part of rrule.trim().split(';')) {
    const eq = part.indexOf('=');
    if (eq < 0) continue;
    const k = part.slice(0, eq).trim().toUpperCase();
    const v = part.slice(eq + 1).trim();
    if (k === 'FREQ') {
      const f = v.toUpperCase();
      r.freq = f === 'DAILY' ? 'daily' : f === 'WEEKLY' ? 'weekly' : f === 'MONTHLY' ? 'monthly' : r.freq;
    } else if (k === 'INTERVAL') {
      const n = /^\d+$/.test(v) ? Number(v) : 0;
      if (n > 0) r.interval = n;
    } else if (k === 'BYDAY') byDay = v;
  }
  if (!r.freq) return r;
  if (r.freq === 'monthly') {
    // (a monthly BYDAY is one ordinal weekday: "1SU", "-1WE")
    const m = /^([+-]?)(\d+)(.*)$/.exec(byDay.trim().toUpperCase());
    if (m) {
      r.monthlyOrdinal = Number(m[2]) * (m[1] === '-' ? -1 : 1);
      r.monthlyWeekday = Math.max(0, weekdayOf(m[3]!));
    }
    if (!r.monthlyWeekday || !r.monthlyOrdinal) r.freq = null;
    return r;
  }
  if (r.freq === 'weekly' && byDay)
    for (const c of byDay.split(',')) {
      const d = weekdayOf(c);
      if (d > 0 && !r.weekdays.includes(d)) r.weekdays.push(d);
    }
  return r;
}

/** The rule as text (the editor's). */
export function makeRule(freq: Freq | 'once', interval: number, weekdays: number[], ordinal: number, weekday: number): string {
  const iv = interval > 1 ? `;INTERVAL=${interval}` : '';
  if (freq === 'once') return '';
  if (freq === 'daily') return `FREQ=DAILY${iv}`;
  if (freq === 'weekly') return `FREQ=WEEKLY${iv}${weekdays.length ? `;BYDAY=${[...weekdays].sort().map((d) => WEEKDAY_CODES[d - 1]).join(',')}` : ''}`;
  return `FREQ=MONTHLY${iv};BYDAY=${ordinal}${WEEKDAY_CODES[weekday - 1]}`;
}

export function describeRule(rrule: string): string {
  if (!rrule.trim()) return 'Once';
  const r = parseRule(rrule);
  const on = r.weekdays.length ? ` on ${r.weekdays.map((d) => WEEKDAYS[d - 1]).join(', ')}` : '';
  switch (r.freq) {
    case 'daily':
      return r.interval > 1 ? `Every ${r.interval} days` : 'Daily';
    case 'weekly':
      return r.interval > 1 ? `Every ${r.interval} weeks${on}` : `Weekly${on}`;
    case 'monthly': {
      const body = `on the ${ORDINALS.find(([o]) => o === r.monthlyOrdinal)?.[1] ?? ''} ${WEEKDAYS[r.monthlyWeekday - 1]}`;
      return r.interval > 1 ? `Every ${r.interval} months ${body}` : `Monthly ${body}`;
    }
    default:
      return '';
  }
}

// A civil date as a day number (days since 1970-01-01).
const DAY = 86_400_000;
export const dayNum = (y: number, m: number, d: number) => Date.UTC(y, m - 1, d) / DAY;
const civil = (n: number) => {
  const t = new Date(n * DAY);
  return { y: t.getUTCFullYear(), m: t.getUTCMonth() + 1, d: t.getUTCDate() };
};
/** 1 Monday .. 7 Sunday. */
export const dow = (n: number) => ((new Date(n * DAY).getUTCDay() + 6) % 7) + 1;
const daysInMonth = (y: number, m: number) => new Date(Date.UTC(y, m, 0)).getUTCDate();

export function parseDate(s: string): number | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s.trim());
  if (!m) return null;
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  if (mo < 1 || mo > 12 || d < 1 || d > daysInMonth(y, mo)) return null;
  return dayNum(y, mo, d);
}

export function dateText(n: number): string {
  const c = civil(n);
  return `${c.y}-${String(c.m).padStart(2, '0')}-${String(c.d).padStart(2, '0')}`;
}

/** The nth weekday (1..7) of a month; -1: the last; null when the month has no such one (a 5th Friday). */
export function nthWeekday(y: number, m: number, weekday: number, ordinal: number): number | null {
  if (ordinal === -1) {
    const last = dayNum(y, m, daysInMonth(y, m));
    return last - ((dow(last) - weekday + 7) % 7);
  }
  if (ordinal < 1 || ordinal > 5) return null;
  const first = dayNum(y, m, 1);
  const n = first + ((weekday - dow(first) + 7) % 7) + (ordinal - 1) * 7;
  return civil(n).m === m ? n : null;
}

/** Whether a rule meets on a day (`start`: its anchor, null: none). */
export function matches(day: number, r: Rule, start: number | null): boolean {
  switch (r.freq) {
    case 'daily':
      return r.interval <= 1 || start === null || (day - start >= 0 && (day - start) % r.interval === 0);
    case 'weekly': {
      const days = r.weekdays.length || start === null ? r.weekdays : [dow(start)];
      if (!days.includes(dow(day))) return false;
      if (r.interval <= 1 || start === null) return true;
      // (weeks counted Monday to Monday, so the phase doesn't depend on the weekday)
      const weeks = (day - (dow(day) - 1) - (start - (dow(start) - 1))) / 7;
      return weeks >= 0 && weeks % r.interval === 0;
    }
    case 'monthly': {
      const c = civil(day);
      if (nthWeekday(c.y, c.m, r.monthlyWeekday, r.monthlyOrdinal) !== day) return false;
      if (r.interval <= 1 || start === null) return true;
      const s = civil(start);
      const months = (c.y - s.y) * 12 + (c.m - s.m);
      return months >= 0 && months % r.interval === 0;
    }
    default:
      return false;
  }
}

const fmts = new Map<string, Intl.DateTimeFormat>();
function fmt(tz: string): Intl.DateTimeFormat | null {
  let f = fmts.get(tz);
  if (!f) {
    try {
      f = new Intl.DateTimeFormat('en-US', { timeZone: tz, hourCycle: 'h23', year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric', second: 'numeric' });
    } catch {
      return null;
    }
    fmts.set(tz, f);
  }
  return f;
}

export const validZone = (tz: string) => !!tz.trim() && fmt(tz.trim()) !== null;

/** The wall clock in a zone at an instant. */
export function wall(ms: number, tz: string): { day: number; h: number; mi: number; s: number } | null {
  const f = fmt(tz);
  if (!f) return null;
  const p: Record<string, number> = {};
  for (const x of f.formatToParts(new Date(ms))) if (x.type !== 'literal') p[x.type] = Number(x.value);
  return { day: dayNum(p.year!, p.month!, p.day!), h: p.hour! % 24, mi: p.minute!, s: p.second! };
}

/** The instant a wall-clock time happens in a zone. In a spring-forward gap (a time that doesn't exist) an hour
 * later, just past the change; in a fall-back overlap one of the two, always the same. */
export function zoned(day: number, h: number, mi: number, tz: string): number | null {
  const at = (hh: number) => {
    const guess = day * DAY + hh * 3_600_000 + mi * 60_000;
    const off = (t: number) => {
      const w = wall(t, tz)!;
      return w.day * DAY + w.h * 3_600_000 + w.mi * 60_000 + w.s * 1000 - Math.floor(t / 1000) * 1000;
    };
    let t = guess - off(guess);
    const o2 = off(t);
    if (guess - o2 !== t) t = guess - o2;
    const w = wall(t, tz)!;
    return w.day === day && w.h === hh % 24 && w.mi === mi ? t : null;
  };
  if (!fmt(tz)) return null;
  return at(h) ?? (h < 23 ? at(h + 1) : null);
}

function hhmm(s: string): [number, number] | null {
  const m = /^(\d{2}):(\d{2})$/.exec(s.trim());
  if (!m || Number(m[1]) > 23 || Number(m[2]) > 59) return null;
  return [Number(m[1]), Number(m[2])];
}

/** When a net next starts strictly after `after` (ms), or null (a one-off gone by, a rule that can't fire). */
export function nextOccurrence(n: Pick<Net, 'rrule' | 'timeOfDay' | 'timezone' | 'startDate'>, after: number): number | null {
  const t = hhmm(n.timeOfDay);
  const tz = n.timezone.trim();
  if (!t || !validZone(tz)) return null;
  const start = parseDate(n.startDate ?? '');
  if (!n.rrule.trim()) {
    if (start === null) return null;
    const once = zoned(start, t[0], t[1], tz);
    return once !== null && once > after ? once : null;
  }
  const r = parseRule(n.rrule);
  if (!r.freq) return null;
  const from = wall(after, tz)!.day;
  for (let i = 0; i <= HORIZON_DAYS; i++) {
    const day = from + i;
    if (!matches(day, r, start)) continue;
    const c = zoned(day, t[0], t[1], tz);
    if (c !== null && c > after) return c;
  }
  return null;
}

export interface Pending {
  index: number;
  /** When the net starts and when to remind (ms). */
  occurrence: number;
  reminder: number;
}

/** The soonest reminder strictly after `now` across the enabled nets. */
export function nextReminder(nets: Net[], now: number): Pending | null {
  let best: Pending | null = null;
  nets.forEach((n, index) => {
    if (!n.enabled) return;
    const lead = Math.max(0, n.reminderLeadMinutes) * 60_000;
    // (a reminder is to come only if its start is after now plus the lead)
    const occurrence = nextOccurrence(n, now + lead);
    if (occurrence === null) return;
    const reminder = occurrence - lead;
    if (reminder > now && (!best || reminder < best.reminder)) best = { index, occurrence, reminder };
  });
  return best;
}

/** The reminder's words. */
export function headline(n: Net, occurrence: number, now: number): string {
  const min = Math.trunc((occurrence - now) / 60_000);
  return min > 1 ? `${n.name} starts in ${min} min` : min >= 0 ? `${n.name} is starting now` : `${n.name} is on the air`;
}

export const detail = (n: Net) => `${n.preset.freq.toFixed(4)} MHz · ${n.preset.mode || '—'}`;

export function newId(): string {
  const c = globalThis.crypto;
  if (c?.randomUUID) return c.randomUUID();
  const b = new Uint8Array(16);
  c.getRandomValues(b);
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, '0')).join('');
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

export const systemZone = () => Intl.DateTimeFormat().resolvedOptions().timeZone || 'Etc/UTC';

/** A new net: weekly on today's weekday at 20:00 in this computer's zone, 10 minutes' warning. */
export function blank(now: number, tz = systemZone(), preset?: Partial<Preset>): Net {
  const today = wall(now, tz)?.day ?? Math.floor(now / DAY);
  return {
    id: newId(),
    name: '',
    enabled: true,
    rrule: `FREQ=WEEKLY;BYDAY=${WEEKDAY_CODES[dow(today) - 1]}`,
    startDate: dateText(today),
    timeOfDay: '20:00',
    timezone: tz,
    reminderLeadMinutes: 10,
    durationMinutes: 60,
    notes: '',
    sourceUrl: '',
    preset: { freq: 14.25, mode: 'USB', rxFilterLow: 100, rxFilterHigh: 2800, ...preset },
  };
}

/** A mode name as presets carry them: letters, digits and _./- only, at most 64. */
export const safeToken = (v: string) => v.length <= 64 && /^[A-Za-z0-9_./-]*$/.test(v);

export function safeUrl(s: string): boolean {
  if (!s) return true;
  try {
    const u = new URL(s);
    return (u.protocol === 'https:' || u.protocol === 'http:') && !!u.hostname;
  } catch {
    return false;
  }
}

const str = (v: unknown, d = '') => (typeof v === 'string' ? v : d);
const num = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) ? v : d);
export const FILTER_LIMIT = 12_000;

/** One net from JSON, its fields made sane; null when it's not an object. */
export function fromJson(o: unknown): Net | null {
  if (!o || typeof o !== 'object' || Array.isArray(o)) return null;
  const j = o as Record<string, unknown>;
  const p = (j.preset && typeof j.preset === 'object' && !Array.isArray(j.preset) ? j.preset : {}) as Record<string, unknown>;
  const clampF = (v: number) => Math.max(-FILTER_LIMIT, Math.min(FILTER_LIMIT, Math.round(v)));
  return {
    id: str(j.id).slice(0, 64),
    name: str(j.name).slice(0, 120),
    enabled: typeof j.enabled === 'boolean' ? j.enabled : true,
    rrule: str(j.rrule).slice(0, 200),
    startDate: str(j.startDate),
    timeOfDay: str(j.timeOfDay, '20:00'),
    timezone: str(j.timezone, 'Etc/UTC'),
    reminderLeadMinutes: Math.max(0, Math.min(525_600, Math.round(num(j.reminderLeadMinutes, 10)))),
    durationMinutes: Math.max(0, Math.min(1440, Math.round(num(j.durationMinutes, 60)))),
    notes: str(j.notes).slice(0, 2000),
    sourceUrl: str(j.sourceUrl).slice(0, 500),
    preset: { ...p, freq: Math.max(0, num(p.freq, 0)), mode: str(p.mode).toUpperCase(), rxFilterLow: clampF(num(p.rxFilterLow, 0)), rxFilterHigh: clampF(num(p.rxFilterHigh, 0)), ...(typeof p.step === 'number' ? { step: p.step } : {}) },
  };
}

export function load(s: Store): Net[] {
  try {
    const v = JSON.parse(s.getItem(KEY) ?? '[]') as unknown;
    return Array.isArray(v) ? (v.map(fromJson).filter((n) => n && n.id) as Net[]).slice(0, MAX_NETS) : [];
  } catch {
    return [];
  }
}

export function save(s: Store, nets: Net[]): void {
  s.setItem(KEY, JSON.stringify(nets.slice(0, MAX_NETS)));
}

/** The schedule as a file. */
export function serialize(nets: Net[], exportedAt: string): string {
  return JSON.stringify({ format: FORMAT, version: VERSION, exportedAt, exportedBy: 'hl2trx', nets }, null, 2);
}

/** A file's nets, and what's wrong with it (anything wrong: nothing is imported). Other programs' net schedule files
 * are taken as well (their format names end ".netschedule"). */
export function parse(text: string): { nets: Net[]; errors: string[] } {
  const errors: string[] = [];
  let root: unknown;
  try {
    root = JSON.parse(text);
  } catch (e) {
    return { nets: [], errors: [`Not JSON: ${(e as Error).message}`] };
  }
  if (!root || typeof root !== 'object' || Array.isArray(root)) return { nets: [], errors: ['The file is not a net schedule'] };
  const r = root as Record<string, unknown>;
  const format = str(r.format);
  if (format && format !== FORMAT && !format.endsWith('.netschedule')) errors.push(`Unexpected format "${format}"`);
  if (num(r.version, 0) > VERSION) errors.push(`File version ${num(r.version, 0)} is newer than this one (${VERSION})`);
  if (!Array.isArray(r.nets)) return { nets: [], errors: [...errors, 'The file has no list of nets'] };
  const nets: Net[] = [];
  r.nets.forEach((v, i) => {
    const n = fromJson(v);
    if (!n) return void errors.push(`Net ${i + 1} is not a net`);
    const label = `Net ${i + 1}${n.name ? ` (${n.name})` : ''}`;
    let ok = true;
    if (!safeUrl(n.sourceUrl)) (ok = false), errors.push(`${label}: its source must be an http or https address`);
    for (const f of ['mode', 'offsetDir', 'toneMode'])
      if (!safeToken(str(n.preset[f]))) (ok = false), errors.push(`${label}: preset.${f} must be empty or at most 64 letters, digits, underscores, dots, slashes or hyphens`);
    if (!ok) return;
    if (!n.id) n.id = newId();
    nets.push(n);
  });
  return { nets, errors };
}

export type Policy = 'skip' | 'overwrite' | 'duplicate';

/** Imported nets into the schedule: new ones added; one with an id already there skipped, put in its place, or
 * added as a new one. */
export function merge(existing: Net[], incoming: Net[], policy: Policy): Net[] {
  const out = [...existing];
  const at = new Map(out.map((n, i) => [n.id, i]));
  for (const x of incoming) {
    const n = { ...x, id: x.id || newId() };
    const i = at.get(n.id);
    if (i === undefined) {
      at.set(n.id, out.length);
      out.push(n);
    } else if (policy === 'overwrite') out[i] = n;
    else if (policy === 'duplicate') {
      n.id = newId();
      at.set(n.id, out.length);
      out.push(n);
    }
  }
  return out.slice(0, MAX_NETS);
}

/** How many imported nets are already in the schedule (the question asked when any are). */
export const clashes = (existing: Net[], incoming: Net[]) => incoming.filter((n) => existing.some((e) => e.id === n.id)).length;

/** A preset's mode as the receiver's: SSB and data in their sideband, CW in its, FreeDV's sideband, AM, SAM, FM;
 * null: one the radio has no mode for (the mode is left as it is). */
export function modeOf(mode: string, mhz: number): 'LSB' | 'USB' | 'CWL' | 'CWU' | 'AM' | 'SAM' | 'FM' | null {
  const m = mode.toUpperCase();
  if (m === 'LSB' || m === 'DIGL' || m === 'FDVL') return 'LSB';
  if (m === 'USB' || m === 'DIGU' || m === 'FDVU' || m === 'RTTY') return 'USB';
  if (m === 'FDV' || m === 'SSB') return mhz < 10 ? 'LSB' : 'USB';
  if (m === 'CW') return mhz < 10 ? 'CWL' : 'CWU';
  if (m === 'CWL' || m === 'CWU' || m === 'AM' || m === 'SAM') return m;
  if (m === 'FM' || m === 'NFM' || m === 'DFM') return 'FM';
  return null;
}

/** The scheduler: which reminders fire. A reminder fires once per occurrence (the double-fire guard), even if the
 * timer wakes late or twice; keys a minute past their start are forgotten. */
export class Scheduler {
  private fired = new Set<string>();
  /** The reminders due at `now`, given the reminder that was armed (`armed`, from nextReminder at an earlier time). */
  due(nets: Net[], armed: Pending | null, now: number): { net: Net; occurrence: number }[] {
    for (const k of this.fired) if (Number(k.split('|')[1]) < now - 60_000) this.fired.delete(k);
    if (!armed || now < armed.reminder) return [];
    const net = nets[armed.index];
    if (!net) return [];
    const key = `${net.id}|${armed.occurrence}`;
    if (this.fired.has(key)) return [];
    this.fired.add(key);
    return [{ net, occurrence: armed.occurrence }];
  }
}
