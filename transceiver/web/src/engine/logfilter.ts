// The log list's filters: conditions on a QSO's fields, all of which it must meet, built by clicking and shown as
// chips. The server answers them in SQL (server/crates/station/src/logfilter.rs: the fields, how each is compared and
// what its values are); here each is made, read back into its editor, and said in words. A set of them can be kept by
// name (a pref of the session's).

export type Op = 'is' | 'not' | 'has' | 'from' | 'to' | 'empty' | 'filled';

export interface Cond {
  field: string;
  op: Op;
  /** Several, comma-separated ('|' between countries: a name may have a comma). */
  value: string;
}

export interface Saved {
  name: string;
  conds: Cond[];
}

/** The fields offered by name, in the order they're offered. */
export const FIELDS: { id: string; label: string; title: string }[] = [
  { id: 'call', label: 'Call', title: 'The call, or part of it (K1*: any starting K1)' },
  { id: 'band', label: 'Band', title: 'One or more bands' },
  { id: 'mode', label: 'Mode', title: 'CW, phone or data, or one mode' },
  { id: 'date', label: 'Date', title: 'From a day, to a day' },
  { id: 'country', label: 'Country', title: 'DXCC entities, by the call' },
  { id: 'cont', label: 'Continent', title: 'One or more continents' },
  { id: 'cq', label: 'CQ zone', title: 'One or more CQ zones' },
  { id: 'itu', label: 'ITU zone', title: 'One or more ITU zones' },
  { id: 'grid', label: 'Grid', title: 'A field, a square or more of one: IO, IO75' },
  { id: 'confirmed', label: 'Confirmed', title: 'Confirmed or not, and by which service' },
  { id: 'uploaded', label: 'Uploaded', title: 'Sent to a service or not' },
  { id: 'comment', label: 'Comment', title: 'Words in the comment or the notes' },
  { id: 'other', label: 'Other field', title: 'Any ADIF field by its name' },
];
const NAMED = new Set(FIELDS.map((f) => f.id).filter((x) => x !== 'other'));

/** The editor a condition is made in: its field's, or the one for any ADIF field. */
export const editorOf = (c: Cond): string => (NAMED.has(c.field) ? c.field : 'other');

export const CONFIRMED_BY: { id: string; label: string }[] = [
  { id: 'any', label: 'Any of them' },
  { id: 'award', label: 'LoTW or a card (what most awards take)' },
  { id: 'lotw', label: 'LoTW' },
  { id: 'card', label: 'QSL card' },
  { id: 'eqsl', label: 'eQSL' },
  { id: 'clublog', label: 'Club Log' },
  { id: 'qrz', label: 'QRZ.com' },
];
export const UPLOADED_TO: { id: string; label: string }[] = [
  { id: 'lotw', label: 'LoTW' },
  { id: 'eqsl', label: 'eQSL' },
  { id: 'clublog', label: 'Club Log' },
  { id: 'qrz', label: 'QRZ.com' },
];
/** The operator's other loggers. */
export const LOGGED_TO: { id: string; label: string }[] = [
  { id: 'cloudlog', label: 'Cloudlog' },
  { id: 'wavelog', label: 'Wavelog' },
  { id: 'hrdlog', label: 'HRDLog.net' },
  { id: 'n1mm', label: 'N1MM+' },
  { id: 'n3fjp', label: 'N3FJP' },
  { id: 'dxkeeper', label: 'DXKeeper' },
  { id: 'adif', label: 'ADIF' },
];
const CONTINENTS: Record<string, string> = { EU: 'Europe', AS: 'Asia', AF: 'Africa', NA: 'North America', SA: 'South America', OC: 'Oceania', AN: 'Antarctica' };
export const CONT_LIST = Object.entries(CONTINENTS).map(([id, label]) => ({ id, label }));
export const KINDS = [
  { id: 'CW', label: 'CW' },
  { id: 'PHONE', label: 'Phone' },
  { id: 'DATA', label: 'Data' },
];

