// Awards: how far a logbook is towards each, worked and confirmed, and which QSOs, if they were confirmed, would add
// to one. Each award is what a QSO counts for in it (an entity, an entity on a band, a zone...), which confirmations
// its sponsor takes, and how many there are or are needed. Only those whose rules and lists are public, and that
// what a log holds can answer. (References, parks, summits, islands: logstats' refsWorked.)
//
// The rules, as their sponsors publish them (read 2026-12): ARRL (DXCC, DXCC Challenge, 5BDXCC, WAS, 5BWAS, VUCC:
// cards and LoTW), CQ (WAZ, 5BWAZ, WPX: cards and LoTW; eQSL only from its verified members, which a log doesn't say),
// IARU (WAC), RSGB (Worked ITU Zones: cards, LoTW or Club Log), DARC (WAE), JARL (WAJA: cards), RAC (Canadaward: cards
// and LoTW).

import { DXCC_TOTAL, type Q } from './logstats';

export type By = 'card' | 'lotw' | 'clublog';

export interface AwardDef {
  id: string;
  name: string;
  /** What counts, said plainly. */
  what: string;
  /** Out of (0: no total). */
  of: number;
  /** The whole of it: the rule in a line. */
  rule: string;
  by: readonly By[];
  /** What a QSO counts for in it, null nothing. */
  item: (q: Q) => string | null;
  /** That, as said ("Fiji on 20m"). */
  say?: (item: string) => string;
  /** No more than this many count of each part (an item's text before '|': a band). */
  each?: number;
  /** Worth among the others, for which QSO to have confirmed first. */
  worth: number;
  /** Shown only when something counts towards it. */
  onlyIfAny?: boolean;
}

const US = new Set(['United States', 'Alaska', 'Hawaii']);
const STATES = new Set('AL AK AZ AR CA CO CT DE FL GA HI ID IL IN IA KS KY LA ME MD MA MI MN MS MO MT NE NV NH NJ NM NY NC ND OH OK OR PA RI SC SD TN TX UT VT VA WA WV WI WY'.split(' '));
/** A US station's state (Washington DC counts as Maryland), '' none. */
export const stateOf = (q: Q): string => {
  if (!US.has(q.dxcc)) return '';
  const s = q.state === 'DC' ? 'MD' : q.state;
  return STATES.has(s) ? s : '';
};
const PROVINCES: Record<string, string> = {
  NS: 'Nova Scotia',
  QC: 'Quebec',
  ON: 'Ontario',
  MB: 'Manitoba',
  SK: 'Saskatchewan',
  AB: 'Alberta',
  BC: 'British Columbia',
  NT: 'Northwest Territories',
  NB: 'New Brunswick',
  NL: 'Newfoundland and Labrador',
  YT: 'Yukon',
  PE: 'Prince Edward Island',
  NU: 'Nunavut',
};
const OLD_PROVINCE: Record<string, string> = { PQ: 'QC', NF: 'NL', LB: 'NL', PEI: 'PE', NWT: 'NT', YK: 'YT' };
const CONTINENT: Record<string, string> = { EU: 'Europe', AS: 'Asia', AF: 'Africa', NA: 'North America', SA: 'South America', OC: 'Oceania' };
export const PREFECTURES =
  'Hokkaido Aomori Iwate Akita Yamagata Miyagi Fukushima Niigata Nagano Tokyo Kanagawa Chiba Saitama Ibaraki Tochigi Gunma Yamanashi Shizuoka Gifu Aichi Mie Kyoto Shiga Nara Osaka Wakayama Hyogo Toyama Fukui Ishikawa Okayama Shimane Yamaguchi Tottori Hiroshima Kagawa Tokushima Ehime Kochi Fukuoka Saga Nagasaki Kumamoto Oita Miyazaki Kagoshima Okinawa'.split(
    ' ',
  );

