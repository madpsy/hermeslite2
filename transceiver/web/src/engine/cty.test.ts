import { describe, expect, it, vi } from 'vitest';
import { CONTINENTS, continentsOf, countryPart, entities, find, flag, parse, setTable } from './cty';
import text from '../../public/cty/cty.dat?raw';
import iso2 from '../../public/cty/cty_iso2_map.json';

const db = parse(text, iso2);

describe('cty.dat', () => {
  it('finds a call’s country by its longest prefix', () => {
    expect(find(db, 'G4ABC')).toMatchObject({ name: 'England', iso2: 'GB', continent: 'EU', prefix: 'G' });
    expect(find(db, 'K1ABC')).toMatchObject({ name: 'United States', iso2: 'US', continent: 'NA' });
    expect(find(db, 'JA1XYZ')).toMatchObject({ name: 'Japan', iso2: 'JP' });
    expect(find(db, 'GM4ABC')?.name).toBe('Scotland');
    expect(find(db, 'UA9ABC')?.name).toBe('Asiatic Russia');
    expect(find(db, 'VK2ABC')?.lon).toBeGreaterThan(100); // east positive
    expect(find(db, 'Q1ABC')).toBeNull();
  });

  it('reads portable and compound calls the way they count', () => {
    expect(countryPart('K1ABC/P')).toBe('K1ABC');
    expect(countryPart('PJ4/K1ABC')).toBe('PJ4');
    expect(countryPart('K1ABC/PJ4')).toBe('PJ4');
    expect(countryPart('<G4ABC/MM>')).toBe('G4ABC');
    expect(find(db, 'PJ4/K1ABC')?.name).toBe('Bonaire');
    expect(find(db, 'G4ABC/P')?.name).toBe('England');
    expect(find(db, '<DL1ABC>')?.name).toBe('Fed. Rep. of Germany');
  });

  it('has every country’s code, and the right Korea’s', () => {
    expect(db.entities.filter((e) => !(e.name in iso2)).map((e) => e.name)).toEqual([]);
    expect(['HL5ABC', 'P5ABC', 'D44AB'].map((c) => find(db, c)?.iso2)).toEqual(['KR', 'KP', 'CV']);
  });

  it('draws a country code as a flag', () => {
    expect(flag('gb')).toBe('\u{1F1EC}\u{1F1E7}');
    expect(flag('')).toBe('');
  });

  it('lists every entity once, with its continents (its prefixes\' overrides too)', () => {
    expect(db.entities.length).toBeGreaterThan(340);
    expect(new Set(db.entities.map((e) => e.name)).size).toBe(db.entities.length);
    for (const e of db.entities) expect(Object.keys(CONTINENTS)).toContain(e.continent);
    setTable(db);
    const names = entities().map((e) => e.name);
    expect(names).toContain('England');
    expect(names).toEqual([...names].sort((a, b) => a.localeCompare(b)));
    expect(continentsOf('England')).toEqual(['EU']);
    expect(continentsOf('Asiatic Russia')).toEqual(['AS']);
    expect(continentsOf('Nowhere')).toEqual([]);
    // a prefix's {continent} override counts as one of the entity's (none in today's file; the format has them)
    setTable(parse('Testland:  05:  08:  AS:  40.00:  -50.00:  -3.0:  TT:\n    TT,TT9{EU};\n'));
    expect(continentsOf('Testland').sort()).toEqual(['AS', 'EU']);
    setTable(null);
  });
});

describe('the server has another table', () => {
  const file = (v: string, name: string) => `${name}:  05:  08:  EU:  40.00:  -50.00:  -3.0:  TT:\n    TT,=VER${v};\n`;
  it('is read again, once for each version, the old one answering until it is in', async () => {
    vi.resetModules();
    const C = await import('./cty');
    let now = file('20260915', 'Oldland');
    const asked: string[] = [];
    vi.stubGlobal('fetch', async (u: string) => {
      asked.push(u);
      return { ok: true, text: async () => now, json: async () => ({}) };
    });
    let told = 0;
    const off = C.onReady(() => told++);
    await vi.waitFor(() => expect(told).toBe(1));
    expect(asked[0]).toBe('/api/cty/file');
    expect(C.lookup('TT1A')?.name).toBe('Oldland');
    const n = asked.length;
    C.serverHas('20260915');
    C.serverHas('');
    expect(asked.length).toBe(n);
    now = file('20261221', 'Newland');
    C.serverHas('20261221');
    C.serverHas('20261221');
    expect(C.lookup('TT1A')?.name).toBe('Oldland');
    await vi.waitFor(() => expect(told).toBe(2));
    expect(C.lookup('TT1A')?.name).toBe('Newland');
    expect(asked.filter((u) => u === '/api/cty/file')).toHaveLength(2);
    // the server's gone (an error page): the page's own copy
    off();
    vi.stubGlobal('fetch', async (u: string) => (u.startsWith('/api') ? { ok: true, text: async () => '<html>' } : { ok: true, text: async () => file('20270101', 'Ownland'), json: async () => ({}) }));
    C.serverHas('20270101');
    await vi.waitFor(() => expect(C.lookup('TT1A')?.name).toBe('Ownland'));
    vi.unstubAllGlobals();
  });
});
