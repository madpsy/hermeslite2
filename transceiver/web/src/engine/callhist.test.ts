import { describe, expect, it } from 'vitest';
import text from '../../public/cty/cty.dat?raw';
import * as H from './callhist';
import * as cty from './cty';

const table = cty.parse(text);
const at = (call: string) => cty.find(table, call);
const of = (contest: string, call: string, r: H.Rec) => H.expected(contest, r, at(call));

describe('a file read', () => {
  it('in N1MM’s own order, its placeholders for nothing left out', () => {
    const h = H.parse('# CQWW\r\nN9RV,,,,06,,-1,1900-01-01,,,,,,Log update edit fields\r\nk1abc,Bob,FN42,,,ma,71,1955-02-03,x1,m,KW,5,8,hello,\r\n\r\n');
    expect([...h.calls]).toEqual([
      ['N9RV', { sect: '06', usertext: 'Log update edit fields' }],
      ['K1ABC', { name: 'Bob', loc1: 'FN42', state: 'ma', ck: '71', birthdate: '1955-02-03', exch1: 'x1', misc: 'm', power: 'KW', cqzone: '5', ituzone: '8', usertext: 'hello' }],
    ]);
    expect(h.skipped).toBe(0);
  });
  it('in the order it says, columns it doesn’t know left out; semicolons; no line end', () => {
    const h = H.parse('\uFEFF!!Order!!, Call, Name, Check, SECT\n!!MapStateToSect!!\nK1ABC, Bob, 71, EMA\nW1AW;Hiram;;CT');
    expect([...h.calls]).toEqual([
      ['K1ABC', { name: 'Bob', sect: 'EMA' }],
      ['W1AW', { name: 'Hiram', sect: 'CT' }],
    ]);
  });
  it('lines that hold no call are counted; the last of a call given twice stands; nothing in, nothing out', () => {
    const h = H.parse('Call,Name\nBob,K1ABC\nK1ABC,Bob\nK1ABC,Rob\n<html>\n,,,\n123,x\n');
    expect([h.skipped, h.calls.size, h.calls.get('K1ABC')]).toEqual([5, 1, { name: 'Rob' }]);
    expect(H.parse('').calls.size).toBe(0);
    expect(H.parse('\u0000\u0001PK\u0003\u0004').calls.size).toBe(0);
  });
  it('100,000 calls in a moment', () => {
    const big = Array.from({ length: 100_000 }, (_, i) => `K${i % 10}${(i + 46656).toString(36)},Bob,,,05,,-1`).join('\n');
    const t = performance.now();
    expect(H.parse(big).calls.size).toBe(100_000);
    expect(performance.now() - t).toBeLessThan(3000);
  });
});

it('a call’s record, portable or not', () => {
  const h = H.parse('K1ABC,Bob\nDL/W1AW,Hi');
  expect([H.find(h, 'k1abc')?.name, H.find(h, 'K1ABC/P')?.name, H.find(h, 'DL/W1AW')?.name, H.find(h, 'W1AW')]).toEqual(['Bob', 'Bob', 'Hi', null]);
});

describe('what’s expected, by the contest', () => {
  it('zones, wherever the file has them', () => {
    expect([of('CQ-WW-CW', 'N9RV', { sect: '06' }), of('CQ-WW-SSB', 'K1ABC', { cqzone: '5', sect: 'EMA' }), of('CQ-WW-CW', 'K1ABC', { exch1: '05' }), of('CQ-WW-CW', 'K1ABC', { sect: 'EMA' }), of('CQ-WW-CW', 'K1ABC', { cqzone: '55' })]).toEqual(['06', '5', '05', '', '']);
    expect([of('CQ-WW-RTTY', 'K1ABC', { cqzone: '5', state: 'ma' }), of('CQ-WW-RTTY', 'DL1ABC', { cqzone: '14', state: 'NW' })]).toEqual(['5 MA', '14']);
    expect([of('IARU-HF', 'K1ABC', { ituzone: '8' }), of('IARU-HF', 'DA0HQ', { exch1: 'darc' }), of('IARU-HF', 'VK2AB', { exch1: '59' })]).toEqual(['8', 'DARC', '59']);
  });
  it('states, sections, power', () => {
    expect([of('ARRL-DX-CW', 'K1ABC', { state: 'MA' }), of('ARRL-DX-CW', 'DL1ABC', { power: 'kw' }), of('CQ-160-CW', 'VE3ABC', { exch1: 'ON' }), of('CQ-160-CW', 'DL1ABC', { cqzone: '14' })]).toEqual(['MA', 'KW', 'ON', '14']);
    expect([of('ARRL-RTTY', 'K9CT', { state: 'IL' }), of('ARRL-RTTY', 'DL1ABC', { state: 'NW' }), of('ARRL-10', 'XE1AB', { state: 'JAL' }), of('ARRL-10', 'DL1ABC', { exch1: '100' })]).toEqual(['IL', '', 'JAL', '']);
    expect([of('ARRL-SS-CW', 'W9JJ', { ck: '79', sect: 'CT' }), of('ARRL-SS-CW', 'W9JJ', { sect: 'CT' }), of('ARRL-160', 'W1BB', { sect: 'EMA' })]).toEqual(['79 CT', 'CT', 'EMA']);
  });
  it('a locator for the digital ones; never a serial number; any other contest: what the file has', () => {
    expect([of('WW-DIGI', 'K1ABC', { loc1: 'fn42aa' }), of('ARRL-DIGI', 'K1ABC', { loc1: 'x' }), H.byGrid('ww-digi'), H.byGrid('CQ-WW-CW')]).toEqual(['FN42', '', true, false]);
    expect(of('CQ-WPX-CW', 'K1ABC', { exch1: '1234', state: 'MA' })).toBe('');
    expect([of('RSGB-IOTA', 'M0XYZ', { exch1: 'eu005' }), of('', 'K1ABC', {}), of('NAQP-CW', 'K1ABC', { state: 'MA', name: 'Bob' })]).toEqual(['EU005', '', 'BOB MA']);
  });
});