const FIVE = ['80m', '40m', '20m', '15m', '10m'];
const CHALLENGE = ['160m', '80m', '40m', '30m', '20m', '17m', '15m', '12m', '10m', '6m'];
const onBands = (bands: readonly string[], k: (q: Q) => string | null) => (q: Q) => {
  const v = bands.includes(q.band) && !q.sat ? k(q) : null;
  return v ? `${q.band}|${v}` : null;
};
/** "20m|Fiji": Fiji on 20m. */
const bandSaid = (pre = '') => (i: string) => {
  const [b, v] = i.split('|');
  return `${pre}${v} on ${b}`;
};
const dxcc = (q: Q) => q.dxcc || null;
const zone = (q: Q) => (q.cq >= 1 && q.cq <= 40 ? String(q.cq) : null);
const ARRL: readonly By[] = ['card', 'lotw'];

const vucc = (band: string, need: number): AwardDef => ({
  id: `vucc-${band}`,
  name: `VUCC ${band}`,
  what: `Squares on ${band}`,
  of: need,
  rule: `ARRL: ${need} grid squares on ${band} (not through satellites), the first level; then more by steps.`,
  by: ARRL,
  item: (q) => (q.band === band && !q.sat && q.square) || null,
  say: (i) => `square ${i} on ${band}`,
  worth: 3,
  onlyIfAny: true,
});

export const AWARDS: readonly AwardDef[] = [
  { id: 'dxcc', name: 'DXCC', what: 'DXCC entities (countries)', of: DXCC_TOTAL, rule: 'ARRL: 100 entities for the award; there are 340.', by: ARRL, item: dxcc, worth: 20 },
  {
    id: 'challenge',
    name: 'DXCC Challenge',
    what: 'Entities on each band, 160 to 6 m',
    of: 1000,
    rule: 'ARRL: 1,000 entities counted band by band, 160 to 6 m but not 60 m, the first level; then more by steps of 500.',
    by: ARRL,
    item: onBands(CHALLENGE, dxcc),
    say: bandSaid(),
    worth: 2,
  },
  {
    id: '5bdxcc',
    name: '5BDXCC',
    what: '100 entities on each of 5 bands',
    of: 500,
    rule: 'ARRL: 100 entities on each of 80, 40, 20, 15 and 10 m (no more than 100 of a band count here).',
    by: ARRL,
    item: onBands(FIVE, dxcc),
    say: bandSaid(),
    each: 100,
    worth: 1,
  },
  { id: 'waz', name: 'WAZ', what: 'CQ zones', of: 40, rule: 'CQ: all 40 zones.', by: ARRL, item: zone, say: (i) => `CQ zone ${i}`, worth: 12 },
  { id: '5bwaz', name: '5BWAZ', what: 'CQ zones on each of 5 bands', of: 200, rule: 'CQ: 150 of the 200 zones on 80, 40, 20, 15 and 10 m to start, for holders of WAZ.', by: ARRL, item: onBands(FIVE, zone), say: bandSaid('CQ zone '), worth: 2 },
  { id: 'wac', name: 'WAC', what: 'Continents', of: 6, rule: 'IARU: all six continents (Antarctica isn’t one of them).', by: ARRL, item: (q) => (CONTINENT[q.cont] ? q.cont : null), say: (i) => CONTINENT[i] ?? i, worth: 25 },
  {
    id: 'ituz',
    name: 'ITU zones',
    what: 'ITU zones on 5 bands',
    of: 70,
    rule: 'RSGB’s Worked ITU Zones: 70 zones on 80, 40, 20, 15 and 10 m together.',
    by: ['card', 'lotw', 'clublog'],
    item: (q) => (FIVE.includes(q.band) && !q.sat && q.itu >= 1 && q.itu <= 90 ? String(q.itu) : null),
    say: (i) => `ITU zone ${i}`,
    worth: 5,
  },
  {
    id: 'wae',
    name: 'WAE',
    what: 'Countries of the Worked All Europe list',
    of: 73,
    rule: 'DARC: 40 European countries for class III, 50 for II, 60 for I, with 100, 150 and 200 band points (a country counts on up to 5 bands). DARC checks confirmations in its own logbook.',
    by: ARRL,
    item: (q) => q.wae || null,
    say: (i) => `${i} (WAE)`,
    worth: 5,
  },
  { id: 'was', name: 'WAS', what: 'US states', of: 50, rule: 'ARRL: all 50 states (Washington DC counts as Maryland).', by: ARRL, item: (q) => stateOf(q) || null, say: (i) => `state ${i}`, worth: 10, onlyIfAny: true },
  { id: '5bwas', name: '5BWAS', what: 'US states on each of 5 bands', of: 250, rule: 'ARRL: all 50 states on each of 80, 40, 20, 15 and 10 m.', by: ARRL, item: onBands(FIVE, (q) => stateOf(q) || null), say: bandSaid('state '), worth: 1, onlyIfAny: true },
  {
    id: 'canada',
    name: 'Canadaward',
    what: 'Canadian provinces and territories',
    of: 13,
    rule: 'RAC: all 10 provinces and 3 territories (the province has to show in the confirmation).',
    by: ARRL,
    item: (q) => {
      const p = q.dxcc === 'Canada' ? (OLD_PROVINCE[q.state] ?? q.state) : '';
      return PROVINCES[p] ? p : null;
    },
    say: (i) => PROVINCES[i] ?? i,
    worth: 8,
    onlyIfAny: true,
  },
  { id: 'waja', name: 'WAJA', what: 'Japanese prefectures', of: 47, rule: 'JARL: a QSL card from each of the 47 prefectures.', by: ['card'], item: (q) => q.pref || null, say: (i) => `${PREFECTURES[Number(i) - 1] ?? i} (Japan)`, worth: 4, onlyIfAny: true },
  vucc('6m', 100),
  vucc('2m', 100),
  vucc('70cm', 50),
  vucc('23cm', 25),
  { id: 'grids', name: 'Squares', what: '4-character grid squares', of: 0, rule: 'Every square worked, on any band.', by: ARRL, item: (q) => q.square || null, say: (i) => `square ${i}`, worth: 0.2 },
  { id: 'wpx', name: 'WPX', what: 'Call prefixes', of: 0, rule: 'CQ: 400 prefixes for the mixed award, 300 for one mode.', by: ARRL, item: (q) => q.prefix || null, say: (i) => `prefix ${i}`, worth: 0.3 },
];

