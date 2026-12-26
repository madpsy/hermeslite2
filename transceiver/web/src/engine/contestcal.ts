// The contests on now and in the days ahead: the WA7BNM Contest Calendar's feed as the server keeps it
// (server/src/contests.rs), each one's times, and a logbook set up for it.

import * as C from './contest';
import type { BookIn } from './logbook';

/** What the feed is to be called wherever it's shown, and its site (its terms). */
export const SOURCE = 'WA7BNM Contest Calendar';
export const SITE = 'https://www.contestcalendar.com/';

export interface Calendar {
  items: { name: string; when: string; link: string }[];
  /** When it was fetched, ms (0: never), and the last fetch's failure (''). */
  at_ms: number;
  error: string;
}

export async function load(): Promise<Calendar> {
  const r = await fetch('/api/contests', { cache: 'no-store' });
  if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? `the server said ${r.status}`);
  return (await r.json()) as Calendar;
}

const MONTHS = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN', 'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC'];

/** The feed's times ("1500Z, Dec 26 to 1500Z, Dec 27", "0300Z-0400Z, Dec 24", some with "and" between) as spans,
 *  UTC ms: in the year that puts them nearest `now`. Empty: not read. */
export function spans(when: string, now: number): [number, number][] {
  const at = (hhmm: string, mon: string, day: string): number => {
    const m = MONTHS.indexOf(mon.toUpperCase());
    const y = new Date(now).getUTCFullYear();
    if (m < 0) return NaN;
    return [y - 1, y, y + 1].map((yy) => Date.UTC(yy, m, Number(day), Number(hhmm.slice(0, 2)), Number(hhmm.slice(2)))).sort((a, b) => Math.abs(a - now) - Math.abs(b - now))[0]!;
  };
  const out: [number, number][] = [];
  for (const p of when.split(/\s+and\s+|;\s*/)) {
    const a = /^(\d{4})Z\s*-\s*(\d{4})Z,\s*([A-Za-z]{3})\s+(\d{1,2})$/.exec(p.trim());
    const b = /^(\d{4})Z,\s*([A-Za-z]{3})\s+(\d{1,2})\s+to\s+(\d{4})Z,\s*([A-Za-z]{3})\s+(\d{1,2})$/.exec(p.trim());
    const s: [number, number] = a ? [at(a[1]!, a[3]!, a[4]!), at(a[2]!, a[3]!, a[4]!)] : b ? [at(b[1]!, b[2]!, b[3]!), at(b[4]!, b[5]!, b[6]!)] : [NaN, NaN];
    if (!(s[1] > s[0])) return [];
    out.push(s);
  }
  return out;
}

/** The calendar's names of contests, and their CONTEST_IDs (`$1`: CW, SSB or RTTY). */
const IDS: [RegExp, string][] = [
  [/^CQ Worldwide DX Contest, (CW|SSB|RTTY)$/, 'CQ-WW-$1'],
  [/^CQ WW WPX Contest, (CW|SSB)$/, 'CQ-WPX-$1'],
  [/^CQ WW RTTY WPX Contest$/, 'CQ-WPX-RTTY'],
  [/^CQ 160-Meter Contest, (CW|SSB)$/, 'CQ-160-$1'],
  [/^CQ Worldwide VHF /, 'CQ-VHF'],
  [/^ARRL Inter(?:\.|national) DX Contest, (CW|SSB)$/, 'ARRL-DX-$1'],
  [/^ARRL Sweepstakes Contest, (CW|SSB)$/, 'ARRL-SS-$1'],
  [/^ARRL 10-Meter Contest$/, 'ARRL-10'],
  [/^ARRL 160-Meter Contest$/, 'ARRL-160'],
  [/^ARRL RTTY Roundup$/, 'ARRL-RTTY'],
  [/^ARRL Inter(?:\.|national) Digital Contest$/, 'ARRL-DIGI'],
  [/^ARRL Field Day$/, 'ARRL-FD'],
  [/^ARRL January VHF Contest$/, 'ARRL-VHF-JAN'],
  [/^IARU HF World Championship$/, 'IARU-HF'],
  [/^World Wide Digi DX Contest$/, 'WW-DIGI'],
  [/^North American QSO Party, (CW|SSB|RTTY)$/, 'NAQP-$1'],
  [/^RSGB IOTA Contest$/, 'RSGB-IOTA'],
  [/^RSGB AFS Contest, (CW|SSB)$/, 'RSGB-AFS-$1'],
  [/^RSGB AFS Contest, Data(?:modes)?$/, 'RSGB-AFS-DATA'],
  [/^WAE DX Contest, /, 'WAEDC'],
  [/^Scandinavian Activity Contest, (CW|SSB)$/, 'SAC-$1'],
  [/^Russian DX Contest$/, 'RDXC'],
  [/^Worked All Germany Contest$/, 'WAG'],
  [/^JIDX CW Contest$/, 'JIDX-CW'],
  [/^JIDX Phone Contest$/, 'JIDX-SSB'],
  [/^ARI International DX Contest$/, 'ARI-DX'],
];

/** A contest's CONTEST_ID; one not known here is made of its name (`known` false). */
export function idOf(name: string): { id: string; known: boolean } {
  for (const [re, id] of IDS) {
    const m = re.exec(name.trim());
    if (m) return { id: id.replace('$1', m[1] ?? ''), known: true };
  }
  return { id: name.toUpperCase().replace(/[^A-Z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 32), known: false };
}

/** A logbook for a contest: its name with the year, its CONTEST_ID, the station's call, and what's sent where the rules
 *  and the station say it. */
export function bookFor(name: string, startMs: number, me: C.Me | null): BookIn {
  const { id } = idOf(name);
  const exch = me ? (C.rulesOf(id)?.sends(me).exch ?? '') : '';
  return { name: `${name} ${new Date(startMs).getUTCFullYear()}`, station_call: me?.call ?? '', operator: '', my_grid: '', contest: id, settings: exch ? { exch } : {} };
}
