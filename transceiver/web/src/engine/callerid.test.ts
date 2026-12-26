import { describe, expect, it } from 'vitest';
import { callerIn, callersIn, exchangeIn, runnerIn, uncut, type Known } from './callerid';

const LISTED = new Set(['K3LR', 'GM5WXA']);
const known: Known = { listed: (c) => LISTED.has(c), country: (c) => !/^Q/.test(c) };
const t = (text: string, sure?: string) => ({ text, sure: sure ?? '9'.repeat(text.length) });
const run = (s: string) => runnerIn(t(s), 'M0XYZ', known)?.call ?? null;
const ans = (s: string) => callerIn(t(s), 'M0XYZ', known)?.call ?? null;

describe('who runs a frequency', () => {
  it.each([
    ['CQ TEST G3ABC G3ABC CQ', 'G3ABC'],
    ['CQ CQ CQ de G3ABC G3ABC G3ABC pse k', 'G3ABC'],
    ['CQCQCQDE SO9PC', 'SO9PC'],
    ['CQ CQ D E KB2UZY', 'KB2UZY'],
    ['CQ AFS G3ABC G3ABC', 'G3ABC'],
    ['TEST G3ABC G3ABC TEST', 'G3ABC'],
    ['TU 3V8LL TEST', '3V8LL'],
    ['TU G3ABC CQ', 'G3ABC'],
    ['VA3HY VA3HY MKR', 'VA3HY'],
    ['QRZ? DE G3ABC', 'G3ABC'],
    ['CQ POTA DE G3ABC/P G3ABC/P K', 'G3ABC/P'],
    ['G3ABC G3ABC TEST', 'G3ABC'],
    ['TEST E RK7X', 'RK7X'],
  ])('%s', (s, c) => expect(run(s)).toBe(c));

  it.each([
    // a caller straight after the runner, in the same over: the runner's still
    ['TU 3V8LL TEST GM5WXA GM5WXA', '3V8LL'],
    ['CQ TEST K3LR SM0GJN', 'K3LR'],
    ['G4XYZ TU G3ABC TEST', 'G3ABC'],
  ])('%s: the runner’s, not its caller’s', (s, c) => expect(run(s)).toBe(c));

  // (as read on the air, several overs run together)
  it.each([
    ['K1ABC TEST DL1XYZ 5NN 14 TU K1ABC TEST', 'K1ABC'],
    ['CQ TEST R3GG R3GG TEST E UA3MIF UA3MIF 5NN TU R3GG TEST', 'R3GG'],
    ['CQ TEST R3GG R3GG TEST E UA3MIF UA3MIF 5NN', 'R3GG'],
    ['CQ TEST RK3P TEST E UA5R 5NN', 'RK3P'],
    ['CQ QRP CQ QRP DE G0DJA G0DJA G0DJA K EW1V DE EW1V K', 'G0DJA'],
    ['CQ DV DX E F5IN F5IN', 'F5IN'],
    ['CQ UA3MIF UA3MIF TEST', 'UA3MIF'],
    ['TQ DE TA6B CQ DE TA6B TA', 'TA6B'],
    ['CQ DE TA6B TA6B CQ CPTLX N TA6B TA6B K E T', 'TA6B'],
    ['TEST DE EA8AIH EA8AIH EA8AIH', 'EA8AIH'],
    ['CQCQ DE G4ABC', 'G4ABC'],
    ['TEST G4C G4CDN', 'G4CDN'],
    ['CQ MWC DL3KWF', 'DL3KWF'],
    ['TEST MWC RL3O', 'RL3O'],
    ['CQ SES PD00DOG', 'PD00DOG'],
    ['T5T DH0GHU TEST SM5DXR SM5DXR 5NN T17', null],
    ['TU 4DD CQ R7NA', null],
    ['TEST RL TA R2ZU', null],
  ])('%s', (s, c) => expect(run(s)).toBe(c));

  it.each(['GM5WXA GM5WXA', 'DJ6UX DE SM6CWK', 'CQ TEH E IV3KPO', 'TEST RJGG UA3MIF', '9A7W 9A7W TEST R 5NN', 'G4XYZ 599 012 012 G4XYZ', 'CQ TEST\nG4XYZ G4XYZ', 'CQ TEST M0XYZ M0XYZ'])('%s: no one’s CQ', (s) =>
    expect(run(s)).toBeNull(),
  );
});

