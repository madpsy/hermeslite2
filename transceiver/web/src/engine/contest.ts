// Contests' scores: each contest's rules as written by its sponsor (bands, modes, what a QSO is worth, what counts as a
// multiplier and how often), the score of a logbook by them, and what one more QSO would be (a dupe, a new multiplier,
// a plain one). Only contests whose rules were read at the sponsor's own page are here (`source`); any other has no
// score, rather than a wrong one.
//
// A QSO the rules give nothing for (another band or mode, a station they don't let mine work) is left out of the count
// with the reason. One whose exchange is missing or can't be read counts for what is certain, and is listed, to be put
// right in the log: the score says it is short by those.

import type { Entity } from './cty';
import * as LF from './logfields';
import { WAE_PARENT, bandRank, wpxPrefix, type Group } from './logstats';
import * as MH from './maidenhead';

/** A QSO (or a call that might be one) as the rules see it. */
export interface Contact {
  id: number;
  call: string;
  band: string;
  mode: string;
  /** Its start, UTC ms. */
  at: number;
  /** The exchange received, as logged ('' none). */
  exch: string;
  grid: string;
}

/** A station by the country table: `wae` with the WAE list's extra countries kept apart, `dxcc` without. */
interface Place {
  call: string;
  wae: string;
  dxcc: string;
  cont: string;
  cq: number;
  itu: number;
  /** At sea (/MM) or in the air (/AM): in no country. */
  mobile: boolean;
}

export interface Me extends Place {
  grid: string;
  /** The exchange sent (its template: "14", "599 MA", "#"). */
  sent: string;
}

export interface Mult {
  kind: string;
  key: string;
  /** Its name in words ("Germany", "zone 14"). */
  text: string;
  /** By an exchange expected, not received. */
  guess?: true;
}

/** What the rules make of a QSO, dupes aside. `none`: no credit, and why. `missing`: what couldn't be told of it. */
interface Judged {
  points: number;
  mults: Mult[];
  none?: string;
  missing?: string;
}

export interface Rules {
  /** Its CONTEST_IDs. */
  ids: string[];
  name: string;
  /** The sponsor's rules. */
  source: string;
  bands: string[];
  /** The modes it's worked in, in words, and whether one is. */
  modes: { text: string; ok: (mode: string, g: Group) => boolean };
  dupe: LF.DupeRule;
  /** The multipliers' kinds, as headings; how often each counts. */
  kinds: { id: string; label: string }[];
  per: 'band' | 'mode' | 'once';
  judge: (me: Me, c: Contact, them: Place) => Judged;
  /** Its exchange sent, for a new logbook: the template, and what to put there when it isn't known here. */
  sends: (me: Me) => { exch: string; hint: string };
  /** Notes on how its rules are read here. */
  notes?: string[];
  /** No multipliers: the score is the points. */
  pointsOnly?: true;
}

// ---------------------------------------------------------------------------------------------------------------
// What an exchange says

/** The exchange's words, the report before the rest left out ("599 14" and "59 14": 14). */
export function words(exch: string): string[] {
  const w = exch.trim().toUpperCase().split(/[\s,;]+/).filter(Boolean);
  return w.length > 1 && /^[1-5][1-9N][9N]?$/.test(w[0]!) && (w[0]!.length === 3 || w[0]![0] === '5') ? w.slice(1) : w;
}

/** The last number of 1 to `max` in it, or 0. */
function numberIn(exch: string, max: number): number {
  for (const w of words(exch).reverse()) {
    if (/^\d{1,2}$/.test(w) && Number(w) >= 1 && Number(w) <= max) return Number(w);
  }
  return 0;
}

