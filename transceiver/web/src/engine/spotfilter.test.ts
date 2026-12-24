import { describe, expect, it } from 'vitest';
import { anyChosen, choose, cleanFilter, FILTER_DEFAULTS, filterText, filtering, hides, passes, spotterCall, toggled, type Facts, type SpotFilter } from './spotfilter';
import type { Spot } from './spots';

const spot = (p: Partial<Spot> = {}): Spot => ({ source: 'cluster', call: 'DL1ABC', hz: 14_025_000, mode: 'CW', comment: '', spotter: 'G4XYZ', timeMs: 0, expiresMs: 1, argb: 0, ...p });
const CONT: Record<string, string> = { DL1ABC: 'EU', G4XYZ: 'EU', JA1ABC: 'AS', K1ABC: 'NA' };
const k: Facts = {
  cont: (c) => CONT[c] ?? null,
  band: (hz) => (hz > 14e6 && hz < 14.35e6 ? '20m' : hz > 7e6 && hz < 7.3e6 ? '40m' : ''),
  group: (s) => (s.mode === 'CW' ? 'CW' : s.mode === 'FT8' ? 'DATA' : 'PHONE'),
  worked: (s, mode) => s.call === 'DL1ABC' && (!mode || s.mode === 'CW'),
  countryDone: (s) => (s.call === 'JA1ABC' ? false : s.call === 'DL1ABC' ? true : null),
};
const f = (p: Partial<SpotFilter>): SpotFilter => ({ ...FILTER_DEFAULTS, on: true, ...p });

describe('which spots are shown', () => {
  it.each([
    ['nothing chosen', {}, {}, true],
    ['its band', { bands: ['20m'] }, {}, true],
    ['another band', { bands: ['40m'] }, {}, false],
    ['off any band', { bands: ['20m'] }, { hz: 15e6 }, false],
    ['its mode', { modes: ['CW', 'DATA'] }, {}, true],
    ['another mode', { modes: ['PHONE'] }, {}, false],
    ['its continent', { conts: ['EU'] }, {}, true],
    ['another continent', { conts: ['AS'] }, {}, false],
    ['a continent not known', { conts: ['AS'] }, { call: 'ZZ9' }, false],
    ['spotted from there', { de: ['EU'] }, {}, true],
    ['spotted by a skimmer there', { de: ['EU'] }, { spotter: 'G4XYZ-#' }, true],
    ['spotted from elsewhere', { de: ['EU'] }, { spotter: 'K1ABC-2-#' }, false],
    ['naming no spotter', { de: ['EU'] }, { spotter: '' }, true],
    ['worked on the band', { worked: 'band' }, { mode: 'FT8' }, false],
    ['worked, not in the mode', { worked: 'mode' }, { mode: 'FT8' }, true],
    ['worked in the mode', { worked: 'mode' }, {}, false],
    ['needed', { needed: true }, { call: 'JA1ABC' }, true],
    ['not needed', { needed: true }, {}, false],
    ['its country not known', { needed: true }, { call: 'ZZ9' }, false],
    ['one rule of two against it', { bands: ['20m'], modes: ['PHONE'] }, {}, false],
    ['a broadcaster, whatever is chosen', { bands: ['40m'], needed: true }, { source: 'eibi' }, true],
    ['a voice heard, whatever is chosen', { bands: ['40m'] }, { source: 'voice' }, true],
  ] as [string, Partial<SpotFilter>, Partial<Spot>, boolean][])('%s', (_, p, s, want) => {
    expect(passes(spot(s), f(p), k)).toBe(want);
    // (put by: every spot)
    expect(passes(spot(s), { ...f(p), on: false }, k)).toBe(true);
  });

  it('counts by rule, on its own', () => {
    const both = f({ bands: ['40m'], modes: ['PHONE'] });
    expect([hides('bands', spot(), both, k), hides('modes', spot(), both, k), hides('conts', spot(), both, k)]).toEqual([true, true, false]);
  });
});

describe('choosing', () => {
  it('a choice turns filtering on, the last taken off turns it off', () => {
    const a = choose(FILTER_DEFAULTS, { modes: ['CW'] });
    expect(a).toMatchObject({ on: true, modes: ['CW'] });
    expect(filtering(a)).toBe(true);
    expect(choose(a, { modes: [] })).toEqual(FILTER_DEFAULTS);
  });
  it('one made after Show all starts afresh', () => {
    const put = { ...choose(FILTER_DEFAULTS, { modes: ['CW'], bands: ['20m'] }), on: false };
    expect(filtering(put)).toBe(false);
    expect(anyChosen(put)).toBe(true);
    expect(choose(put, { needed: true })).toEqual({ ...FILTER_DEFAULTS, on: true, needed: true });
  });
  it('one of a list, on and off', () => {
    expect(toggled(['a', 'b'], 'a')).toEqual(['b']);
    expect(toggled(['a'], 'b')).toEqual(['a', 'b']);
  });
  it('what’s kept is checked', () => {
    expect(cleanFilter(undefined)).toEqual(FILTER_DEFAULTS);
    expect(cleanFilter('x')).toEqual(FILTER_DEFAULTS);
    expect(cleanFilter({ on: 1, worked: 'all', needed: 1, conts: ['EU', 'XX', 5], de: 'EU', modes: ['CW', 'AM'], bands: ['20m', '20m', '11m'] })).toEqual({ on: true, worked: '', needed: true, conts: ['EU'], de: [], modes: ['CW'], bands: ['20m'] });
  });
  it('said in words', () => {
    expect(filterText(FILTER_DEFAULTS)).toBe('');
    expect(filterText(f({ needed: true, worked: 'mode', conts: ['EU', 'AS'], de: ['EU'], modes: ['PHONE'], bands: ['20m'] }))).toBe('only countries needed; no stations worked on the band in the mode; only in AS, EU; only spotted from EU; only Phone; only 20m'.replace('AS, EU', 'EU, AS'));
  });
  it('a spotter’s call without its skimmer or node suffix', () => {
    expect(['W1ABC-#', 'WE9V-2-#', 'g4xyz-2', 'F/G4XYZ', 'EA8/DL1ABC-#'].map(spotterCall)).toEqual(['W1ABC', 'WE9V', 'G4XYZ', 'F/G4XYZ', 'EA8/DL1ABC']);
  });
});
