// Each contest's points and multipliers as its sponsor's rules say, their own worked examples among them, with the
// app's own country table.

import { describe, expect, it } from 'vitest';
import text from '../../public/cty/cty.dat?raw';
import * as C from './contest';
import * as cty from './cty';
import * as LF from './logfields';
import * as MH from './maidenhead';

const table = cty.parse(text);
const look = (call: string) => cty.find(table, call);
const T = Date.UTC(2026, 10, 28, 0, 0);

let id = 0;
const q = (call: string, exch = '', band = '20m', mode = 'CW', more: Partial<C.Contact> = {}): C.Contact => ({ id: ++id, call, band, mode, at: T + id * 60_000, exch, grid: '', ...more });
const me = (call: string, sent = '', grid = '') => C.meOf(call, grid, sent, look);
const run = (contest: string, mine: C.Me, qs: C.Contact[]) => C.score(C.rulesOf(contest)!, mine, qs, look);
/** Points of one QSO, or why it has none (in brackets) or isn't sure ("?"). */
const pts = (contest: string, mine: C.Me, c: C.Contact) => {
  const s = run(contest, mine, [c]);
  return s.none.length ? `(${s.none[0]!.why})` : s.unsure.length ? `${s.points}? ${s.unsure[0]!.why}` : s.points;
};
const mults = (contest: string, mine: C.Me, c: C.Contact) => [...run(contest, mine, [c]).had];

const M = me('M0XYZ', '14', 'IO91');
const K = me('K1XYZ', 'MA', 'FN42');

it('every contest’s rules: an id each, a source at its sponsor’s, HF bands', () => {
  const ids = C.RULES.flatMap((r) => r.ids);
  expect(new Set(ids).size).toBe(ids.length);
  for (const r of C.RULES) expect(r.source).toMatch(/^https:\/\/(www\.cqww|www\.cqwpx|www\.cqwpxrtty|www\.cqwwrtty|www\.cq160|contests\.arrl|ww-digi|www\.rsgbcc)\./);
  // any other: no score, not a guess
  for (const x of ['', 'JIDX-CW', 'ARRL-FD', 'NAQP-CW', 'CQ-WW', 'constructor']) expect(C.rulesOf(x)).toBeNull();
  expect(C.rulesOf(' cq-ww-cw ')?.name).toBe('CQ World Wide DX, CW');
});