/** Whether a QSO is confirmed as an award takes it. */
export function countsFor(q: Q, d: Pick<AwardDef, 'by'>): boolean {
  if (d.by.includes('lotw')) {
    // (a QSL card or LoTW, Y or verified)
    if (q.confirmed) return true;
  } else if (d.by.includes('card') && q.card) return true;
  return d.by.includes('clublog') && q.clublog;
}

export interface Award {
  id: string;
  name: string;
  what: string;
  rule: string;
  worked: number;
  confirmed: number;
  of: number;
}

/** How many of a set of items count (`each`: at most so many of a part). */
function count(items: ReadonlySet<string>, each?: number): number {
  if (!each) return items.size;
  const by = new Map<string, number>();
  for (const i of items) {
    const k = i.split('|')[0]!;
    by.set(k, (by.get(k) ?? 0) + 1);
  }
  return [...by.values()].reduce((s, n) => s + Math.min(each, n), 0);
}

function sets(qs: readonly Q[], d: AwardDef): { worked: Set<string>; confirmed: Set<string> } {
  const worked = new Set<string>();
  const confirmed = new Set<string>();
  for (const q of qs) {
    const i = d.item(q);
    if (i === null) continue;
    worked.add(i);
    if (countsFor(q, d)) confirmed.add(i);
  }
  return { worked, confirmed };
}

/** Each award's progress, worked and confirmed. */
export function awards(qs: readonly Q[]): Award[] {
  const out: Award[] = [];
  for (const d of AWARDS) {
    const s = sets(qs, d);
    if (d.onlyIfAny && !s.worked.size) continue;
    out.push({ id: d.id, name: d.name, what: d.what, rule: d.rule, of: d.of, worked: count(s.worked, d.each), confirmed: count(s.confirmed, d.each) });
  }
  return out;
}