const list = (s: string) => s.split(' ');
/** The 48 states and the District of Columbia. */
const STATES = new Set(list('AL AZ AR CA CO CT DC DE FL GA ID IL IN IA KS KY LA ME MD MA MI MN MS MO MT NE NV NH NJ NM NY NC ND OH OK OR PA RI SC SD TN TX UT VT VA WA WV WI WY'));
/** Canada's provinces and territories, Labrador apart from Newfoundland, and the ways they're sent. */
const PROVINCES: Record<string, string> = {};
for (const [k, ...also] of [
  ['NB', 'VE9'], ['NS', 'VE1'], ['QC', 'VE2', 'PQ', 'QUE'], ['ON', 'VE3', 'ONT'], ['MB', 'VE4', 'MAN'], ['SK', 'VE5', 'SASK'], ['AB', 'VE6', 'ALTA'], ['BC', 'VE7'],
  ['NT', 'VE8', 'NWT'], ['NF', 'VO1', 'NL', 'NFLD'], ['LB', 'VO2', 'LAB'], ['NU', 'VY0'], ['YT', 'VY1', 'YK'], ['PE', 'VY2', 'PEI'],
] as string[][]) for (const a of [k!, ...also]) PROVINCES[a] = k!;
/** The ARRL's 32 Mexican multipliers. */
const MEXICO = new Set(list('AGS BAC BCS CAM CHI CHH CMX COA COL DGO EMX GTO GRO HGO JAL MIC MOR NAY NLE OAX PUE QRO QUI SLP SIN SON TAB TAM TLX VER YUC ZAC'));
/** The 85 ARRL and RAC sections. */
const SECTIONS = new Set(
  list(
    'CO IA KS MN MO ND NE SD CT EMA ME NH RI VT WMA ENY NLI NNJ NNY SNJ WNY DE EPA MDC WPA AL GA KY NC NFL PR SC SFL TN VA VI WCF AR LA MS NM NTX OK STX WTX EB LAX ORG PAC SB SCV SDG SF SJV SV AK AZ EWA ID MT NV OR UT WWA WY MI OH WV IL IN WI AB BC GH MB NB NL NS ONE ONN ONS PE QC SK TER',
  ),
);

function stateIn(exch: string): string {
  return words(exch).reverse().find((w) => STATES.has(w)) ?? '';
}

function provinceIn(exch: string, call: string): string {
  const w = words(exch).reverse().find((x) => PROVINCES[x]);
  // (NL is both: Labrador's by its VO2 call)
  return !w ? '' : w === 'NL' && /^VO2/.test(call) ? 'LB' : PROVINCES[w]!;
}

function sectionIn(exch: string): string {
  const w = words(exch).reverse().find((x) => SECTIONS.has(x) || /^(NWT|NT|NU|YT)$/.test(x));
  return !w ? '' : SECTIONS.has(w) ? w : 'TER';
}

/** A US or Canadian station's state or province. */
function qthIn(c: Contact, them: Place): Mult | null {
  const k = them.dxcc === 'Canada' ? provinceIn(c.exch, c.call) : stateIn(c.exch);
  return k ? { kind: 'qth', key: k, text: k } : null;
}

const square = (g: string) => (MH.isLocator(g.trim().slice(0, 4)) && g.trim().length >= 4 ? g.trim().slice(0, 4).toUpperCase() : '');

/** Between the centres of two 4-character squares, km (NaN: one isn't known). */
function squareKm(me: Me, c: Contact): { km: number; theirs: string } {
  const theirs = square(c.grid) || square(words(c.exch).reverse().find((w) => square(w)) ?? '');
  return { km: MH.path(square(me.grid), theirs)?.km ?? NaN, theirs };
}

// ---------------------------------------------------------------------------------------------------------------
// The rules

const HF = ['160m', '80m', '40m', '20m', '15m', '10m'];
const HF5 = HF.slice(1);
const CW: Rules['modes'] = { text: 'CW', ok: (_, g) => g === 'CW' };
const SSB: Rules['modes'] = { text: 'phone', ok: (_, g) => g === 'PH' };
const RTTY: Rules['modes'] = { text: 'RTTY', ok: (m) => m === 'RTTY' };
const NO_COUNTRY = 'its country isn’t known';
const SEA = 'the rules don’t say what a maritime mobile is worth';

const country = (name: string): Mult => ({ kind: 'cty', key: name, text: name });
const zone = (n: number): Mult => ({ kind: 'zone', key: String(n), text: `zone ${n}` });
const wve = (p: Place) => p.dxcc === 'United States' || p.dxcc === 'Canada';
/** The US possessions that are ARRL sections (a 160 m and Sweepstakes rule), and the section each is ('' not told by
 *  the call). */