describe('CQ WW', () => {
  it('points by where they are', () => {
    expect(pts('CQ-WW-CW', M, q('K1ABC', '599 05'))).toBe(3);
    expect(pts('CQ-WW-CW', M, q('DL1ABC', '599 14'))).toBe(1);
    expect(pts('CQ-WW-CW', M, q('G4ABC', '14'))).toBe(0);
    // within North America 2
    expect(pts('CQ-WW-CW', K, q('VE3ABC', '4'))).toBe(2);
    expect(pts('CQ-WW-CW', K, q('KP4AA', '8'))).toBe(2);
    expect(pts('CQ-WW-CW', K, q('K2ABC', '5'))).toBe(0);
    expect(pts('CQ-WW-CW', me('PY2XYZ'), q('LU1ABC', '13'))).toBe(1);
  });
  it('the same country: no points, its zone and country all the same', () => {
    const s = run('CQ-WW-CW', K, [q('DL1ABC', '14'), q('W6ABC', '3')]);
    expect([s.points, s.mults, s.total]).toEqual([3, 4, 12]);
  });
  it('zones and countries once a band; the WAE list and IG9/IH9 apart', () => {
    const s = run('CQ-WW-CW', K, [q('DL1ABC', '14'), q('DL2ABC', '14'), q('DL1ABC', '14', '40m'), q('IK0ABC', '15'), q('IT9ABC', '15'), q('IG9ABC', '33'), q('GM4ABC', '14'), q('GM4ABC/P', '14')]);
    // 20 m: DL, I, IT9, IG9, GM and 14, 15, 33; 40 m: DL and 14
    expect([s.qsos, s.points, s.mults, s.total]).toEqual([8, 24, 10, 240]);
    expect(s.lines).toEqual([
      { name: '40m', qsos: 1, points: 3, mults: { zone: 1, cty: 1 } },
      { name: '20m', qsos: 7, points: 21, mults: { zone: 3, cty: 5 } },
    ]);
  });
  it('the sponsor’s example: 1000 QSO points, 30 zones and 70 countries: 100,000', () => {
    // from England: 68 countries off the continent, and Japan's stations to 333 QSOs at 3 points; Germany at 1
    const calls: string[] = [];
    for (const e of table.entities) {
      const call = `${e.prefix.replace('/', '')}1ZZ`;
      if (e.continent !== 'EU' && look(call)?.name === e.name && e.name !== 'Japan' && calls.length < 68) calls.push(call);
    }
    const qs = calls.map((c, i) => q(c, String((i % 30) + 1)));
    for (let i = 0; qs.length < 333; i++) qs.push(q(`JA${i % 10}${String.fromCharCode(65 + Math.floor(i / 10))}XX`, '25'));
    qs.push(q('DL1ABC', '14'));
    const s = run('CQ-WW-CW', M, qs);
    expect([s.unsure, s.dupes]).toEqual([[], 0]);
    expect(s.lines[0]!.mults).toEqual({ zone: 30, cty: 70 });
    expect([s.points, s.mults, s.total]).toEqual([1000, 100, 100_000]);
  });
  it('an exchange missing or misread: what’s certain counted, and said', () => {
    expect(pts('CQ-WW-CW', M, q('K1ABC'))).toBe('3? its zone');
    expect(pts('CQ-WW-CW', M, q('K1ABC', '599'))).toBe('3? its zone');
    expect(pts('CQ-WW-CW', M, q('K1ABC', '41'))).toBe('3? its zone');
    expect(mults('CQ-WW-CW', M, q('K1ABC'))).toEqual(['20m|cty|United States']);
    expect(pts('CQ-WW-CW', M, q('QQ1ABC', '14'))).toBe('0? its country isn’t known');
    // at sea: a zone only
    expect(mults('CQ-WW-CW', M, q('K1ABC/MM', '8'))).toEqual(['20m|zone|8']);
  });
  it('another band or mode isn’t the contest’s; a dupe isn’t counted twice', () => {
    const s = run('CQ-WW-CW', M, [q('K1ABC', '5'), q('K1ABC', '5'), q('W2ABC', '5', '30m'), q('W2ABC', '5', '20m', 'SSB'), q('W2ABC', '5')]);
    expect([s.qsos, s.dupes, s.points, s.mults]).toEqual([2, 1, 6, 2]);
    expect(s.none.map((x) => x.why)).toEqual(['30m isn’t in this contest', 'SSB isn’t in this contest (CW)']);
    expect(pts('CQ-WW-SSB', M, q('K1ABC', '59 05', '20m', 'USB'))).toBe(3);
  });
  it('RTTY: 1, 2 and 3 points, and the states and provinces besides (Alaska and Hawaii countries only)', () => {
    const r = (call: string, x: string, band = '20m') => q(call, x, band, 'RTTY');
    expect([pts('CQ-WW-RTTY', M, r('K1ABC', '599 05 MA')), pts('CQ-WW-RTTY', M, r('DL1ABC', '14')), pts('CQ-WW-RTTY', M, r('G4ABC', '14'))]).toEqual([3, 2, 1]);
    expect(mults('CQ-WW-RTTY', M, r('K1ABC', '599 05 MA'))).toEqual(['20m|zone|5', '20m|cty|United States', '20m|qth|MA']);
    expect(mults('CQ-WW-RTTY', M, r('KL7ABC', '01 AK'))).toEqual(['20m|zone|1', '20m|cty|Alaska']);
    expect(mults('CQ-WW-RTTY', M, r('VO2ABC', '2 NL'))).toContain('20m|qth|LB');
    expect(mults('CQ-WW-RTTY', M, r('VO1ABC', '5 NL'))).toContain('20m|qth|NF');
    expect(pts('CQ-WW-RTTY', M, r('VE3ABC', '4'))).toBe('3? its province');
    expect(pts('CQ-WW-RTTY', M, r('K1ABC', '5', '160m'))).toBe('(160m isn’t in this contest)');
  });
});

