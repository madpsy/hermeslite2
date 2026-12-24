// Call history files: what stations have sent in a contest before, so what to expect from them can be shown before they
// send it. N1MM Logger+'s text format, which is how such files are passed around: a line a call, its fields between
// commas or semicolons, in the order N1MM gives them unless the file has an `!!Order!!` line; `#` lines are remarks, the
// other `!!...!!` lines N1MM's own instructions. (https://n1mmwp.hamdocs.com/setup/call-history/)
//
// The file is kept by the server with the logbook it's for (server/src/contests.rs) and read here.

import type { Entity } from './cty';
import * as MH from './maidenhead';

/** The fields' names, in the order a file without an `!!Order!!` line has them. */
const FIELDS = ['call', 'name', 'loc1', 'loc2', 'sect', 'state', 'ck', 'birthdate', 'exch1', 'misc', 'power', 'cqzone', 'ituzone', 'usertext', 'lastupdatenote'] as const;
type Field = (typeof FIELDS)[number];
export type Rec = Partial<Record<Field, string>>;

export interface History {
  /** By call. */
  calls: Map<string, Rec>;
  /** Lines that held no call. */
  skipped: number;
}

const CALL = /^(?=.*\d)(?=.*[A-Z])[A-Z0-9/]{3,15}$/;
/** What N1MM writes for nothing. */
const EMPTY: Rec = { ck: '-1', birthdate: '1900-01-01' };

export function parse(text: string): History {
  const calls = new Map<string, Rec>();
  let order: (Field | null)[] = [...FIELDS];
  let skipped = 0;
  for (const raw of text.replace(/^\uFEFF/, '').split(/\r\n|\r|\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('#')) continue;
    const parts = line.split(/[,;]/).map((p) => p.trim());
    if (line.startsWith('!!')) {
      if (/^!!order!!$/i.test(parts[0]!)) order = parts.slice(1).map((p) => FIELDS.find((f) => f === p.toLowerCase()) ?? null);
      continue;
    }
    const r: Rec = {};
    parts.forEach((v, i) => {
      const f = order[i];
      if (f && v && v !== EMPTY[f]) r[f] = v;
    });
    const call = (r.call ?? '').toUpperCase();
    if (!CALL.test(call)) {
      skipped++;
      continue;
    }
    delete r.call;
    calls.set(call, r);
  }
  return { calls, skipped };
}

/** A call's record: as it is, or without what's after a stroke (K1ABC/P: K1ABC's). */
export function find(h: History, call: string): Rec | null {
  const c = call.trim().toUpperCase();
  return h.calls.get(c) ?? h.calls.get(c.split('/').sort((a, b) => b.length - a.length)[0]!) ?? null;
}

/** What a station is expected to send in a contest, as it would be typed ('' nothing to go by), by its record. `at`:
 *  its country. (A field may be under another name: CQ WW files have the zone in Sect as often as in CqZone.) */
export function expected(contest: string, r: Rec, at: Entity | null): string {
  const id = contest.trim().toUpperCase();
  const zone = (max: number, own: string | undefined) => [own, r.exch1, r.sect].find((v) => /^\d{1,2}$/.test(v ?? '') && Number(v) >= 1 && Number(v) <= max) ?? '';
  const state = () => (r.state || [r.exch1, r.sect].find((v) => /^[A-Z]{2,3}$/i.test(v ?? '')) || '').toUpperCase();
  const wve = at?.name === 'United States' || at?.name === 'Canada';
  const join = (...a: string[]) => a.filter(Boolean).join(' ');
  if (/^CQ-WW-(CW|SSB)$/.test(id)) return zone(40, r.cqzone);
  if (id === 'CQ-WW-RTTY') return join(zone(40, r.cqzone), wve ? state() : '');
  if (/^CQ-160-/.test(id)) return wve ? state() : zone(40, r.cqzone);
  if (/^ARRL-DX-/.test(id)) return wve ? state() : (r.power ?? r.exch1 ?? '').toUpperCase();
  if (id === 'ARRL-10') return wve || ['Alaska', 'Hawaii', 'Mexico'].includes(at?.name ?? '') ? state() : '';
  if (id === 'ARRL-RTTY') return wve ? state() : '';
  if (id === 'ARRL-160') return (r.sect || r.exch1 || '').toUpperCase();
  // (the serial and precedence are new each time)
  if (/^ARRL-SS-/.test(id)) return join(r.ck ?? '', (r.sect || r.exch1 || '').toUpperCase());
  if (id === 'IARU-HF') return zone(90, r.ituzone) || ([r.exch1, r.sect].find((v) => /^[A-Z][A-Z0-9]*$/i.test(v ?? '')) ?? '').toUpperCase();
  if (id === 'WW-DIGI' || id === 'ARRL-DIGI') return ([r.loc1, r.exch1, r.sect].find((v) => v && MH.isLocator(v) && v.length >= 4) ?? '').slice(0, 4).toUpperCase();
  if (/^NAQP-/.test(id)) return join((r.name ?? '').toUpperCase(), state());
  // (a serial number is never expected)
  if (/^CQ-WPX-/.test(id)) return '';
  return (r.exch1 || r.sect || r.state || r.cqzone || '').toUpperCase();
}

/** The contests whose exchange is the locator, which has a field of its own. */
export const byGrid = (contest: string): boolean => /^(WW|ARRL)-DIGI$/i.test(contest.trim());