const POSSESSION: Record<string, string> = {
  Alaska: 'AK', Hawaii: 'PAC', 'Kure Island': 'PAC', 'Mariana Islands': 'PAC', 'Baker & Howland Islands': 'PAC', Guam: 'PAC', 'Johnston Island': 'PAC', 'Midway Island': 'PAC',
  'Palmyra & Jarvis Islands': 'PAC', 'American Samoa': 'PAC', 'Swains Island': 'PAC', 'Wake Island': 'PAC', 'Puerto Rico': 'PR', 'US Virgin Islands': 'VI', 'Navassa Island': '', 'Desecheo Island': '',
};
const sectioned = (p: Place) => wve(p) || p.dxcc in POSSESSION;
const pad2 = (n: number) => (n ? String(n).padStart(2, '0') : '');
const cqZone = (me: Me) => ({ exch: pad2(me.cq), hint: 'your CQ zone' });
const serial = () => ({ exch: '#', hint: 'a serial number, one more each QSO' });
const sendsQth = (me: Me, dx: { exch: string; hint: string }) => (wve(me) ? { exch: '', hint: me.dxcc === 'Canada' ? 'your province, as ON' : 'your state, as MA' } : dx);

/** CQ WW (CW, SSB): the RTTY one differs in its points, and has states and provinces besides. */
const cqww = (rtty: boolean): Rules['judge'] => (me, c, them) => {
  const z = numberIn(c.exch, 40);
  const mults: Mult[] = z ? [zone(z)] : [];
  if (them.mobile) return { points: 0, mults, missing: SEA };
  if (!them.wae) return { points: 0, mults, missing: NO_COUNTRY };
  mults.push(country(them.wae));
  let missing = z ? '' : 'its zone';
  if (rtty && wve(them)) {
    const q = qthIn(c, them);
    if (q) mults.push(q);
    else missing = [missing, them.dxcc === 'Canada' ? 'its province' : 'its state'].filter(Boolean).join(' and ');
  }
  const points = them.cont !== me.cont ? 3 : them.wae === me.wae ? (rtty ? 1 : 0) : rtty ? 2 : me.cont === 'NA' ? 2 : 1;
  return { points, mults, ...(missing ? { missing } : {}) };
};

const wpx = (rtty: boolean): Rules['judge'] => (me, c, them) => {
  if (them.mobile) return { points: 0, mults: [], missing: SEA };
  const p = wpxPrefix(c.call);
  const mults = p ? [{ kind: 'pfx', key: p, text: p }] : [];
  if (!them.dxcc) return { points: 0, mults, missing: NO_COUNTRY };
  const low = ['160m', '80m', '40m'].includes(c.band) ? 2 : 1;
  if (them.cont !== me.cont) return { points: 3 * low, mults };
  if (them.dxcc === me.dxcc) return { points: rtty ? low : 1, mults };
  return { points: (rtty || me.cont === 'NA' ? 2 : 1) * low, mults };
};

const cq160: Rules['judge'] = (me, c, them) => {
  if (them.mobile) return { points: 5, mults: [] };
  if (!them.wae) return { points: 0, mults: [], missing: NO_COUNTRY };
  const points = them.wae === me.wae ? 2 : them.cont === me.cont ? 5 : 10;
  if (!wve(them)) return { points, mults: [country(them.wae)] };
  const q = qthIn(c, them);
  return q ? { points, mults: [q] } : { points, mults: [], missing: them.dxcc === 'Canada' ? 'its province' : 'its state' };
};

const arrlDx: Rules['judge'] = (me, c, them) => {
  if (!them.mobile && !them.dxcc) return { points: 0, mults: [], missing: NO_COUNTRY };
  const theirs = !them.mobile && wve(them);
  if (wve(me)) {
    if (theirs) return { points: 0, mults: [], none: 'W/VE stations work DX only' };
    return { points: 3, mults: them.mobile ? [] : [country(them.dxcc)] };
  }
  if (!theirs) return { points: 0, mults: [], none: 'DX stations work W/VE only' };
  const q = qthIn(c, them);
  return q ? { points: 3, mults: [q] } : { points: 3, mults: [], missing: them.dxcc === 'Canada' ? 'its province' : 'its state' };
};

