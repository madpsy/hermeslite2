import { describe, expect, it } from 'vitest';
// @ts-expect-error (no Node types here; the tests run in it)
import { readFileSync } from 'node:fs';
import * as A from './awards';
import * as cty from './cty';
import * as S from './logstats';

cty.setTable(cty.parse(readFileSync('public/cty/cty.dat', 'utf8')));
let id = 0;
const row = (call: string, band: string, mode = 'FT8', more: Record<string, string> = {}, day = '20261201') => ({ id: ++id, fields: { CALL: call, QSO_DATE: day, TIME_ON: '1200', BAND: band, MODE: mode, ...more } });
const read = (r: ReturnType<typeof row>[]) => S.read(r, cty.lookup, 'IO86ha');
const of = (qs: S.Q[], a: string) => {
  const x = A.awards(qs).find((y) => y.id === a);
  return x ? [x.worked, x.confirmed, x.of] : null;
};

describe('what counts for each award', () => {
  it('DXCC Challenge: entities band by band, 60 m and satellites not; 5BDXCC its five bands', () => {
    const qs = read([row('DL1A', '20m'), row('DL2B', '20m'), row('DL1A', '40m', 'CW', { LOTW_QSL_RCVD: 'Y' }), row('DL1A', '60m'), row('DL1A', '6m'), row('F5A', '17m'), row('F5A', '2m'), row('F5A', '10m', 'FM', { PROP_MODE: 'SAT' })]);
    expect(of(qs, 'challenge')).toEqual([4, 1, 1000]);
    expect(of(qs, '5bdxcc')).toEqual([2, 1, 500]);
    expect(of(qs, 'dxcc')).toEqual([2, 1, 340]);
  });
  it('5BDXCC: no more than a hundred of a band count', () => {
    const names = [...new Set(cty.entities().map((e) => S.dxccOf(e.name)))];
    const base = read([row('DL1A', '20m', 'CW', { QSL_RCVD: 'Y' })])[0]!;
    const qs = names.slice(0, 130).map((dxcc) => ({ ...base, dxcc }));
    expect(of(qs, '5bdxcc')).toEqual([100, 100, 500]);
    expect(of(qs, 'challenge')).toEqual([130, 130, 1000]);
    // (and none more is asked for on it)
    const more = { ...base, confirmed: false, dxcc: names.at(-1)!, id: 999 };
    expect(A.whatNext([...qs, more], [more], '5bdxcc', () => 0)).toEqual([]);
    expect(A.whatNext([...qs, more], [more], 'dxcc', () => 0)).toHaveLength(1);
  });
  it('WAE: its own countries (Sicily, Shetland, European Turkey), Europe only; cty.dat has the 73 of it', () => {
    const qs = read([row('IT9AAA', '20m'), row('I2AAA', '20m'), row('IG9A', '20m'), row('TA1AA', '20m'), row('TA2AA', '20m'), row('K1ABC', '20m'), row('IT9AAA', '40m', 'CW', { QSL_RCVD: 'Y' })]);
    expect(of(qs, 'wae')).toEqual([3, 1, 73]);
    expect([A.waePoints(qs), A.waePoints(qs, true)]).toEqual([4, 1]);
    expect(cty.entities().filter((e) => e.continent === 'EU')).toHaveLength(73);
    // (a country's band points: five at most)
    expect(A.waePoints(read(['160m', '80m', '40m', '30m', '20m', '17m'].map((b) => row('DL1A', b))))).toBe(5);
  });
  it('WAS: DC is Maryland, Alaska and Hawaii in, what isn’t a state not', () => {
    const qs = read([row('K3A', '20m', 'CW', { STATE: 'DC' }), row('K3B', '20m', 'CW', { STATE: 'MD', LOTW_QSL_RCVD: 'Y' }), row('KH6A', '20m', 'CW', { STATE: 'HI' }), row('KP4A', '20m', 'CW', { STATE: 'PR' }), row('K1A', '20m', 'CW', { STATE: 'ZZ' }), row('G4A', '20m', 'CW', { STATE: 'MA' })]);
    expect(of(qs, 'was')).toEqual([2, 1, 50]);
    expect(of(read([row('G4A', '20m')]), 'was')).toBeNull();
  });
  it('Canadaward: the 13, by STATE or VE_PROV, their old letters too', () => {
    const qs = read([row('VE3A', '20m', 'CW', { STATE: 'ON' }), row('VE2A', '20m', 'CW', { VE_PROV: 'PQ' }), row('VO1A', '20m', 'CW', { STATE: 'NF' }), row('VE9A', '20m', 'CW', { STATE: 'XX' })]);
    expect(of(qs, 'canada')).toEqual([3, 0, 13]);
  });
  it('WAJA: a prefecture by STATE, or a city’s number; a card only', () => {
    const qs = read([row('JA1A', '20m', 'CW', { STATE: '10', LOTW_QSL_RCVD: 'Y' }), row('JA3A', '20m', 'CW', { CNTY: '2501', QSL_RCVD: 'Y' }), row('JD1BAA', '20m', 'CW', { STATE: '1' }), row('JA8A', '20m', 'CW', { STATE: '48' }), row('JA8B', '20m'), row('K1A', '20m', 'CW', { STATE: '10' })]);
    expect(of(qs, 'waja')).toEqual([3, 1, 47]);
    expect([A.PREFECTURES.length, A.PREFECTURES[9], A.PREFECTURES[24], A.PREFECTURES[46]]).toEqual([47, 'Tokyo', 'Osaka', 'Okinawa']);
  });
  it('ITU zones: on the five bands, a Club Log match counts there and nowhere else', () => {
    const qs = read([row('DL1A', '20m', 'CW', { APP_HL2TRX_CLUBLOG_MATCH: 'Y' }), row('K1A', '30m')]);
    expect(of(qs, 'ituz')).toEqual([1, 1, 70]);
    expect(of(qs, 'dxcc')).toEqual([2, 0, 340]);
  });
  it('VUCC: squares on its band, not through satellites; not shown without any', () => {
    const qs = read([row('DL1A', '6m', 'FT8', { GRIDSQUARE: 'JO31' }), row('DL1B', '6m', 'FT8', { GRIDSQUARE: 'JO31aa' }), row('DL1C', '2m', 'FT8', { GRIDSQUARE: 'JO32', PROP_MODE: 'SAT' })]);
    expect(of(qs, 'vucc-6m')).toEqual([1, 0, 100]);
    expect(of(qs, 'vucc-2m')).toBeNull();
  });
  it('what isn’t worked, where the list is known', () => {
    const qs = read([row('DL1A', '20m'), row('K1A', '20m')]);
    expect(A.notWorked('wac', qs)).toEqual(['Asia', 'Africa', 'South America', 'Oceania']);
    expect(A.notWorked('waz', qs)).toHaveLength(38);
    expect(A.notWorked('dxcc', qs)).toBeNull();
    expect(A.notWorked('waja', qs)?.[0]).toBe('Hokkaido');
  });
});

