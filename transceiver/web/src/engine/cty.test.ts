import { describe, expect, it } from 'vitest';
import { countryPart, find, flag, parse } from './cty';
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
});
