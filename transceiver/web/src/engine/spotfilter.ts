// Which spots are left out of the list and the panes: stations already worked, countries not needed, continents (the
// station's and the spotter's), bands and modes. The rules only; ui/spotsctl.ts gives them the logbook and the country
// table, and the list and the labels alike are drawn from what's left.

import type { ModeGroup } from './worked';
import type { Spot } from './spots';

export const CONTS = ['AF', 'AN', 'AS', 'EU', 'NA', 'OC', 'SA'] as const;
export type Cont = (typeof CONTS)[number];
export const CONT_NAME: Record<Cont, string> = { AF: 'Africa', AN: 'Antarctica', AS: 'Asia', EU: 'Europe', NA: 'North America', OC: 'Oceania', SA: 'South America' };
export const GROUPS: ModeGroup[] = ['CW', 'PHONE', 'DATA'];
export const GROUP_NAME: Record<ModeGroup, string> = { CW: 'CW', PHONE: 'Phone', DATA: 'Data' };
/** (the log's names for them) */
export const FILTER_BANDS = ['160m', '80m', '60m', '40m', '30m', '20m', '17m', '15m', '12m', '10m', '6m'];

export interface SpotFilter {
  /** Filtering at all (its choices kept while it's off: "Show all"). */
  on: boolean;
  /** Stations worked already hidden: on the spot's band, or on it in the spot's mode (CW, phone or data). */
  worked: '' | 'band' | 'mode';
  /** Only countries never worked, or not on the band, or not in the mode there. */
  needed: boolean;
  /** Only stations in these continents (none: any). */
  conts: Cont[];
  /** Only those spotted from these (none: anywhere; a spot naming no spotter isn't judged by it). */
  de: Cont[];
  modes: ModeGroup[];
  bands: string[];
}

export const FILTER_DEFAULTS: SpotFilter = { on: false, worked: '', needed: false, conts: [], de: [], modes: [], bands: [] };

const some = <T extends string>(v: unknown, all: readonly T[]): T[] => (Array.isArray(v) ? all.filter((x) => v.includes(x)) : []);

export function cleanFilter(v: unknown): SpotFilter {
  const f = (v && typeof v === 'object' ? v : {}) as Partial<Record<keyof SpotFilter, unknown>>;
  return {
    on: !!f.on,
    worked: f.worked === 'band' || f.worked === 'mode' ? f.worked : '',
    needed: !!f.needed,
    conts: some(f.conts, CONTS),
    de: some(f.de, CONTS),
    modes: some(f.modes, GROUPS),
    bands: some(f.bands, FILTER_BANDS),
  };
}

/** Whether anything is chosen (on or not). */
export const anyChosen = (f: SpotFilter): boolean => !!f.worked || f.needed || [f.conts, f.de, f.modes, f.bands].some((l) => l.length > 0);

/** Whether it hides anything: on, with something chosen. */
export const filtering = (f: SpotFilter): boolean => f.on && anyChosen(f);

/** A choice made: filtering goes on with it (one made after "Show all" starts afresh, not with what was put away). */
export function choose(f: SpotFilter, p: Partial<SpotFilter>): SpotFilter {
  const n = { ...(f.on ? f : FILTER_DEFAULTS), ...p, on: true };
  return anyChosen(n) ? n : { ...FILTER_DEFAULTS };
}

/** One of a list turned on or off. */
export const toggled = <T>(l: readonly T[], x: T): T[] => (l.includes(x) ? l.filter((y) => y !== x) : [...l, x]);

/** What the rules ask about a spot. */
export interface Facts {
  cont: (call: string) => string | null;
  band: (hz: number) => string;
  group: (s: Spot) => ModeGroup;
  /** The station worked on the spot's band, or (`mode`) on it in the spot's mode. */
  worked: (s: Spot, mode: boolean) => boolean;
  /** Its country worked on the band in the mode already; null: its country or band isn't known. */
  countryDone: (s: Spot) => boolean | null;
}

/** The rules, each on its own (the chips count what each hides). */
export type Rule = 'worked' | 'needed' | 'conts' | 'de' | 'modes' | 'bands';
export const RULES: Rule[] = ['bands', 'modes', 'conts', 'de', 'worked', 'needed'];

/** Broadcasters, and the marks the signal scan makes, aren't stations to work: never hidden. */
const judged = (s: Spot) => s.source !== 'eibi' && s.source !== 'voice' && s.source !== 'qrm';

/** Whether one rule hides a spot (as chosen, on or not). */
export function hides(rule: Rule, s: Spot, f: SpotFilter, k: Facts): boolean {
  if (!judged(s)) return false;
  switch (rule) {
    case 'bands':
      return f.bands.length > 0 && !f.bands.includes(k.band(s.hz));
    case 'modes':
      return f.modes.length > 0 && !f.modes.includes(k.group(s));
    case 'conts':
      return f.conts.length > 0 && !(f.conts as string[]).includes(k.cont(s.call) ?? '');
    case 'de':
      return f.de.length > 0 && !!s.spotter && !(f.de as string[]).includes(k.cont(spotterCall(s.spotter)) ?? '');
    case 'worked':
      return !!f.worked && k.worked(s, f.worked === 'mode');
    case 'needed':
      return f.needed && k.countryDone(s) !== false;
  }
}

export const passes = (s: Spot, f: SpotFilter, k: Facts): boolean => !filtering(f) || !RULES.some((r) => hides(r, s, f, k));

/** A spotter's call: a skimmer's "-#" and "-2-#", and a cluster node's SSID, gone. */
export const spotterCall = (s: string): string => s.toUpperCase().replace(/(-\d+)?(-#)?$/, '');

/** The filter said, for the sign that something is hidden. */
export function filterText(f: SpotFilter): string {
  if (!filtering(f)) return '';
  return [
    f.needed ? 'only countries needed' : '',
    f.worked ? `no stations worked on the band${f.worked === 'mode' ? ' in the mode' : ''}` : '',
    f.conts.length ? `only in ${f.conts.join(', ')}` : '',
    f.de.length ? `only spotted from ${f.de.join(', ')}` : '',
    f.modes.length ? `only ${f.modes.map((m) => GROUP_NAME[m]).join(', ')}` : '',
    f.bands.length ? `only ${f.bands.join(', ')}` : '',
  ]
    .filter(Boolean)
    .join('; ');
}
