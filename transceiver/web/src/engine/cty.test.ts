import { describe, expect, it } from 'vitest';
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