const arrl10: Rules['judge'] = (_me, c, them) => {
  const points = LF.modeGroup(c.mode) === 'CW' ? 4 : 2;
  if (them.mobile) {
    const r = numberIn(c.exch, 3);
    return r ? { points, mults: [{ kind: 'itu', key: String(r), text: `ITU region ${r}` }] } : { points, mults: [], missing: 'its ITU region' };
  }
  if (!them.dxcc) return { points, mults: [], missing: NO_COUNTRY };
  const st = (k: string): Judged => ({ points, mults: [{ kind: 'qth', key: k, text: k }] });
  if (them.dxcc === 'Alaska') return st('AK');
  if (them.dxcc === 'Hawaii') return st('HI');
  if (them.dxcc === 'Mexico') {
    const m = words(c.exch).reverse().find((w) => MEXICO.has(w));
    return m ? { points, mults: [{ kind: 'xe', key: m, text: m }] } : { points, mults: [], missing: 'its state' };
  }
  if (!wve(them)) return { points, mults: [country(them.dxcc)] };
  const q = qthIn(c, them);
  return q ? { points, mults: [q] } : { points, mults: [], missing: them.dxcc === 'Canada' ? 'its province' : 'its state' };
};

/** Its section, as sent, or by its call for the possessions that are one. */
function section(c: Contact, them: Place): Mult | null {
  const s = sectionIn(c.exch) || (POSSESSION[them.dxcc] ?? '');
  return s ? { kind: 'sect', key: s, text: s } : null;
}

const arrl160: Rules['judge'] = (me, c, them) => {
  const mine = sectioned(me);
  if (!them.mobile && !them.dxcc) return { points: 0, mults: [], missing: NO_COUNTRY };
  if (!them.mobile && sectioned(them)) {
    const s = section(c, them);
    return { points: mine ? 2 : 5, mults: s ? [s] : [], ...(s ? {} : { missing: 'its section' }) };
  }
  if (!mine) return { points: 0, mults: [], none: 'DX stations work W/VE only' };
  return { points: 5, mults: them.mobile ? [] : [country(them.dxcc)] };
};

const roundup: Rules['judge'] = (_me, c, them) => {
  if (them.mobile) return { points: 1, mults: [] };
  if (!them.dxcc) return { points: 1, mults: [], missing: NO_COUNTRY };
  if (!wve(them)) return { points: 1, mults: [country(them.dxcc)] };
  const q = qthIn(c, them);
  return q ? { points: 1, mults: [q] } : { points: 1, mults: [], missing: them.dxcc === 'Canada' ? 'its province' : 'its state' };
};

const sweepstakes: Rules['judge'] = (me, c, them) => {
  if (!them.dxcc && !them.mobile) return { points: 0, mults: [], missing: NO_COUNTRY };
  if (!sectioned(me) || them.mobile || !sectioned(them)) return { points: 0, mults: [], none: 'only US and Canadian stations work each other in it' };
  const s = section(c, them);
  return { points: 2, mults: s ? [s] : [], ...(s ? {} : { missing: 'its section' }) };
};

const iaru: Rules['judge'] = (me, c, them) => {
  const last = words(c.exch).at(-1) ?? '';
  if (/^[A-Z][A-Z0-9]*$/.test(last)) {
    const official = /^(AC|R[123])$/.test(last);
    return { points: 1, mults: [{ kind: 'hq', key: last, text: official ? `IARU official ${last}` : `HQ ${last}` }] };
  }
  const z = numberIn(c.exch, 90);
  const mults = z ? [zone(z)] : [];
  if (!z) return { points: 0, mults, missing: 'its ITU zone or society' };
  if (z === ituOf(me)) return { points: 1, mults };
  if (them.mobile) return { points: 0, mults, missing: SEA };
  if (!them.cont) return { points: 0, mults, missing: NO_COUNTRY };
  return { points: them.cont === me.cont ? 3 : 5, mults };
};
/** My ITU zone: as I send it, else my country's. */
const ituOf = (me: Me) => numberIn(me.sent, 90) || me.itu;

