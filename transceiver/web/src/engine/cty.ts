// Callsigns to their DXCC entity (country), from cty.dat (AD1C's country files, www.country-files.com) and a map of
// its entity names to ISO 3166-1 country codes (for the flags). For every decoder and anything else with a call:
// `lookup(call)`. The table is the server's (the one built in, or a newer one it fetched: server/src/ctyfile.rs), got
// on first use, and again when the server has another; until it's in, lookup gives null and `onReady` listeners are
// told when it can answer, and at each new one.

export interface Entity {
  /** cty.dat's name for it ("England", "Asiatic Russia"). */
  name: string;
  /** Its ISO 3166-1 alpha-2 country code ('' none: Antarctica's bases, international waters...). */
  iso2: string;
  /** Its primary prefix ("G", "UA9"). */
  prefix: string;
  continent: string;
  cq: number;
  itu: number;
  lat: number;
  /** East positive (cty.dat's is west positive). */
  lon: number;
  /** Hours from UTC. */
  utc: number;
  /** A WAE-only entity (cty.dat's '*'). */
  wae: boolean;
}

interface Db {
  exact: Map<string, Entity>;
  prefix: Map<string, Entity>;
  longest: number;
  /** Every entity, as its own line gives it (in the file's order). */
  entities: Entity[];
  /** Each entity's continents, by name: its own and any its prefixes override it with (Asiatic Russia's EU calls). */
  continents: Map<string, Set<string>>;
}

/** cty.dat's continents, by their two-letter codes. */
export const CONTINENTS: Record<string, string> = {
  AF: 'Africa',
  AN: 'Antarctica',
  AS: 'Asia',
  EU: 'Europe',
  NA: 'North America',
  OC: 'Oceania',
  SA: 'South America',
};

let db: Db | null = null;
let loading: Promise<void> | null = null;
/** The version the server says it has ('': it hasn't said), and that of the table here. */
let theirs = '';
let mine = '';
const ready = new Set<() => void>();

/** Parse cty.dat (with the ISO map, by entity name). */
export function parse(text: string, iso2: Record<string, string | null> = {}): Db {
  const out: Db = { exact: new Map(), prefix: new Map(), longest: 0, entities: [], continents: new Map() };
  // Records: an entity line (8 ':'-separated fields), then its prefixes on following lines to a ';'.
  const lines = text.replace(/\r/g, '').split('\n');
  let base: Entity | null = null;
  let list = '';
  const flush = () => {
    if (!base) return;
    for (const raw of list.split(',')) {
      let p = raw.trim();
      const b = base;
      if (!p) continue;
      const e: Entity = { ...b };
      const exact = p.startsWith('=');
      if (exact) p = p.slice(1);
      // Overrides: (CQ) [ITU] <lat/lon> {continent} ~UTC offset~
      p = p.replace(/\((\d+)\)/, (_, v) => ((e.cq = Number(v)), ''));
      p = p.replace(/\[(\d+)\]/, (_, v) => ((e.itu = Number(v)), ''));
      p = p.replace(/<([-\d.]+)\/([-\d.]+)>/, (_, a, b) => ((e.lat = Number(a)), (e.lon = -Number(b)), ''));
      p = p.replace(/\{(\w+)\}/, (_, v) => ((e.continent = v), ''));
      p = p.replace(/~([-\d.]+)~/, (_, v) => ((e.utc = Number(v)), ''));
      p = p.trim().toUpperCase();
      if (!p) continue;
      out.continents.get(b.name)?.add(e.continent);
      if (exact) out.exact.set(p, e);
      else {
        out.prefix.set(p, e);
        if (p.length > out.longest) out.longest = p.length;
      }
    }
    base = null;
    list = '';
  };
  for (const line of lines) {
    if (!line.trim()) continue;
    if (!/^\s/.test(line)) {
      flush();
      const f = line.split(':');
      if (f.length < 8) continue;
      const name = f[0]!.trim();
      let prefix = f[7]!.trim();
      const wae = prefix.startsWith('*');
      if (wae) prefix = prefix.slice(1);
      base = {
        name,
        iso2: iso2[name] ?? '',
        prefix,
        continent: f[3]!.trim(),
        cq: Number(f[1]),
        itu: Number(f[2]),
        lat: Number(f[4]),
        lon: -Number(f[5]),
        utc: -Number(f[6]),
        wae,
      };
      out.entities.push(base);
      out.continents.set(name, new Set([base.continent]));
      continue;
    }
    list += line;
    if (line.includes(';')) {
      list = list.slice(0, list.indexOf(';'));
      flush();
    }
  }
  flush();
  return out;
}

