import { describe, expect, it } from 'vitest';
import { Health, overTrouble, type Over, type Status } from './health';

const over = (p: Partial<Over> = {}): Over => ({ startMs: 1, freqHz: 14_074_000, band: '20m', mode: 'FT8', result: 'data sent', cut: false, faults: [], swrAvg: 0, swrMax: 0, peakW: 5, amp: '', ...p });
const status = (p: Partial<Status> = {}): Status => ({ faults: [], warning: '', atuBusy: false, atu: '', atuFailed: false, atuSwr: 0, ...p });

describe('an over cut short', () => {
  it('trips and faults: alarms; the time-out and a lost lease: warnings; asked for or the server stopping: none', () => {
    expect(overTrouble({ result: 'PTT released', cut: false })).toBeNull();
    expect(overTrouble({ result: 'server stopping', cut: true })).toBeNull();
    expect(overTrouble({ result: 'transmit time-out (600 s)', cut: true })).toEqual({ level: 'warn', what: 'the transmit time-out (600 s)' });
    expect(overTrouble({ result: 'connection lost (no PTT renewal)', cut: true })?.level).toBe('warn');
    expect(overTrouble({ result: 'temperature 61 °C', cut: true })).toEqual({ level: 'alarm', what: 'temperature 61 °C' });
    // (the gateware stopping it: ended, not cut, but trouble)
    expect(overTrouble({ result: 'radio: reflected power', cut: false })?.level).toBe('alarm');
  });
  it('said with the frequency, power and SWR, one per over', () => {
    const h = new Health();
    const n = h.over(over({ result: 'SWR too high at the lowest drive', cut: true, swrMax: 3.42, peakW: 4.2, startMs: 7 }), 0);
    expect(n).toEqual([{ level: 'alarm', title: 'TX stopped: SWR too high at the lowest drive', body: '14.074 MHz FT8 · 4.2 W, SWR 3.4', key: 'cut:7' }]);
    expect(h.over(over(), 0)).toEqual([]);
  });
  it('the clock', () => {
    const n = new Health().over(over({ result: 'radio: clock', cut: false }), 0);
    expect(n[0]).toMatchObject({ level: 'alarm', title: 'Reference clock lost: TX stopped', key: 'clock' });
  });
});

describe('SWR rising', () => {
  it('against the session at that frequency, once, again only much higher', () => {
    const h = new Health();
    expect(h.over(over({ swrAvg: 1.2 }), 0)).toEqual([]);
    expect(h.over(over({ swrAvg: 1.25, freqHz: 14_080_000 }), 1000)).toEqual([]);
    const n = h.over(over({ swrAvg: 1.9 }), 2000);
    expect(n).toHaveLength(1);
    expect(n[0]).toMatchObject({ level: 'warn', title: 'SWR rising on 20m: 1.2 → 1.9', key: 'swr:20m' });
    expect(h.over(over({ swrAvg: 2.0 }), 3000)).toEqual([]); // once
    expect(h.over(over({ swrAvg: 2.5 }), 4000)).toHaveLength(1);
  });
  it('not elsewhere on the band, not from too few, not small, not tuning, not with another amplifier', () => {
    const h = new Health();
    h.over(over({ swrAvg: 1.2 }), 0);
    expect(h.over(over({ swrAvg: 2.5 }), 1)).toEqual([]); // one earlier is too few
    h.over(over({ swrAvg: 1.2 }), 2);
    expect(h.over(over({ swrAvg: 2.5, freqHz: 14_300_000 }), 3)).toEqual([]); // elsewhere
    expect(h.over(over({ swrAvg: 1.5 }), 4)).toEqual([]); // small
    expect(h.over(over({ swrAvg: 3, mode: 'Tune' }), 5)).toEqual([]);
    expect(h.over(over({ swrAvg: 3, amp: 'ACOM 700S' }), 6)).toEqual([]);
    expect(h.over(over({ swrAvg: 1.2 }), 7 * 3600_000 + 7)).toEqual([]); // the earlier ones too old
  });
});

describe('the status', () => {
  it('the clock, once as it goes', () => {
    const h = new Health();
    expect(h.status(status(), 0)).toEqual([]);
    expect(h.status(status({ faults: ['clock'] }), 1)[0]).toMatchObject({ level: 'alarm', title: 'Reference clock lost', key: 'clock' });
    expect(h.status(status({ faults: ['clock'] }), 2)).toEqual([]);
  });
  it("the amplifier's faults and its link", () => {
    const h = new Health();
    const amp = { link: 'up', model: 'ACOM 700S', fault: '', faultDetail: '' };
    h.status(status({ amp }), 0);
    expect(h.status(status({ amp: { ...amp, fault: 'Reflected power', faultDetail: '120 W' } }), 1)).toEqual([{ level: 'alarm', title: 'Amplifier fault: Reflected power', body: 'ACOM 700S · 120 W', key: 'amp:Reflected power' }]);
    expect(h.status(status({ amp: { ...amp, link: 'no answer' } }), 10_000)).toEqual([]); // up only 10 s: starting
    h.status(status({ amp }), 20_000);
    expect(h.status(status({ amp: { ...amp, link: 'no answer' } }), 60_000)[0]).toMatchObject({ title: 'ACOM 700S stopped answering' });
  });
  it('PA temperature, once in 10 minutes', () => {
    const h = new Health();
    h.status(status(), 0);
    expect(h.status(status({ warning: 'PA temperature 52 °C' }), 1)[0]?.title).toBe('PA temperature 52 °C');
    h.status(status(), 2);
    expect(h.status(status({ warning: 'PA temperature 53 °C' }), 3)).toEqual([]);
    h.status(status(), 4);
    expect(h.status(status({ warning: 'PA temperature 53 °C' }), 11 * 60_000)).toHaveLength(1);
  });
  it('an ATU tune that found no match', () => {
    const h = new Health();
    h.status(status({ atuBusy: true }), 0);
    expect(h.status(status({ atu: 'no match after 6 s', atuFailed: true, atuSwr: 4.2 }), 1)).toEqual([{ level: 'warn', title: "The ATU didn't find a match", body: 'no match after 6 s · SWR 4.2', key: 'atu' }]);
    h.status(status({ atuBusy: true }), 2);
    expect(h.status(status({ atu: 'tuned: SWR 1.1', atuFailed: false }), 3)).toEqual([]);
  });
});