const wwDigi: Rules['judge'] = (me, c) => {
  const { km, theirs } = squareKm(me, c);
  if (!theirs) return { points: 0, mults: [], missing: 'its locator' };
  const mults = [{ kind: 'field', key: theirs.slice(0, 2), text: `field ${theirs.slice(0, 2)}` }];
  return Number.isFinite(km) ? { points: 1 + Math.floor(km / 3000), mults } : { points: 0, mults, missing: 'your own locator' };
};

const arrlDigi: Rules['judge'] = (me, c) => {
  const { km, theirs } = squareKm(me, c);
  if (!Number.isFinite(km)) return { points: 0, mults: [], missing: theirs ? 'your own locator' : 'its locator' };
  return { points: 1 + Math.max(1, Math.ceil(km / 500)), mults: [] };
};

const ZONES = { id: 'zone', label: 'Zones' };
const CTYS = { id: 'cty', label: 'Countries' };
const QTHS = { id: 'qth', label: 'States/prov.' };
const SECTS = { id: 'sect', label: 'Sections' };
const cqwwKinds = [ZONES, CTYS];
const wpxKinds = [{ id: 'pfx', label: 'Prefixes' }];
const WVE_ONCE = 'The United States and Canada count by their states and provinces, not as countries besides.';
const CQWW = 'https://www.cqww.com/rules.htm';
const WPX = 'https://www.cqwpx.com/rules.htm';
const ARRL = 'https://contests.arrl.org/ContestRules/';
const digital = (m: string, g: Group) => g === 'DG' && m !== 'RTTY';
const myGrid = (me: Me) => ({ exch: square(me.grid), hint: 'your locator, 4 characters' });

