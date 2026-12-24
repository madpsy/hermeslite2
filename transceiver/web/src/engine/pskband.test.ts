import { describe, expect, it } from 'vitest';
import type { FtDecode } from './decoders/ft';
import * as B from './pskband';

describe('who a PSK signal is', () => {
  it('a CQ, in any case, with what goes in one', () => {
    const cq = { call: 'M0ABC', cq: true, to: '' };
    expect(B.whoIs('CQ CQ CQ de M0ABC M0ABC M0ABC pse k\n')).toEqual(cq);
    expect(B.whoIs('cq cq dx cq dx de m0abc m0abc pse k ')).toEqual(cq);
    expect(B.whoIs('eo tt CQ CQ CQ de M0ABC M0ABC\nCQ CQ de M0ABC, M0ABC pse k\n')).toEqual(cq);
  });
  it('a QSO: who sends, and to whom', () => {
    expect(B.whoIs('K1ABC de M0ABC\nTnx for the call')).toEqual({ call: 'M0ABC', cq: false, to: 'K1ABC' });
    expect(B.whoIs('K1ABC K1ABC de M0ABC M0ABC k ')).toEqual({ call: 'M0ABC', cq: false, to: 'K1ABC' });
  });
  it('the last of them is who sends now', () => {
    expect(B.whoIs('CQ CQ de M0ABC M0ABC k\nM0ABC de K1ABC K1ABC k ')).toEqual({ call: 'K1ABC', cq: false, to: 'M0ABC' });
    expect(B.whoIs('K1ABC de M0ABC sk\nCQ CQ de M0ABC k ')).toEqual({ call: 'M0ABC', cq: true, to: '' });
  });
  it('never a call half read, nor what isn’t one', () => {
    expect(B.whoIs('CQ CQ de M0AB')).toBeNull();
    expect(B.whoIs('')).toBeNull();
    expect(B.whoIs('my rig is de luxe and CQ is what I called ')).toBeNull();
    expect(B.whoIs('de ')).toBeNull();
    expect(B.whoIs('M0ABC de M0ABC k ')).toEqual({ call: 'M0ABC', cq: false, to: '' });
  });
});

describe('a signal in one line', () => {
  it('its end, from a word’s start, the sureness kept in step', () => {
    expect(B.lastOf('one\n\n two', '123456789', 50)).toEqual({ text: 'one two', sure: '1234789' });
    const t = B.lastOf('alpha bravo charlie', '1111112222223333333', 9);
    expect(t).toEqual({ text: 'charlie', sure: '3333333' });
    expect(B.lastOf('abcdefghijkl', '999999999999', 5).text).toBe('hijkl');
    expect(B.lastOf('', '', 5)).toEqual({ text: '', sure: '' });
  });
  it('how clean it is, in words', () => {
    expect([-30, -24, -23, -18, -17, 0].map(B.imdSays)).toEqual(['clean', 'clean', 'fair', 'fair', 'distorted', 'distorted']);
  });
});

describe('the list’s rows', () => {
  const s = (id: number, hz: number) => ({ id, hz });
  it('as they are, by frequency, when nobody is pointing at them', () => {
    expect(B.rowsOf([s(1, 100), s(2, 200)], [s(3, 50), s(2, 200)], false)).toEqual([s(3, 50), s(2, 200)]);
  });
  it('none moves under the pointer', () => {
    const rows = B.rowsOf([s(1, 100), s(2, 200)], [s(3, 50), s(2, 201)], true);
    expect(rows).toEqual([{ ...s(1, 100), gone: true }, s(2, 201), s(3, 50)]);
    // (and again; one back is no longer gone)
    expect(B.rowsOf(rows, [s(1, 100), s(3, 50)], true)).toEqual([s(1, 100), { ...s(2, 201), gone: true }, s(3, 50)]);
  });
});

describe('the overs heard, for the QSO window', () => {
  it('a signal’s overs, each once, growing as it’s read', () => {
    const newest = new Map<number, FtDecode>();
    let d: readonly FtDecode[] = [];
    const take = (id: number, text: string, now: number) => (d = B.oversWith(d, { id, hz: 1000.4 + id, snrDb: 5, text }, 14.07e6, now, newest));
    take(1, 'CQ CQ de M0ABC M0A', 1000);
    expect(d.map((x) => x.message)).toEqual(['CQ M0ABC']);
    const one = d;
    // (nothing new said of it: the same list)
    expect(take(1, 'CQ CQ de M0ABC M0A', 1200)).toBe(one);
    take(1, 'CQ CQ de M0ABC M0ABC pse k\n', 2000);
    expect(d).toHaveLength(1);
    expect(d[0]).toMatchObject({ id: 0, periodMs: 1000, freq: 1001, dialHz: 14.07e6, rtty: true, shown: 'CQ CQ de M0ABC M0ABC pse k' });
    // another signal answers him; he comes back
    take(2, 'M0ABC de K1ABC K1ABC k\n', 9000);
    take(1, 'CQ CQ de M0ABC M0ABC pse k\nK1ABC de M0ABC ur 599 599\n', 15000);
    expect(d.map((x) => [x.message, x.id])).toEqual([['CQ M0ABC', 0], ['M0ABC K1ABC', 1], ['K1ABC M0ABC -10', 2]]);
    // his next over to him, much later: another
    take(1, 'K1ABC de M0ABC 73 sk\n', 200_000);
    expect(d.at(-1)).toMatchObject({ message: 'K1ABC M0ABC 73', id: 3 });
    // (what names no one: nothing)
    expect(take(3, 'the weather here is fine\n', 210_000)).toHaveLength(4);
  });
});
