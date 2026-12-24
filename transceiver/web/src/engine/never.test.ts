import { beforeEach, describe, expect, it } from 'vitest';
import * as N from './never';

const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage = {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
};
beforeEach(() => {
  mem.clear();
  N.useNever.setState({ list: [] });
});

describe('the never-answer list', () => {
  it('reads calls and prefixes', () => {
    expect([' k1abc ', 'K1ABC/P', 'PJ4/K1ABC', '<K1ABC>', 'UA9', 'UA9*', 'k1*', 'VP8/', 'R', '9A', '3D2', 'TM100', '2E0AAA', 'E77', 'YB'].map(N.entryOf)).toEqual([
      'K1ABC', 'K1ABC', 'K1ABC', 'K1ABC', 'UA9*', 'UA9*', 'K1*', 'VP8/*', 'R*', '9A*', '3D2*', 'TM100*', '2E0AAA', 'E77*', 'YB*',
    ]);
    // (nothing that would match every station, nor junk)
    expect(['', '*', '**', '/', 'K1 ABC', 'É1ABC', 'A'.repeat(20)].map(N.entryOf)).toEqual(['', '', '', '', '', '', '']);
    expect(N.entriesOf('k1abc, UA9;  UA9*\nK1ABC/P ???')).toEqual({ ok: ['K1ABC', 'UA9*'], bad: ['???'] });
  });

  it('matches a call however it signs, a prefix as it is sent', () => {
    expect(N.add('K1ABC UA9 PJ4/')).toEqual([]);
    for (const c of ['K1ABC', 'k1abc', 'K1ABC/P', 'VP9/K1ABC', '<K1ABC>', 'UA9XYZ', 'UA9XYZ/M', 'PJ4/G3XYZ']) expect(N.isNever(c), c).toBe(true);
    // (a longer call, another's prefix, a UA9 operating from elsewhere)
    for (const c of ['K1ABCD', 'K1AB', 'UA3XYZ', 'TA1/UA9XYZ', 'G3XYZ', '', '<...>']) expect(N.isNever(c), c).toBe(false);
  });

  it('is kept, once each, and comes off only when taken off', () => {
    expect(N.load()).toEqual([]);
    N.add('K1ABC UA9', 1000);
    N.add('K1ABC', 2000);
    expect(N.useNever.getState().list).toEqual([{ p: 'K1ABC', at: 1000 }, { p: 'UA9*', at: 1000 }]);
    expect(N.load()).toEqual(N.useNever.getState().list);
    N.remove(['UA9*']);
    expect(N.isNever('UA9AA')).toBe(false);
    expect(N.load()).toEqual([{ p: 'K1ABC', at: 1000 }]);
    N.save([{ p: 'DL*', at: 5 }]);
    expect(N.load()).toEqual([{ p: 'DL*', at: 5 }]);
  });

  it('reads past anything unreadable', () => {
    for (const j of ['nonsense', '{}', 'null', '"K1ABC"']) {
      mem.set('hl2trx.ftNever', j);
      expect(N.load(), j).toEqual([]);
    }
    mem.set('hl2trx.ftNever', '[null, 3, {"p": "*"}, {"p": "K1ABC"}, {"p": "K1ABC", "at": 4}]');
    expect(N.load()).toEqual([{ p: 'K1ABC', at: 0 }]);
  });
});