export const RULES: readonly Rules[] = [
  { ids: ['CQ-WW-CW'], name: 'CQ World Wide DX, CW', source: CQWW, bands: HF, modes: CW, dupe: 'band', kinds: cqwwKinds, per: 'band', judge: cqww(false), sends: cqZone },
  { ids: ['CQ-WW-SSB'], name: 'CQ World Wide DX, SSB', source: CQWW, bands: HF, modes: SSB, dupe: 'band', kinds: cqwwKinds, per: 'band', judge: cqww(false), sends: cqZone },
  {
    ids: ['CQ-WW-RTTY'],
    name: 'CQ World Wide DX, RTTY',
    source: 'https://www.cqwwrtty.com/rules.htm',
    bands: HF5,
    modes: RTTY,
    dupe: 'band',
    kinds: [ZONES, CTYS, QTHS],
    per: 'band',
    judge: cqww(true),
    sends: (me) => (wve(me) ? { exch: '', hint: `your CQ zone and ${me.dxcc === 'Canada' ? 'province, as 04 ON' : 'state, as 05 MA'}` } : cqZone(me)),
  },
  { ids: ['CQ-WPX-CW'], name: 'CQ WPX, CW', source: WPX, bands: HF, modes: CW, dupe: 'band', kinds: wpxKinds, per: 'once', judge: wpx(false), sends: serial },
  { ids: ['CQ-WPX-SSB'], name: 'CQ WPX, SSB', source: WPX, bands: HF, modes: SSB, dupe: 'band', kinds: wpxKinds, per: 'once', judge: wpx(false), sends: serial },
  { ids: ['CQ-WPX-RTTY'], name: 'CQ WPX, RTTY', source: 'https://www.cqwpxrtty.com/rules.htm', bands: HF5, modes: RTTY, dupe: 'band', kinds: wpxKinds, per: 'once', judge: wpx(true), sends: serial },
  ...(['CW', 'SSB'] as const).map(
    (m): Rules => ({
      ids: [`CQ-160-${m}`],
      name: `CQ World Wide 160 m, ${m}`,
      source: 'https://www.cq160.com/rules.htm',
      bands: ['160m'],
      modes: m === 'CW' ? CW : SSB,
      dupe: 'band',
      kinds: [QTHS, CTYS],
      per: 'once',
      judge: cq160,
      sends: (me) => sendsQth(me, cqZone(me)),
      notes: [WVE_ONCE],
    }),
  ),
  ...(['CW', 'SSB'] as const).map(
    (m): Rules => ({
      ids: [`ARRL-DX-${m}`],
      name: `ARRL International DX, ${m === 'CW' ? 'CW' : 'phone'}`,
      source: `${ARRL}DX-Rules.pdf`,
      bands: HF,
      modes: m === 'CW' ? CW : SSB,
      dupe: 'band',
      kinds: [CTYS, QTHS],
      per: 'band',
      judge: arrlDx,
      sends: (me) => sendsQth(me, { exch: '', hint: 'your power in watts, as 100' }),
    }),
  ),
  {
    ids: ['ARRL-10'],
    name: 'ARRL 10 metres',
    source: `${ARRL}10M-Rules.pdf`,
    bands: ['10m'],
    modes: { text: 'CW and phone', ok: (_, g) => g !== 'DG' },
    dupe: 'band-mode',
    kinds: [QTHS, { id: 'xe', label: 'Mexico' }, CTYS, { id: 'itu', label: 'ITU regions' }],
    per: 'mode',
    judge: arrl10,
    sends: (me) => (me.dxcc === 'Alaska' ? { exch: 'AK', hint: '' } : me.dxcc === 'Hawaii' ? { exch: 'HI', hint: '' } : me.dxcc === 'Mexico' ? { exch: '', hint: 'your state, as JAL' } : sendsQth(me, serial())),
    notes: ['The United States, Canada and Mexico count by their states and provinces, not as countries besides.'],
  },
  {
    ids: ['ARRL-160'],
    name: 'ARRL 160 metres',
    source: `${ARRL}160M-Rules.pdf`,
    bands: ['160m'],
    modes: CW,
    dupe: 'band',
    kinds: [SECTS, CTYS],
    per: 'once',
    judge: arrl160,
    sends: (me) => (sectioned(me) ? { exch: POSSESSION[me.dxcc] ?? '', hint: 'your ARRL or RAC section, as EMA' } : { exch: '', hint: 'nothing but the report' }),
  },
  { ids: ['ARRL-RTTY'], name: 'ARRL RTTY Roundup', source: `${ARRL}RTTY-RU-Rules.pdf`, bands: HF5, modes: RTTY, dupe: 'band', kinds: [QTHS, CTYS], per: 'once', judge: roundup, sends: (me) => sendsQth(me, serial()) },
  ...(['CW', 'SSB'] as const).map(
    (m): Rules => ({
      ids: [`ARRL-SS-${m}`],
      name: `ARRL November Sweepstakes, ${m === 'CW' ? 'CW' : 'phone'}`,
      source: `${ARRL}SS-Rules.pdf`,
      bands: HF,
      modes: m === 'CW' ? CW : SSB,
      dupe: 'once',
      kinds: [SECTS],
      per: 'once',
      judge: sweepstakes,
      sends: () => ({ exch: '', hint: '# (the serial), your precedence, call, check and section, as # A W9JJ 79 CT' }),
    }),
  ),
  { ids: ['ARRL-DIGI'], name: 'ARRL International Digital', source: `${ARRL}Digital-Rules.pdf`, bands: [...HF, '6m'], modes: { text: 'digital modes other than RTTY', ok: digital }, dupe: 'band', kinds: [], per: 'once', pointsOnly: true, judge: arrlDigi, sends: myGrid },
  {
    ids: ['IARU-HF'],
    name: 'IARU HF World Championship',
    source: `${ARRL}IARU-HF-Rules.pdf`,
    bands: HF,
    modes: { text: 'CW and phone', ok: (_, g) => g !== 'DG' },
    dupe: 'band-mode',
    kinds: [ZONES, { id: 'hq', label: 'HQ stations' }],
    per: 'band',
    judge: iaru,
    sends: (me) => ({ exch: pad2(me.itu), hint: 'your ITU zone' }),
  },
  { ids: ['WW-DIGI'], name: 'World Wide Digi DX', source: 'https://ww-digi.com/rules.htm', bands: HF, modes: { text: 'FT8 and FT4', ok: (m) => m === 'FT8' || m === 'FT4' }, dupe: 'band', kinds: [{ id: 'field', label: 'Fields' }], per: 'band', judge: wwDigi, sends: myGrid },
  ...(['CW', 'SSB', 'DATA'] as const).map(
    (m): Rules => ({
      ids: [`RSGB-AFS-${m}`],
      name: `RSGB AFS, ${m === 'DATA' ? 'datamodes' : m}`,
      source: 'https://www.rsgbcc.org/hf/rules/2027/rafs.shtml',
      bands: ['80m', '40m'],
      modes: m === 'CW' ? CW : m === 'SSB' ? SSB : { text: 'PSK63 and RTTY', ok: (x) => x === 'PSK63' || x === 'RTTY' },
      dupe: 'band-each',
      kinds: [],
      per: 'once',
      pointsOnly: true,
      judge: () => ({ points: 1, mults: [] }),
      sends: serial,
      ...(m === 'DATA' ? { notes: ['A station counts once on PSK63 and once on RTTY on each band. The Cabrillo log gives PSK63 as PS and RTTY as RY, as the RSGB asks.'] } : {}),
    }),
  ),
];