describe('CQ WPX', () => {
  const at = (mine: C.Me, call: string, band: string) => pts('CQ-WPX-CW', mine, q(call, '001', band));
  it('points by the band', () => {
    expect([at(M, 'K1ABC', '20m'), at(M, 'K1ABC', '40m')]).toEqual([3, 6]);
    expect([at(M, 'DL1ABC', '15m'), at(M, 'DL1ABC', '80m')]).toEqual([1, 2]);
    expect([at(K, 'VE3ABC', '10m'), at(K, 'VE3ABC', '160m')]).toEqual([2, 4]);
    expect([at(M, 'G4ABC', '20m'), at(M, 'G4ABC', '40m')]).toEqual([1, 1]);
    const r = (call: string, band: string) => pts('CQ-WPX-RTTY', M, q(call, '001', band, 'RTTY'));
    expect([r('K1ABC', '20m'), r('K1ABC', '40m'), r('DL1ABC', '20m'), r('DL1ABC', '40m'), r('G4ABC', '20m'), r('G4ABC', '40m')]).toEqual([3, 6, 2, 4, 1, 2]);
  });
  it('a prefix once, whatever the band', () => {
    const s = run('CQ-WPX-CW', M, [q('K1ABC', '1'), q('K1ABC', '2', '40m'), q('K1ZZZ', '3'), q('N8ABC', '4'), q('PA/N8BJQ', '5')]);
    expect([s.points, s.mults, s.total]).toEqual([16, 3, 48]);
    expect([...s.had].sort()).toEqual(['|pfx|K1', '|pfx|N8', '|pfx|PA0']);
    expect(pts('CQ-WPX-CW', M, q('N8BJQ/MM', '1'))).toMatch(/^0\? the rules don’t say/);
  });
});

it('CQ 160: 2, 5, 10; a maritime mobile 5 and no multiplier; states, provinces and countries once', () => {
  const c = (call: string, x: string) => q(call, x, '160m');
  expect([pts('CQ-160-CW', M, c('G4ABC', '14')), pts('CQ-160-CW', M, c('DL1ABC', '14')), pts('CQ-160-CW', M, c('K1ABC', 'MA')), pts('CQ-160-CW', M, c('K1ABC/MM', '8'))]).toEqual([2, 5, 10, 5]);
  expect([mults('CQ-160-CW', M, c('K1ABC', '599 MA')), mults('CQ-160-CW', M, c('VE8AB', 'VE8')), mults('CQ-160-CW', M, c('KH6AB', '31')), mults('CQ-160-CW', M, c('K1ABC/MM', '8'))]).toEqual([
    ['|qth|MA'],
    ['|qth|NT'],
    ['|cty|Hawaii'],
    [],
  ]);
  expect(pts('CQ-160-CW', M, c('K1ABC', '5'))).toBe('10? its state');
});

describe('ARRL DX', () => {
  it('W/VE work DX, for countries; DX work W/VE, for states and provinces; 3 points', () => {
    expect(mults('ARRL-DX-CW', K, q('DL1ABC', '599 100'))).toEqual(['20m|cty|Fed. Rep. of Germany']);
    // (by the ARRL's list, not the WAE's)
    expect(mults('ARRL-DX-CW', K, q('IT9ABC', '100'))).toEqual(['20m|cty|Italy']);
    expect(pts('ARRL-DX-CW', K, q('KH6AB', 'KW'))).toBe(3);
    expect(pts('ARRL-DX-CW', K, q('VE3ABC', 'ON'))).toBe('(W/VE stations work DX only)');
    expect(mults('ARRL-DX-CW', M, q('N2IC', '599 NM'))).toEqual(['20m|qth|NM']);
    expect(mults('ARRL-DX-CW', M, q('VO2AB', 'LB'))).toEqual(['20m|qth|LB']);
    expect(pts('ARRL-DX-CW', M, q('DL1ABC', '100'))).toBe('(DX stations work W/VE only)');
    expect(pts('ARRL-DX-CW', M, q('KL7AB', 'AK'))).toBe('(DX stations work W/VE only)');
    expect(pts('ARRL-DX-CW', me('KH6XYZ'), q('K1ABC', 'MA'))).toBe(3);
    expect([pts('ARRL-DX-CW', K, q('K1ABC/MM', '')), mults('ARRL-DX-CW', K, q('K1ABC/MM', ''))]).toEqual([3, []]);
  });
  it('once a band', () => {
    const s = run('ARRL-DX-SSB', M, [q('K1ABC', 'MA', '20m', 'SSB'), q('W1ABC', 'MA', '20m', 'SSB'), q('K1ABC', 'MA', '15m', 'SSB')]);
    expect([s.points, s.mults, s.total]).toEqual([9, 2, 18]);
  });
});