/** A condition's values. */
export const valuesOf = (c: Cond | undefined): string[] =>
  (c?.value ?? '')
    .split(c?.field === 'country' ? '|' : ',')
    .map((x) => x.trim())
    .filter(Boolean);
export const joined = (field: string, v: readonly string[]): string => v.join(field === 'country' ? '|' : ',');

/** The conditions with a field's replaced (`next` empty: taken off), where it was, else last. */
export function withField(all: readonly Cond[], field: string, next: readonly Cond[]): Cond[] {
  const at = all.findIndex((c) => c.field === field);
  const rest = all.filter((c) => c.field !== field);
  const i = at < 0 ? rest.length : all.slice(0, at).filter((c) => c.field !== field).length;
  return [...rest.slice(0, i), ...next, ...rest.slice(i)];
}

/** Which of a list a click leaves chosen, as a condition: none, no condition. */
export function toggled(c: Cond | undefined, field: string, v: string): Cond[] {
  const was = valuesOf(c);
  const now = was.includes(v) ? was.filter((x) => x !== v) : [...was, v];
  return now.length ? [{ field, op: c?.op === 'not' ? 'not' : 'is', value: joined(field, now) }] : [];
}

const isoDay = (t: number) => new Date(t).toISOString().slice(0, 10);
const DAY = 86_400_000;
/** The spans offered for a date, as [from, to] days ('' open). */
export function spans(now: number): { label: string; from: string; to: string }[] {
  const y = new Date(now).getUTCFullYear();
  return [
    { label: 'Today', from: isoDay(now), to: '' },
    { label: 'Last 7 days', from: isoDay(now - 6 * DAY), to: '' },
    { label: 'Last 30 days', from: isoDay(now - 29 * DAY), to: '' },
    { label: 'This year', from: `${y}-01-01`, to: '' },
    { label: 'Last year', from: `${y - 1}-01-01`, to: `${y - 1}-12-31` },
  ];
}
export function dateConds(from: string, to: string): Cond[] {
  const out: Cond[] = [];
  if (from) out.push({ field: 'date', op: 'from', value: from });
  if (to) out.push({ field: 'date', op: 'to', value: to });
  return out;
}

const several = (v: string[], max = 3) => (v.length > max ? `${v.slice(0, max).join(', ')} +${v.length - max}` : v.join(', '));
const label = (list: { id: string; label: string }[], id: string) => list.find((x) => x.id.toLowerCase() === id.toLowerCase())?.label ?? id;

/** A chip: the conditions of one field said in a few words, and those conditions. (Each of an ADIF field's its own.) */
export interface Chip {
  key: string;
  editor: string;
  text: string;
  conds: Cond[];
}

