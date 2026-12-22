import { describe, expect, it } from 'vitest';
import type { Entity } from './cty';
import { callsOf } from './ftcalls';
import { callsPassing, countriesIn, filterOf, NONE, onFilter, passes, placePasses, setFilter, withContinents, type DecFilter } from './ftfilter';
import type { FtDecode } from './decoders/ft';

const ent = (name: string, continent: string): Entity => ({ name, continent, iso2: '', prefix: '', cq: 0, itu: 0, lat: 0, lon: 0, utc: 0, wae: false });
const G = ent('England', 'EU');
const JA = ent('Japan', 'AS');
const W = ent('United States', 'NA');
const F = (p: Partial<DecFilter>): DecFilter => ({ ...NONE, ...p });

describe('the decode filters', () => {
  it('passes on every filter together', () => {
    expect(passes(NONE, 'G4XYZ K1ABC -10', () => W)).toBe(true);
    expect(passes(F({ cqOnly: true }), 'G4XYZ K1ABC -10', () => W)).toBe(false);
    expect(passes(F({ cqOnly: true }), 'CQ K1ABC FN42', () => W)).toBe(true);
    // text, any case
    expect(passes(F({ text: 'fn42' }), 'CQ K1ABC FN42', () => W)).toBe(true);
    expect(passes(F({ text: 'IO91' }), 'CQ K1ABC FN42', () => W)).toBe(false);
    // countries, continents
    expect(passes(F({ countries: ['England', 'Japan'] }), 'CQ G4XYZ IO91', () => G)).toBe(true);
    expect(passes(F({ countries: ['Japan'] }), 'CQ G4XYZ IO91', () => G)).toBe(false);
    expect(passes(F({ continents: ['EU'] }), 'CQ G4XYZ IO91', () => G)).toBe(true);
    expect(passes(F({ continents: ['AS', 'NA'] }), 'CQ G4XYZ IO91', () => G)).toBe(false);
    // all at once: a CQ, from Japan, with JA in it
    const all = F({ cqOnly: true, text: 'JA', countries: ['Japan'], continents: ['AS'] });
    expect(passes(all, 'CQ JA1ABC PM95', () => JA)).toBe(true);
    expect(passes(all, 'G4XYZ JA1ABC -10', () => JA)).toBe(false);
    // an unknown sender fails a country or continent filter, and isn't looked up without one
    expect(passes(F({ continents: ['EU'] }), 'CQ XX0XX', () => null)).toBe(false);
    expect(passes(F({ cqOnly: true }), 'CQ XX0XX', () => { throw new Error('looked up'); })).toBe(true);
    // a station alone (the map windows)
    expect(placePasses({ countries: [], continents: [] }, null)).toBe(true);
    expect(placePasses({ countries: ['Japan'], continents: [] }, JA)).toBe(true);
    expect(placePasses({ countries: [], continents: ['EU'] }, JA)).toBe(false);
    expect(placePasses({ countries: [], continents: ['EU'] }, null)).toBe(false);
  });

  it('keeps a station calling me with CQ only, but not my own or a call that only looks like mine', () => {
    const cq = F({ cqOnly: true });
    expect(passes(cq, 'M0AAA K1ABC FN42', () => W, 'M0AAA')).toBe(true);
    expect(passes(cq, '<M0AAA> K1ABC -10', () => W, 'M0AAA')).toBe(true);
    expect(passes(cq, 'M0AAAX K1ABC FN42', () => W, 'M0AAA')).toBe(false);
    expect(passes(cq, 'K1ABC M0AAA IO91', () => W, 'M0AAA')).toBe(false);
    expect(passes(cq, 'M0AAA K1ABC FN42', () => W, '')).toBe(false);
    // the other filters still hold
    expect(passes(F({ cqOnly: true, countries: ['Japan'] }), 'M0AAA K1ABC FN42', () => W, 'M0AAA')).toBe(false);
  });

  it('narrows the countries by continent, and drops chosen ones outside', () => {
    const of = (n: string) => ({ England: ['EU'], Japan: ['AS'], 'United States': ['NA'] })[n] ?? [];
    expect(countriesIn([G, JA, W], [], of)).toEqual([G, JA, W]);
    expect(countriesIn([G, JA, W], ['EU', 'NA'], of)).toEqual([G, W]);
    const f = withContinents(F({ countries: ['England', 'Japan'] }), ['EU'], of);
    expect(f).toEqual(F({ countries: ['England'], continents: ['EU'] }));
    // continents cleared: the countries kept
    expect(withContinents(f, [], of).countries).toEqual(['England']);
  });

  it('keeps a call to me on the waterfalls whatever the filters', () => {
    const d = (message: string, freq: number): FtDecode => ({ id: freq, periodMs: 0, mode: 'ft8', snr: 0, dt: 0, freq, dialHz: 0, message, lowConfidence: false, ap: 0 });
    const calls = callsOf(1, [d('CQ K1ABC FN42', 500), d('MM3NDH G4XYZ IO91', 600), d('G4XYZ DL1ABC -10', 700)], 'MM3NDH', 0, Infinity);
    expect(callsPassing(calls, NONE)).toBe(calls);
    expect(callsPassing(calls, F({ cqOnly: true })).map((c) => c.call)).toEqual(['G4XYZ', 'K1ABC']);
    expect(callsPassing(calls, F({ text: 'DL1' })).map((c) => c.call)).toEqual(['DL1ABC', 'G4XYZ']);
  });

  it('keeps each receiver\'s, and tells when one changes', () => {
    let told = 0;
    const off = onFilter(() => told++);
    setFilter(3, F({ cqOnly: true }));
    expect(filterOf(3).cqOnly).toBe(true);
    expect(filterOf(4)).toBe(NONE);
    setFilter(3, NONE);
    expect(filterOf(3)).toBe(NONE);
    expect(told).toBe(2);
    off();
  });
});
