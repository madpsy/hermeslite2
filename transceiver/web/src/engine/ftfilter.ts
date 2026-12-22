// The FT decoder window's filters: text (in the message), CQ only, countries and continents (the sender's, from
// cty.dat), all together. The decode list and the calls on the waterfalls follow the same ones (a call to this
// station shown on the waterfalls whatever they are, and in the list with CQ only). Kept by receiver while the page runs.

import * as cty from './cty';
import type { Entity } from './cty';
import type { FtCall } from './ftcalls';
import { senderOf } from './ftseq';

export interface DecFilter {
  text: string;
  cqOnly: boolean;
  /** cty.dat entity names; none: any. */
  countries: string[];
  /** Two-letter continent codes; none: any. */
  continents: string[];
}

export const NONE: DecFilter = { text: '', cqOnly: false, countries: [], continents: [] };

/** Whether a message is another station's to `me` ('' none). */
export function toMe(message: string, me: string): boolean {
  return !!me && message.split(/\s+/).some((w) => w.replace(/[<>]/g, '') === me) && senderOf(message).call !== me;
}

/** Whether a decode's message passes (`sender`: its sender's entity, asked for only when countries or continents
 * are chosen; unknown fails then). CQ only lets by what's sent to `me` too: a station calling isn't missed. */
export function passes(f: DecFilter, message: string, sender: () => Entity | null, me = ''): boolean {
  if (f.cqOnly && !/^CQ\b/.test(message) && !toMe(message, me)) return false;
  const t = f.text.trim().toUpperCase();
  if (t && !message.toUpperCase().includes(t)) return false;
  return !(f.countries.length || f.continents.length) || placePasses(f, sender());
}

/** Whether a station's entity passes the countries and continents chosen (any, with none chosen; unknown fails
 * otherwise). */
export function placePasses(f: Pick<DecFilter, 'countries' | 'continents'>, e: Entity | null): boolean {
  if (!f.countries.length && !f.continents.length) return true;
  if (!e) return false;
  if (f.countries.length && !f.countries.includes(e.name)) return false;
  if (f.continents.length && !f.continents.includes(e.continent)) return false;
  return true;
}

/** The calls the filters leave on a waterfall (a call to this station always). */
export function callsPassing(calls: FtCall[], f: DecFilter): FtCall[] {
  if (f === NONE) return calls;
  return calls.filter((c) => c.kind === 'me' || passes(f, c.decode.message, () => cty.lookup(c.call)));
}

/** The countries to choose from with `continents` chosen (all with none); `of`: an entity's continents. */
export function countriesIn(all: readonly Entity[], continents: readonly string[], of: (name: string) => string[]): Entity[] {
  if (!continents.length) return [...all];
  return all.filter((e) => of(e.name).some((c) => continents.includes(c)));
}

/** The continents changed: the countries chosen outside all of them dropped (a filter that could pass nothing). */
export function withContinents(f: DecFilter, continents: string[], of: (name: string) => string[]): DecFilter {
  const countries = continents.length ? f.countries.filter((n) => of(n).some((c) => continents.includes(c))) : f.countries;
  return { ...f, continents, countries };
}

const byRx = new Map<number, DecFilter>();
const watchers = new Set<() => void>();
export const filterOf = (rx: number): DecFilter => byRx.get(rx) ?? NONE;
export function setFilter(rx: number, f: DecFilter): void {
  const empty = !f.text && !f.cqOnly && !f.countries.length && !f.continents.length;
  if (empty) byRx.delete(rx);
  else byRx.set(rx, f);
  for (const w of watchers) w();
}
export function onFilter(fn: () => void): () => void {
  watchers.add(fn);
  return () => watchers.delete(fn);
}