/** WAE's band points: a country on up to five bands counts once for each. */
export function waePoints(qs: readonly Q[], confirmed = false): number {
  const m = new Map<string, Set<string>>();
  for (const q of qs) if (q.wae && q.band && (!confirmed || q.confirmed)) m.set(q.wae, (m.get(q.wae) ?? new Set()).add(q.band));
  return [...m.values()].reduce((s, b) => s + Math.min(5, b.size), 0);
}

export interface Gain {
  award: string;
  name: string;
  item: string;
  /** "DXCC: Fiji". */
  text: string;
}

export interface Next {
  q: Q;
  /** What it would add if it were confirmed. */
  gains: Gain[];
  worth: number;
}

/** The QSOs of `qs` whose confirmation would add something new to an award (`only`: this one), each new thing given to
 *  one QSO: the one adding most, else the likeliest to be confirmed (`likely`, more is better), else the latest. Most
 *  first. What's confirmed already is by the whole logbook (`all`). */
export function whatNext(all: readonly Q[], qs: readonly Q[], only: string | null, likely: (q: Q) => number, limit = 200): Next[] {
  const defs = AWARDS.filter((d) => (only ? d.id === only : d.worth > 0));
  const have = new Map(defs.map((d) => [d.id, sets(all, d).confirmed]));
  // (a band of 5BDXCC with its hundred: no more needed)
  const full = (d: AwardDef, item: string) => {
    if (!d.each) return false;
    const k = `${item.split('|')[0]}|`;
    let n = 0;
    for (const i of have.get(d.id)!) if (i.startsWith(k)) n++;
    return n >= d.each;
  };
  const isFull = new Map<string, boolean>();
  const cands: { q: Q; gains: Gain[]; worth: number; likely: number }[] = [];
  for (const q of qs) {
    const gains: Gain[] = [];
    let worth = 0;
    for (const d of defs) {
      const item = d.item(q);
      if (item === null || have.get(d.id)!.has(item) || countsFor(q, d)) continue;
      const fk = `${d.id}|${item.split('|')[0]}`;
      if (d.each && !isFull.has(fk)) isFull.set(fk, full(d, item));
      if (d.each && isFull.get(fk)) continue;
      gains.push({ award: d.id, name: d.name, item, text: `${d.name}: ${d.say ? d.say(item) : item}` });
      worth += d.worth;
    }
    if (gains.length) cands.push({ q, gains, worth, likely: likely(q) });
  }
  const order = (a: (typeof cands)[number], b: (typeof cands)[number]) => b.worth - a.worth || b.likely - a.likely || b.q.t - a.q.t;
  cands.sort(order);
  const taken = new Set<string>();
  const out: Next[] = [];
  const worthOf = new Map(defs.map((d) => [d.id, d.worth]));
  // (each new thing once: what's left of a QSO after those before it)
  for (const c of cands) {
    const gains = c.gains.filter((g) => !taken.has(`${g.award}|${g.item}`));
    if (!gains.length) continue;
    for (const g of gains) taken.add(`${g.award}|${g.item}`);
    out.push({ q: c.q, gains, worth: gains.reduce((s, g) => s + worthOf.get(g.award)!, 0) });
  }
  return out.sort((a, b) => b.worth - a.worth || likely(b.q) - likely(a.q) || b.q.t - a.q.t).slice(0, limit);
}

/** The items of an award not worked yet, where the whole list is known (zones, states, provinces, prefectures,
 *  continents): what's left to work. */
export function notWorked(id: string, qs: readonly Q[]): string[] | null {
  const d = AWARDS.find((x) => x.id === id);
  const all: Record<string, string[]> = {
    waz: Array.from({ length: 40 }, (_, i) => String(i + 1)),
    wac: Object.keys(CONTINENT),
    was: [...STATES].sort(),
    canada: Object.keys(PROVINCES),
    waja: PREFECTURES.map((_, i) => String(i + 1).padStart(2, '0')),
  };
  if (!d || !all[id]) return null;
  const w = sets(qs, d).worked;
  return all[id].filter((i) => !w.has(i)).map((i) => (id === 'waz' || !d.say ? i : id === 'was' ? i : d.say(i).replace(' (Japan)', '')));
}