// What follows a '/' that doesn't change the country.
const SUFFIXES = new Set(['P', 'M', 'MM', 'AM', 'QRP', 'QRPP', 'A', 'B', 'LH', 'LGT', 'J', 'R', 'T', 'X', 'BCN', 'PM']);

/** The part of a call that names its country: "K1ABC" from "K1ABC/P", "PJ4" from "PJ4/K1ABC" or "K1ABC/PJ4". */
export function countryPart(call: string): string {
  const c = call.replace(/[<>]/g, '').trim().toUpperCase();
  const parts = c.split('/').filter(Boolean);
  if (parts.length <= 1) return parts[0] ?? '';
  const first = parts[0]!;
  const keep = parts.filter((p) => !SUFFIXES.has(p) && !/^\d$/.test(p));
  if (keep.length === 0) return first;
  if (keep.length === 1) return keep[0]!;
  // A prefix and a call: the shorter (the prefix), the first when they're as long.
  return keep.reduce((a, b) => (b.length < a.length ? b : a));
}

/** The entity of a call in a parsed table, or null. */
export function find(d: Db, call: string): Entity | null {
  const c = call.replace(/[<>]/g, '').trim().toUpperCase();
  if (!c || c === '...') return null;
  const ex = d.exact.get(c);
  if (ex) return ex;
  const p = countryPart(c);
  const ex2 = d.exact.get(p);
  if (ex2) return ex2;
  for (let i = Math.min(p.length, d.longest); i > 0; i--) {
    const e = d.prefix.get(p.slice(0, i));
    if (e) return e;
  }
  return null;
}

async function table(path: string): Promise<string> {
  const r = await fetch(path);
  const t = r.ok ? await r.text() : '';
  // (a path the server doesn't have gives the page itself: not a table)
  if (!t || t.trimStart().startsWith('<')) throw new Error('no cty.dat');
  return t;
}

/** The server says which version it has: another than the one here is read again (the old one answers until then). */
export function serverHas(version: string): void {
  if (!version || version === theirs) return;
  theirs = version;
  if (!db || mine === version) return;
  loading = null;
  void load();
}

function load(): Promise<void> {
  loading ??= (async () => {
    try {
      const [t, m] = await Promise.all([
        table('/api/cty/file').catch(() => table('cty/cty.dat')),
        fetch('cty/cty_iso2_map.json').then((r) => (r.ok ? r.json() : {})).catch(() => ({})),
      ]);
      db = parse(t, m as Record<string, string | null>);
      mine = /=VER(\d{8})/.exec(t)?.[1] ?? '';
      for (const f of ready) f();
    } catch {
      loading = null; // (tried again on the next lookup, or the server's next word of it)
      theirs = '';
    }
  })();
  return loading;
}

/** The DXCC entity of a call, or null (unknown, or the table not in yet: see `onReady`). */
export function lookup(call: string): Entity | null {
  if (!db) {
    void load();
    return null;
  }
  return find(db, call);
}

/** Every entity (by name), [] until the table is in (see `onReady`). */
export function entities(): Entity[] {
  if (!db) {
    void load();
    return [];
  }
  return [...db.entities].sort((a, b) => a.name.localeCompare(b.name));
}

/** The continents an entity's calls are in (its own, and any of its prefixes' overrides). */
export function continentsOf(name: string): string[] {
  return [...(db?.continents.get(name) ?? [])];
}

/** Called once the table is in (at once if it already is), and at each new one; gives a function that stops it. */
export function onReady(f: () => void): () => void {
  ready.add(f);
  if (db) f();
  else void load();
  return () => ready.delete(f);
}

/** A country code as its flag (a pair of regional indicators; drawn by the Twemoji flags font where the system has
 * no flags, as on Windows), or ''. */
export function flag(iso2: string): string {
  if (!/^[A-Za-z]{2}$/.test(iso2)) return '';
  return String.fromCodePoint(...[...iso2.toUpperCase()].map((c) => 0x1f1e6 + c.charCodeAt(0) - 65));
}

/** Use a table directly (tests). */
export function setTable(d: Db | null): void {
  db = d;
}