describe('who answers our CQ', () => {
  it.each([
    ['GM5WXA GM5WXA', 'GM5WXA'],
    ['G4XYZ', 'G4XYZ'],
    ['DE G4XYZ G4XYZ K', 'G4XYZ'],
    ['M0XYZ de G4XYZ G4XYZ pse k', 'G4XYZ'],
    ['M0XYZ TU 599 001 001 G4XYZ', 'G4XYZ'],
  ])('%s', (s, c) => expect(ans(s)).toBe(c));
  it.each(['CQ TEST G4XYZ G4XYZ CQ', 'G4XYZ 599 012 012 G4XYZ', 'DJ6UX DE SM6CWK', 'TNX FER CALL G4XYZ', 'M0XYZ M0XYZ', 'RYRY 73'])('%s: no one', (s) => expect(ans(s)).toBeNull());

  it('noise beside a call sent twice', () => {
    expect(ans('G4XYZ G4XYZ XKJWQ')).toBe('G4XYZ');
    expect(ans('G4XYZ XKJWQ')).toBeNull();
    expect(callerIn(t('G4XYZ XKJWQ', '99999 22222'), 'M0XYZ', known)?.call).toBe('G4XYZ');
  });
  it('its first letters missed, then sent again whole', () => {
    expect(['2WLG N2WLG', 'R3Z NR3Z', 'GQMM N1MM', 'EFQW YC3FQW'].map((x) => ans(x))).toEqual(['N2WLG', 'NR3Z', 'N1MM', 'YC3FQW']);
    expect(runnerIn(t('TEST G4ST'), 'M0XYZ', known)?.call).toBe('G4ST');
    expect(callersIn(t('G4ABC DL4ABC'), 'M0XYZ', known).map((f) => f.call)).toEqual(['G4ABC', 'DL4ABC']);
  });
  it('several, run together', () => {
    expect(callersIn(t('G4XYZ G4XYZ DL1ABC K'), 'M0XYZ', known).map((f) => f.call)).toEqual(['G4XYZ', 'DL1ABC']);
    expect(callersIn(t('DJ6UX DE SM6CWK'), 'M0XYZ', known)).toEqual([]);
    expect(callersIn(t(''), 'M0XYZ', known)).toEqual([]);
  });
  it('of two readings: the listed one, else the surer', () => {
    expect(ans('GM5WXA GM5WXS')).toBe('GM5WXA');
    expect(callerIn(t('G4XYZ G4XYS', '99999 99992'), 'M0XYZ', known)?.call).toBe('G4XYZ');
  });
  it('read badly once, or of no country: not to be filled in', () => {
    expect(callerIn(t('G4XYZ', '99929'), 'M0XYZ', known)).toMatchObject({ solid: false });
    expect(callerIn(t('G4XYZ G4XYZ', '99929 99929'), 'M0XYZ', known)).toMatchObject({ solid: true });
    expect(callerIn(t('QA4XY QA4XY'), 'M0XYZ', known)?.solid ?? false).toBe(false);
  });
});

describe('their exchange', () => {
  const ex = (s: string) => exchangeIn(t(s), 'M0XYZ', 'G4XYZ');
  it.each([
    ['M0XYZ 599 012 012 M0XYZ', '599', '012'],
    ['599 012 012', '599', '012'],
    ['M0XYZ TU 599 012 012 G4XYZ', '599', '012'],
    ['TOO PQW PQW', '599', '012'],
    ['R 5NN T12 T12', '599', '012'],
    ['5NN012', '599', '012'],
    ['TU 5NN A4', '599', '14'],
    ['599 TN TN', '599', 'TN'],
    ['599 001 MA 001 MA', '599', '001 MA'],
    ['599 012 012 XQPZ', '599', '012'],
    ['5NN 44N', '599', '449'],
    ['599 439 t', '599', '439'],
    ['1345 1345', '', '1345'],
    ['599 2A OH', '599', '2A OH'],
  ])('%s', (s, rst, exch) => expect(ex(s)).toMatchObject({ rst, exch }));
  it.each(['G3QQQ 599 013 013 G3QQQ', 'CQ TEST G4XYZ', 'M0XYZ DE SM6CWK 599 001', 'G4XYZ G4XYZ'])('%s: not theirs to us', (s) => expect(ex(s)).toBeNull());
  it('a chat’s report, name and QTH', () => {
    expect(ex('M0XYZ de G4XYZ\nTnx for the call. Ur RST 579 579. My name is Ann Ann, QTH Leeds. How copy?\nM0XYZ de G4XYZ k')).toMatchObject({ rst: '579', name: 'Ann', qth: 'Leeds' });
  });
  it('cut figures', () => expect(['TT1', '5NN', 'TTN', 'TN', 'A4', '2A', 'MA', '012'].map(uncut)).toEqual(['001', '599', '009', 'TN', '14', '2A', 'MA', '012']));
});
