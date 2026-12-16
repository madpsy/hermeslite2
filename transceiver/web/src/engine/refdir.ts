// The award programmes' reference lists (POTA parks, SOTA summits, WWFF areas) as the server keeps them: references
// offered as one is typed, and each one's name, place and locator.

import { useEffect, useState } from 'react';

export type Prog = 'pota' | 'sota' | 'wwff';

export interface Ref {
  ref: string;
  name: string;
  place: string;
  grid: string;
  active: boolean;
}

/** The programme of a reference field (theirs or the station's own). */
export const PROG_OF: Record<string, Prog> = { POTA_REF: 'pota', MY_POTA_REF: 'pota', SOTA_REF: 'sota', MY_SOTA_REF: 'sota', WWFF_REF: 'wwff', MY_WWFF_REF: 'wwff' };

/** The other station's reference fields, as the entry shows them. */
export const THEIR_REFS: { key: string; label: string; hint: string }[] = [
  { key: 'POTA_REF', label: 'POTA', hint: 'Their park (US-0001; two-fers with a comma)' },
  { key: 'SOTA_REF', label: 'SOTA', hint: 'Their summit (G/LD-001)' },
  { key: 'WWFF_REF', label: 'WWFF', hint: 'Their WWFF area (GFF-0001)' },
];

const found = new Map<string, Ref | null>();
const searched = new Map<string, Ref[]>();

/** A field's references: POTA's comma-separated (a two-fer), the others' one. */
export function refsIn(prog: Prog, v: string): string[] {
  const all = prog === 'pota' ? v.split(',') : [v];
  return all.map((x) => x.trim().toUpperCase()).filter(Boolean);
}

/** What's being typed: POTA's last of a two-fer, the others' whole. */
export function typing(prog: Prog, v: string): string {
  return (prog === 'pota' ? (v.split(',').pop() ?? '') : v).trim().toUpperCase();
}

/** The field with the one being typed replaced by a reference picked. */
export function withPicked(prog: Prog, v: string, picked: string): string {
  if (prog !== 'pota') return picked;
  const parts = v.split(',').map((x) => x.trim().toUpperCase());
  parts[parts.length - 1] = picked;
  return parts.filter(Boolean).join(',');
}

/** The references starting with `q` (2 characters or more). */
export async function search(prog: Prog, q: string): Promise<Ref[]> {
  const k = `${prog}|${q}`;
  if (q.length < 2) return [];
  const had = searched.get(k);
  if (had) return had;
  const r = await fetch(`/api/refs/${prog}?q=${encodeURIComponent(q)}`, { cache: 'no-store' });
  const list = r.ok ? ((await r.json()) as Ref[]) : [];
  if (searched.size > 500) searched.clear();
  searched.set(k, list);
  for (const x of list) found.set(`${prog}|${x.ref}`, x);
  return list;
}

/** One reference, null when the list hasn't it, undefined when that isn't known (no list yet, no answer). */
export async function lookup(prog: Prog, ref: string): Promise<Ref | null | undefined> {
  const k = `${prog}|${ref}`;
  if (found.has(k)) return found.get(k)!;
  const r = await fetch(`/api/refs/${prog}/${ref.split('/').map(encodeURIComponent).join('/')}`, { cache: 'no-store' }).catch(() => null);
  if (!r || (r.status !== 200 && r.status !== 404)) return undefined;
  const x = r.status === 200 ? ((await r.json()) as Ref) : null;
  found.set(k, x);
  return x;
}

/** A field's references as the lists have them (undefined: not known yet; null: not in the list). */
export function useRefs(prog: Prog, v: string): (Ref | null | undefined)[] {
  const refs = refsIn(prog, v);
  const key = refs.join(',');
  const [got, setGot] = useState<Record<string, Ref | null | undefined>>({});
  useEffect(() => {
    let live = true;
    const t = setTimeout(() => {
      for (const r of refs)
        if (r.length >= 3)
          void lookup(prog, r).then((x) => {
            if (live) setGot((g) => ({ ...g, [r]: x }));
          });
    }, 250);
    return () => {
      live = false;
      clearTimeout(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [prog, key]);
  return refs.map((r) => (r in got ? got[r] : undefined));
}

/** A reference said: "Acadia National Park (US-ME)", retired ones marked. */
export function said(x: Ref): string {
  return `${x.name}${x.place ? ` (${x.place})` : ''}${x.active ? '' : ', retired'}`;
}