function say(c: Cond): string {
  const v = valuesOf(c);
  const not = c.op === 'not';
  switch (c.field) {
    case 'confirmed': {
      const by = v.map((x) => label(CONFIRMED_BY, x).replace(/ \(.*/, ''));
      const any = v.length === 1 && v[0] === 'any';
      return `${not ? 'Not confirmed' : 'Confirmed'}${any ? '' : ` by ${by.join(' or ')}`}`;
    }
    case 'uploaded':
      return `${not ? 'Not sent' : 'Sent'} to ${v.map((x) => label([...UPLOADED_TO, ...LOGGED_TO], x)).join(' or ')}`;
    case 'cont':
      return `${not ? 'Not in ' : ''}${several(v.map((x) => CONTINENTS[x] ?? x))}`;
    case 'mode':
      return `${not ? 'Not ' : ''}${several(v.map((x) => label(KINDS, x)))}`;
    case 'band':
    case 'country':
      return `${not ? 'Not ' : ''}${several(v)}`;
    case 'cq':
    case 'itu':
      return `${c.field === 'cq' ? 'CQ' : 'ITU'} zone ${not ? 'not ' : ''}${several(v, 5)}`;
    case 'call':
      return c.op === 'has' ? `Call has ${several(v)}` : `Call ${not ? 'not ' : ''}${several(v)}`;
    case 'grid':
      return c.op === 'empty' ? 'No grid' : c.op === 'filled' ? 'Has a grid' : `Grid ${not ? 'not ' : ''}${several(v)}`;
    case 'comment':
      return c.op === 'empty' ? 'No comment' : c.op === 'filled' ? 'Has a comment' : `Comment ${not ? 'without' : 'has'} “${c.value}”`;
    default:
      switch (c.op) {
        case 'empty':
          return `No ${c.field}`;
        case 'filled':
          return `Has ${c.field}`;
        case 'has':
          return `${c.field} has “${c.value}”`;
        case 'from':
          return `${c.field} ${c.value} or more`;
        case 'to':
          return `${c.field} ${c.value} or less`;
        default:
          return `${c.field} ${not ? 'not ' : ''}${several(v)}`;
      }
  }
}

export function chips(all: readonly Cond[]): Chip[] {
  const out: Chip[] = [];
  all.forEach((c, i) => {
    if (c.field === 'date') {
      if (out.some((x) => x.editor === 'date')) return;
      const both = all.filter((x) => x.field === 'date');
      const from = both.find((x) => x.op === 'from')?.value;
      const to = both.find((x) => x.op === 'to')?.value;
      const text = from && to ? (from === to ? from : `${from} to ${to}`) : from ? `Since ${from}` : to ? `Until ${to}` : both.map((x) => `${x.op === 'not' ? 'Not ' : ''}${x.value}`).join(', ');
      out.push({ key: 'date', editor: 'date', text, conds: both });
      return;
    }
    out.push({ key: `${c.field}-${i}`, editor: editorOf(c), text: say(c), conds: [c] });
  });
  return out;
}

export const without = (all: readonly Cond[], gone: readonly Cond[]): Cond[] => all.filter((c) => !gone.includes(c));

/** The filter in a line: the chips' words. */
export const inWords = (all: readonly Cond[]): string => chips(all).map((c) => c.text).join(' · ');

const OPS: readonly string[] = ['is', 'not', 'has', 'from', 'to', 'empty', 'filled'];
/** Conditions as kept, those that can't be read left out. */
export function cleanConds(v: unknown): Cond[] {
  if (!Array.isArray(v)) return [];
  return v
    .filter((c): c is Cond => !!c && typeof c === 'object' && typeof c.field === 'string' && /^[A-Za-z0-9_]{1,64}$/.test(c.field) && OPS.includes(c.op) && typeof (c.value ?? '') === 'string')
    .map((c) => ({ field: c.field, op: c.op, value: c.value ?? '' }))
    .slice(0, 40);
}
export function cleanSaved(v: unknown): Saved[] | undefined {
  if (!Array.isArray(v)) return undefined;
  const out: Saved[] = [];
  for (const x of v as Partial<Saved>[]) {
    const name = typeof x?.name === 'string' ? x.name.trim().slice(0, 40) : '';
    const conds = cleanConds(x?.conds);
    if (name && conds.length && !out.some((o) => o.name.toLowerCase() === name.toLowerCase())) out.push({ name, conds });
  }
  return out.slice(0, 100);
}
/** The kept filters with one added (another of its name replaced), by name. */
export function keep(all: readonly Saved[], name: string, conds: readonly Cond[]): Saved[] {
  const n = name.trim().slice(0, 40);
  if (!n || !conds.length) return [...all];
  return [...all.filter((s) => s.name.toLowerCase() !== n.toLowerCase()), { name: n, conds: [...conds] }].sort((a, b) => a.name.localeCompare(b.name));
}
export const same = (a: readonly Cond[], b: readonly Cond[]): boolean => JSON.stringify(a) === JSON.stringify(b);