const byId = new Map(RULES.flatMap((r) => r.ids.map((i) => [i, r] as const)));
/** A contest's rules by its CONTEST_ID, or null: not here, so no score. */
export const rulesOf = (id: string): Rules | null => byId.get(id.trim().toUpperCase()) ?? null;

// ---------------------------------------------------------------------------------------------------------------
// The score

export type Look = (call: string) => Entity | null;

function placeOf(call: string, look: Look): Place {
  const c = call.trim().toUpperCase();
  const mobile = /\/(MM|AM)$/.test(c);
  const e = mobile ? null : look(c);
  const wae = e?.name ?? '';
  return { call: c, wae, dxcc: WAE_PARENT[wae] ?? wae, cont: e?.continent ?? '', cq: e?.cq ?? 0, itu: e?.itu ?? 0, mobile };
}

export function meOf(call: string, grid: string, sent: string, look: Look): Me {
  return { ...placeOf(call, look), grid, sent };
}

/** A score's line: a band's (or in a contest whose multipliers count by mode, a mode's). */
export interface Line {
  name: string;
  qsos: number;
  points: number;
  /** New multipliers, by kind. */
  mults: Record<string, number>;
}

export interface Problem {
  id: number;
  call: string;
  band: string;
  at: number;
  why: string;
}

export interface Score {
  rules: Rules;
  me: Me;
  qsos: number;
  points: number;
  mults: number;
  total: number;
  dupes: number;
  lines: Line[];
  /** QSOs whose exchange doesn't say all the rules need: counted for what's certain. */
  unsure: Problem[];
  /** QSOs worth nothing by the rules, and why (dupes not among them). */
  none: Problem[];
  /** The contest's start, when QSOs from before (the logbook's last time) were left out; null none were. */
  since: number | null;
  /** The multipliers had, as `slotOf` names them; the QSOs, as `dupeKey` does. */
  had: Set<string>;
  worked: Set<string>;
}

const dupeKey = (rule: LF.DupeRule, c: Pick<Contact, 'call' | 'band' | 'mode'>) =>
  `${c.call}|${LF.dupeSlot(rule, c.band, c.mode)}`;
const slotOf = (r: Rules, c: Pick<Contact, 'band' | 'mode'>, m: Mult) => `${r.per === 'band' ? c.band : r.per === 'mode' ? LF.modeGroup(c.mode) : ''}|${m.kind}|${m.key}`;
const lineName = (r: Rules, c: Contact) => (r.per === 'mode' ? (LF.modeGroup(c.mode) === 'CW' ? 'CW' : 'Phone') : c.band);

/** QSOs further apart than this are two contests' (a logbook kept for the same one every year). */
const APART_MS = 5 * 86_400_000;

/** Why a QSO isn't the contest's at all, or null. */
function outside(r: Rules, c: Pick<Contact, 'band' | 'mode'>): string | null {
  if (!r.bands.includes(c.band)) return `${c.band || 'its band'} isn’t in this contest`;
  if (!r.modes.ok(c.mode, LF.modeGroup(c.mode))) return `${c.mode || 'its mode'} isn’t in this contest (${r.modes.text})`;
  return null;
}