describe('ARRL 10 metres', () => {
  const ph = (call: string, x: string) => q(call, x, '10m', 'SSB');
  const cw = (call: string, x: string) => q(call, x, '10m', 'CW');
  it('the sponsor’s example: 1305 phone, 930 CW; 83 and 57 multipliers: 886,200', () => {
    const states = 'AL AZ AR CA CO CT DE FL GA ID IL IN IA KS KY LA ME MD MA MI MN MS MO MT NE NV NH NJ NM NY NC ND OH OK OR PA RI SC SD TN TX UT VT VA WA WV WI WY'.split(' '); // 48, and Hawaii: 49
    const prov = 'NB NS QC ON MB SK AB BC NT NF'.split(' ');
    const dx = ['DL', 'F', 'G', 'EA', 'I', 'PA', 'ON', 'OK', 'SM', 'LA', 'OH', 'SP', 'HA', 'YO', 'LZ', 'PY', 'LU', 'CE', 'JA', 'ZL'];
    const work = (mode: 'SSB' | 'CW', total: number, st: string[], pr: string[], xe: string[], ctys: string[], mm: boolean) => {
      const qs = [...st.map((s, i) => q(`K${i % 10}A${String.fromCharCode(65 + Math.floor(i / 10))}`, s, '10m', mode)), ...pr.map((s, i) => q(`VE${i}AA`, s, '10m', mode)), ...xe.map((s, i) => q(`XE1A${'ABC'[i]}`, s, '10m', mode)), ...ctys.map((p) => q(`${p}1AAA`, '12', '10m', mode))];
      if (mode === 'SSB') qs.push(q('KH6AA', 'HI', '10m', mode));
      if (mm) qs.push(q('W1AW/MM', '2', '10m', mode));
      for (let i = 0; qs.length < total; i++) qs.push(q(`W${i % 10}${String.fromCharCode(65 + (Math.floor(i / 10) % 26))}${String.fromCharCode(65 + (Math.floor(i / 260) % 26))}Z`, 'MA', '10m', mode));
      return qs;
    };
    const s = run('ARRL-10', me('KA1RWY'), [...work('SSB', 1305, states, prov, ['JAL', 'CMX', 'SON'], dx, true), ...work('CW', 930, states.slice(0, 30), prov.slice(0, 8), ['JAL'], dx.slice(0, 18), false)]);
    expect([s.dupes, s.unsure, s.none]).toEqual([0, [], []]);
    expect(s.lines).toEqual([
      { name: 'Phone', qsos: 1305, points: 2610, mults: { qth: 59, xe: 3, cty: 20, itu: 1 } },
      { name: 'CW', qsos: 930, points: 3720, mults: { qth: 38, xe: 1, cty: 18 } },
    ]);
    expect([s.points, s.mults, s.total]).toEqual([6330, 140, 886_200]);
  });
  it('on both modes, not twice on one; no digital modes', () => {
    const s = run('ARRL-10', M, [ph('K1ABC', 'MA'), cw('K1ABC', 'MA'), cw('K1ABC', 'MA'), q('K1ABC', 'MA', '10m', 'FT8'), ph('KL7AB', ''), cw('XE1ABC', '')]);
    expect([s.qsos, s.dupes, s.points, s.mults]).toEqual([4, 1, 12, 3]);
    expect([s.none.length, s.unsure.map((x) => `${x.call} ${x.why}`)]).toEqual([1, ['XE1ABC its state']]);
  });
});