describe('what to have confirmed next', () => {
  it('only what would add something, once for each new thing: the QSO adding most, then the likeliest', () => {
    const rows = [
      row('DL1A', '20m', 'CW', { LOTW_QSL_RCVD: 'Y' }),
      row('DL2B', '20m'), // (nothing new: Germany on 20 m is confirmed; a prefix only)
      row('VK2A', '20m'), // Australia, Oceania, a zone...
      row('VK3B', '20m'),
      row('VK4C', '40m'),
    ];
    const qs = read(rows);
    const next = A.whatNext(qs, qs, 'dxcc', (q) => (q.call === 'VK3B' ? 3 : 0));
    expect(next.map((n) => [n.q.call, n.gains.map((g) => g.text)])).toEqual([['VK3B', ['DXCC: Australia']]]);
    const challenge = A.whatNext(qs, qs, 'challenge', () => 0);
    expect(challenge.flatMap((n) => n.gains.map((g) => g.text)).sort()).toEqual(['DXCC Challenge: Australia on 20m', 'DXCC Challenge: Australia on 40m']);
    const every = A.whatNext(qs, qs, null, () => 0);
    expect(every[0]!.gains.map((g) => g.award)).toContain('wac');
    // (each thing once in all of it)
    const said = every.flatMap((n) => n.gains.map((g) => g.text));
    expect(new Set(said).size).toBe(said.length);
    // (one shown, what's confirmed is still by the whole logbook)
    expect(A.whatNext(qs, qs.filter((q) => q.call === 'DL2B'), 'dxcc', () => 0)).toEqual([]);
  });
  it('100,000 QSOs in good time', () => {
    const calls = ['DL', 'K', 'VK', 'JA', 'G', 'F', 'I', 'SP', 'PY', 'ZS'];
    const rows = Array.from({ length: 100_000 }, (_, i) => row(`${calls[i % 10]}${i % 9}${String.fromCharCode(65 + (i % 26))}${String.fromCharCode(65 + (i % 23))}`, ['20m', '40m', '15m'][i % 3]!, 'FT8', { GRIDSQUARE: `${String.fromCharCode(65 + (i % 18))}O${i % 100}`.padEnd(4, '0') }));
    const qs = read(rows);
    const t = performance.now();
    A.whatNext(qs, qs, null, () => 0);
    A.awards(qs);
    const ms = performance.now() - t;
    console.log(`awards of 100,000 QSOs: ${ms.toFixed(0)} ms`);
    expect(ms).toBeLessThan(8000);
  }, 60_000);
});