/** The score of a logbook's QSOs: the latest contest's among them. */
export function score(r: Rules, me: Me, all: readonly Contact[], look: Look): Score {
  const qs = [...all].sort((a, b) => a.at - b.at || a.id - b.id);
  let from = qs.length ? qs.length - 1 : 0;
  while (from > 0 && qs[from]!.at - qs[from - 1]!.at <= APART_MS) from--;
  const s: Score = { rules: r, me, qsos: 0, points: 0, mults: 0, total: 0, dupes: 0, lines: [], unsure: [], none: [], since: from > 0 ? qs[from]!.at : null, had: new Set(), worked: new Set() };
  const lines = new Map<string, Line>();
  for (const c of qs.slice(from)) {
    const say = (why: string): Problem => ({ id: c.id, call: c.call, band: c.band, at: c.at, why });
    const out = outside(r, c);
    if (out) {
      s.none.push(say(out));
      continue;
    }
    const k = dupeKey(r.dupe, c);
    if (s.worked.has(k)) {
      s.dupes++;
      continue;
    }
    const j = r.judge(me, c, placeOf(c.call, look));
    s.worked.add(k);
    if (j.none) {
      s.none.push(say(j.none));
      continue;
    }
    if (j.missing) s.unsure.push(say(j.missing));
    const name = lineName(r, c);
    const l = lines.get(name) ?? { name, qsos: 0, points: 0, mults: {} };
    lines.set(name, l);
    s.qsos++;
    s.points += j.points;
    l.qsos++;
    l.points += j.points;
    for (const m of j.mults) {
      const slot = slotOf(r, c, m);
      if (s.had.has(slot)) continue;
      s.had.add(slot);
      s.mults++;
      l.mults[m.kind] = (l.mults[m.kind] ?? 0) + 1;
    }
  }
  s.total = r.pointsOnly ? s.points : s.points * s.mults;
  s.lines = [...lines.values()].sort((a, b) => bandRank(a.name) - bandRank(b.name));
  return s;
}

// ---------------------------------------------------------------------------------------------------------------
// One more

/** What working a station would be. `mults`: the new ones (those by an exchange only expected marked `guess`);
 *  `missing`: what isn't known, that could make it one. */
export type Verdict =
  | { kind: 'dupe' }
  | { kind: 'none'; why: string }
  | { kind: 'mult' | 'qso'; points: number; mults: Mult[]; missing: string };

/** `exch`: as received; else `expected` (from the call history or an earlier QSO), which is said to be a guess. */
export function verdict(s: Score, c: Pick<Contact, 'call' | 'band' | 'mode' | 'exch' | 'grid'>, look: Look, expected = ''): Verdict | null {
  const call = c.call.trim().toUpperCase();
  const them = placeOf(call, look);
  if (!call || (!them.dxcc && !them.mobile)) return null;
  const out = outside(s.rules, c);
  if (out) return { kind: 'none', why: out };
  if (s.worked.has(dupeKey(s.rules.dupe, { ...c, call }))) return { kind: 'dupe' };
  const guess = !c.exch.trim() && !!expected;
  const j = s.rules.judge(s.me, { id: 0, at: 0, ...c, call, exch: guess ? expected : c.exch }, them);
  if (j.none) return { kind: 'none', why: j.none };
  const mults = j.mults.filter((m) => !s.had.has(slotOf(s.rules, c, m))).map((m) => (guess && m.kind !== 'cty' && m.kind !== 'pfx' ? { ...m, guess: true as const } : m));
  return { kind: mults.length ? 'mult' : 'qso', points: j.points, mults, missing: j.missing ?? '' };
}

/** A logbook's QSOs of a contest, from the page's index. */
export function contactsOf(idx: LF.Index, book: number): Contact[] {
  const out: Contact[] = [];
  for (let i = 0; i < idx.id.length; i++) {
    if (idx.book[i] !== book) continue;
    out.push({ id: idx.id[i]!, call: idx.call[i]!, band: idx.band[i]!, mode: idx.mode[i]!, at: idx.at[i]!, exch: idx.exch?.[i] ?? '', grid: idx.grid[i]! });
  }
  return out;
}

/** The QSO rate, an hour's, over the last `min` minutes. */
export function rate(at: readonly number[], now: number, min: number): number {
  const n = at.filter((t) => t <= now && t > now - min * 60_000).length;
  return Math.round((n * 60) / min);
}