it('ARRL 160: 2 with W/VE, 5 with DX; the possessions are sections; DX work W/VE only', () => {
  const c = (call: string, x = '') => q(call, x, '160m');
  expect([pts('ARRL-160', K, c('W1BB', 'EMA')), pts('ARRL-160', K, c('ON4UN')), pts('ARRL-160', K, c('KH6AB', 'PAC'))]).toEqual([2, 5, 2]);
  expect([mults('ARRL-160', K, c('KH6AB')), mults('ARRL-160', K, c('KP4AB')), mults('ARRL-160', K, c('ON4UN')), mults('ARRL-160', K, c('VY1AB', 'NT'))]).toEqual([['|sect|PAC'], ['|sect|PR'], ['|cty|Belgium'], ['|sect|TER']]);
  expect([pts('ARRL-160', M, c('W1BB', 'EMA')), pts('ARRL-160', M, c('KP4AB')), pts('ARRL-160', M, c('DL1ABC'))]).toEqual([5, 5, '(DX stations work W/VE only)']);
  expect(pts('ARRL-160', K, c('W1BB', 'MASS'))).toBe('2? its section');
});

it('ARRL RTTY Roundup: a point each; each state, province and country once in all; Alaska and Hawaii countries', () => {
  const r = (call: string, x: string, band = '20m') => q(call, x, band, 'RTTY');
  const s = run('ARRL-RTTY', M, [r('K9CT', '599 IL'), r('K9CT', 'IL', '40m'), r('JH3HHT', '599 428'), r('KH6AB', '12'), r('VE3ABC', 'ON'), r('KL7AB', 'AK')]);
  expect([s.points, s.mults, s.total]).toEqual([6, 5, 30]);
  expect([...s.had].sort()).toEqual(['|cty|Alaska', '|cty|Hawaii', '|cty|Japan', '|qth|IL', '|qth|ON']);
  expect(pts('ARRL-RTTY', M, q('K9CT', 'IL', '20m', 'FT8'))).toMatch(/^\(FT8/);
});

it('ARRL Sweepstakes: 2 points, once in all, sections; only US and Canadian stations', () => {
  const s = run('ARRL-SS-CW', K, [q('W9JJ', '123 A 79 CT'), q('W9JJ', '200 A 79 CT', '40m'), q('W1AW', '43 M W1AW 31 CT'), q('KP2AA', '5 B 99 VI')]);
  expect([s.qsos, s.dupes, s.points, s.mults, s.total]).toEqual([3, 1, 6, 2, 12]);
  expect(pts('ARRL-SS-CW', K, q('DL1ABC', '1'))).toMatch(/^\(only US and Canadian/);
  expect(pts('ARRL-SS-CW', M, q('W1AW', '1 A 31 CT'))).toMatch(/^\(only US and Canadian/);
});

it('IARU HF: 1, 3 and 5; HQ stations and officials', () => {
  const G = me('M0XYZ', '27');
  const c = (call: string, x: string, mode = 'CW', band = '20m') => pts('IARU-HF', G, q(call, x, band, mode));
  // my zone; my zone on another continent (by the zone sent); my continent; another continent and zone; HQ; official
  expect([c('F5ABC', '599 27'), c('CN8AB', '27'), c('DL1ABC', '28'), c('W1AW', '8'), c('DA0HQ', '599 DARC'), c('G3ABC', 'R1')]).toEqual([1, 1, 3, 5, 1, 1]);
  expect(c('W1ABC', '59', 'SSB')).toBe(5); // (a zone 59 sent alone)
  const s = run('IARU-HF', G, [q('DL1ABC', '28'), q('DL1ABC', '28', '20m', 'SSB'), q('DL2ABC', '28', '40m'), q('DA0HQ', 'DARC'), q('F5ABC', '')]);
  // each band's zones and societies, not each mode's
  expect([s.points, s.mults, s.unsure.length]).toEqual([10, 3, 1]);
});

it('RSGB AFS: a point a QSO, no multipliers; datamodes: a station once on PSK63 and once on RTTY a band', () => {
  const s = run('RSGB-AFS-DATA', M, [
    q('G4ABC', '001', '80m', 'RTTY'), q('G4ABC', '002', '80m', 'PSK63'), q('G4ABC', '003', '40m', 'RTTY'), // three
    q('G4ABC', '004', '80m', 'RTTY'), // a dupe
    q('G4XYZ', '005', '80m', 'PSK31'), q('G4XYZ', '006', '20m', 'RTTY'), q('G4XYZ', '007', '80m', 'CW'), // not in it
    q('DL1ABC', '', '40m', 'PSK63'), // (none sent: it counts)
  ]);
  expect([s.qsos, s.dupes, s.points, s.mults, s.total, s.none.length, s.unsure.length]).toEqual([4, 1, 4, 0, 4, 3, 0]);
  const cw = run('RSGB-AFS-CW', M, [q('G4ABC', '1', '80m', 'CW'), q('G4ABC', '2', '40m', 'CW'), q('G4ABC', '3', '40m', 'CW'), q('G4ABC', '4', '80m', 'SSB')]);
  expect([cw.total, cw.dupes, cw.none.length]).toEqual([2, 1, 1]);
  expect(run('RSGB-AFS-SSB', M, [q('G4ABC', '1', '80m', 'LSB')]).total).toBe(1);
  expect(C.rulesOf('RSGB-AFS-DATA')!.sends(M).exch).toBe('#');
});

describe('the digital ones, by distance', () => {
  it('WW Digi: a point and one more each 3000 km (the sponsor’s 5541 km: 2); fields once a band', () => {
    const d = (grid: string, band = '20m', mode = 'FT8') => q(`K${++id % 10}AB${String.fromCharCode(65 + (id % 26))}`, '', band, mode, { grid });
    // the example: IO91 to IJ13 is 5,541 km; further, FN42 5,241, JO31 under 3,000, PM95 over 9,000
    expect(MH.path('IO91', 'IJ13')!.km).toBeCloseTo(5541, -1);
    expect(pts('WW-DIGI', M, d('IJ13'))).toBe(2);
    expect([pts('WW-DIGI', M, d('FN42')), pts('WW-DIGI', M, d('JO31')), pts('WW-DIGI', M, d('PM95'))]).toEqual([2, 1, 4]);
    const s = run('WW-DIGI', M, [d('FN42'), d('FN31', '20m', 'FT4'), d('FN42', '40m'), d('JO31')]);
    expect([s.points, s.mults, s.total]).toEqual([7, 3, 21]);
    expect(pts('WW-DIGI', M, d(''))).toBe('0? its locator');
    expect(pts('WW-DIGI', me('M0XYZ'), d('FN42'))).toBe('0? your own locator');
    // as an exchange, without its field
    expect(pts('WW-DIGI', M, q('K1ABC', '599 FN42', '20m', 'FT8'))).toBe(2);
  });
  it('ARRL Digital: a point and one each 500 km, rounded up, one at least; no multipliers', () => {
    const d = (grid: string) => pts('ARRL-DIGI', M, q('DL1ABC', '', '6m', 'FT8', { grid }));
    // the sponsor's example, 1,565 km (IO91 to IM87): 1 + 4; its own square 1 + 1
    expect(MH.path('IO91', 'IM87')!.km).toBeCloseTo(1565, -1);
    expect(d('IM87')).toBe(5);
    expect(d('IO91')).toBe(2);
    const s = run('ARRL-DIGI', M, [q('DL1ABC', '', '20m', 'FT8', { grid: 'IO91' }), q('DL2ABC', '', '20m', 'JS8', { grid: 'IO91' }), q('DL3ABC', '', '20m', 'RTTY', { grid: 'IO91' })]);
    expect([s.points, s.mults, s.total, s.none.length]).toEqual([4, 0, 4, 1]);
  });
});

it('a logbook kept for every year’s: this year’s only', () => {
  const was = q('K1ABC', '5', '20m', 'CW', { at: T - 364 * 86_400_000 });
  const s = run('CQ-WW-CW', M, [q('K1ABC', '5'), was]);
  expect([s.qsos, s.dupes, s.points, s.since !== null]).toEqual([1, 0, 3, true]);
  expect(run('CQ-WW-CW', M, [])).toMatchObject({ qsos: 0, total: 0, since: null });
});

describe('what one more would be', () => {
  const s = run('CQ-WW-CW', M, [q('K1ABC', '5'), q('DL1ABC', '14')]);
  const v = (call: string, exch = '', expected = '', band = '20m', mode = 'CW') => {
    const r = C.verdict(s, { call, band, mode, exch, grid: '' }, look, expected);
    return r && ('mults' in r ? `${r.kind} ${r.points} [${r.mults.map((m) => m.text + (m.guess ? '?' : ''))}]${r.missing ? ` ? ${r.missing}` : ''}` : r.kind === 'none' ? r.why : r.kind);
  };
  it('a dupe, a multiplier, a plain QSO, nothing', () => {
    expect(v('K1ABC')).toBe('dupe');
    expect(v('k1abc', '', '', '40m')).toBe('mult 3 [United States] ? its zone');
    expect(v('JA1ABC', '25')).toBe('mult 3 [zone 25,Japan]');
    expect(v('W6ABC')).toBe('qso 3 [] ? its zone');
    expect(v('W6ABC', '3')).toBe('mult 3 [zone 3]');
    expect(v('W6ABC', '', '3')).toBe('mult 3 [zone 3?]');
    expect(v('JA1ABC', '', '25')).toBe('mult 3 [zone 25?,Japan]');
    // what came is what counts, not what was expected
    expect(v('W6ABC', '5', '3')).toBe('qso 3 []');
    expect(v('W6ABC', '', '', '30m')).toBe('30m isn’t in this contest');
    expect(v('', '')).toBeNull();
    expect(v('QQ1A')).toBeNull();
  });
  it('one worked without credit, or in another run of the contest, is no dupe of this one’s', () => {
    const t = run('ARRL-DX-CW', M, [q('DL1ABC', '100')]);
    expect(C.verdict(t, { call: 'DL1ABC', band: '40m', mode: 'CW', exch: '', grid: '' }, look)).toEqual({ kind: 'none', why: 'DX stations work W/VE only' });
  });
});

it('the exchange a new logbook sends', () => {
  const x = (id: string, mine: C.Me) => C.rulesOf(id)!.sends(mine);
  expect([x('CQ-WW-CW', M).exch, x('CQ-WPX-SSB', M).exch, x('IARU-HF', M).exch, x('WW-DIGI', M).exch, x('ARRL-RTTY', M).exch]).toEqual(['14', '#', '27', 'IO91', '#']);
  expect([x('ARRL-DX-CW', K), x('ARRL-DX-CW', M).hint, x('CQ-WW-RTTY', K).hint]).toEqual([{ exch: '', hint: 'your state, as MA' }, 'your power in watts, as 100', 'your CQ zone and state, as 05 MA']);
  for (const r of C.RULES) for (const m of [M, K, me('KH6AB'), me('XE1AB'), me('')]) expect(typeof r.sends(m).exch).toBe('string');
});

it('from the index, a logbook’s alone', () => {
  const idx: LF.Index = { version: 1, id: [1, 2], book: [7, 8], call: ['K1ABC', 'W1AW'], at: [T, T], band: ['20m', '20m'], mode: ['CW', 'CW'], grid: ['', ''], exch: ['05', '08'] };
  expect(C.contactsOf(idx, 7)).toEqual([{ id: 1, call: 'K1ABC', band: '20m', mode: 'CW', at: T, exch: '05', grid: '' }]);
  const { exch: _, ...old } = idx;
  expect(C.contactsOf(old, 8)[0]!.exch).toBe('');
});

it('the rate over 10 and 60 minutes', () => {
  const now = T + 3_600_000;
  const at = [now - 59 * 60_000, now - 9 * 60_000, now - 60_000, now + 5_000];
  expect([C.rate(at, now, 10), C.rate(at, now, 60), C.rate([], now, 10)]).toEqual([12, 3, 0]);
});

it('a log of 10,000 QSOs in well under a second', () => {
  const qs = Array.from({ length: 10_000 }, (_, i) => q(`K${i % 10}${String.fromCharCode(65 + (Math.floor(i / 10) % 26))}${String.fromCharCode(65 + (Math.floor(i / 260) % 26))}${String.fromCharCode(65 + Math.floor(i / 6760))}`, '05'));
  const t = performance.now();
  expect(run('CQ-WW-CW', M, qs).qsos).toBe(10_000);
  expect(performance.now() - t).toBeLessThan(1000);
});
