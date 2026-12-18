import { describe, expect, it } from 'vitest';
import * as H from './heard';

class Mem {
  m = new Map<string, string>();
  getItem(k: string) {
    return this.m.get(k) ?? null;
  }
  setItem(k: string, v: string) {
    this.m.set(k, v);
  }
  removeItem(k: string) {
    this.m.delete(k);
  }
}

describe('the callsigns RADE heard', () => {
  it('one row per callsign, newest first, its overs counted, kept to the most', () => {
    let l: H.Heard[] = [];
    l = H.addHeard(l, { call: 'VK5KVA', at: 1, snr: 10, offset: 2, hz: 14_236_000, mode: 'RADEV1' });
    l = H.addHeard(l, { call: 'VK3TPM', at: 2, snr: 8, offset: -3, hz: 14_236_000, mode: 'RADEV1' });
    l = H.addHeard(l, { call: 'VK5KVA', at: 3, snr: 12, offset: 1, hz: 14_236_000, mode: 'RADEV1' });
    expect(l.map((h) => [h.call, h.overs, h.at])).toEqual([
      ['VK5KVA', 2, 3],
      ['VK3TPM', 1, 2],
    ]);
    for (let i = 0; i < H.HEARD_MAX + 10; i++) l = H.addHeard(l, { call: `M${i}AA`, at: 10 + i, snr: 0, offset: 0, hz: 0, mode: 'RADEV1' });
    expect(l.length).toBe(H.HEARD_MAX);
    expect(l[0]!.call).toBe(`M${H.HEARD_MAX + 9}AA`);
  });

  it('V2 reads a callsign again through an over: the row refreshed, the over counted once', () => {
    let l: H.Heard[] = [];
    l = H.addHeard(l, { call: 'K6AQ', at: 1, snr: 3, offset: 0, hz: 14_236_000, mode: 'RADEV2' }, true);
    expect(l[0]!.overs).toBe(1);
    l = H.addHeard(l, { call: 'K6AQ', at: 2, snr: 5, offset: 0, hz: 14_236_000, mode: 'RADEV2' }, true);
    expect([l[0]!.overs, l[0]!.at, l[0]!.snr]).toEqual([1, 2, 5]);
    l = H.addHeard(l, { call: 'K6AQ', at: 9, snr: 4, offset: 0, hz: 14_236_000, mode: 'RADEV2' });
    expect(l[0]!.overs).toBe(2);
  });

  it('kept and loaded as they were; nonsense dropped; an empty list leaves nothing kept', () => {
    const st = new Mem();
    expect(H.loadHeard(st)).toEqual([]);
    const l: H.Heard[] = [
      { call: 'K6AQ', at: 1_766_000_000_000, snr: 14, offset: 20.5, hz: 7_177_000, overs: 3, mode: 'RADEV1' },
      { call: 'VK3TPM', at: 1_765_000_000_000, snr: NaN, offset: NaN, hz: 0, overs: 1, mode: 'RADEV2' },
      { call: 'VE3/KG6AOV/MM', at: 1_764_000_000_000, snr: 3, offset: 1, hz: 14_236_000, overs: 2, mode: 'RADEV2' },
    ];
    H.saveHeard(st, l);
    expect(H.loadHeard(st)).toEqual(l);
    st.setItem('hl2trx.rade.heard', JSON.stringify([{ call: 'bad call!', at: 1 }, { call: 'G4ABC' }, 7, { call: 'G4ABC', at: 5, overs: -2 }]));
    // (a row from before V2, with no mode: V1's)
    expect(H.loadHeard(st)).toEqual([{ call: 'G4ABC', at: 5, snr: NaN, offset: NaN, hz: 0, overs: 1, mode: 'RADEV1' }]);
    st.setItem('hl2trx.rade.heard', '{not json');
    expect(H.loadHeard(st)).toEqual([]);
    H.saveHeard(st, []);
    expect(st.m.size).toBe(0);
  });
});
