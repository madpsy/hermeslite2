import { describe, expect, it } from 'vitest';
import * as RS from './runstats';

const T = 1_800_000_000_000;
const MIN = 60_000;

describe("a run's record", () => {
  it('says each thing once in a row, the newest kept', () => {
    const r = RS.newRun(T);
    RS.said(r, 'a', T);
    RS.said(r, 'a', T + 1);
    RS.said(r, '', T + 2);
    RS.said(r, 'b', T + 3);
    expect(r.events.map((e) => e.text)).toEqual(['a', 'b']);
    for (let i = 0; i < RS.EVENTS + 10; i++) RS.said(r, `x${i}`, T + i);
    expect(r.events.length).toBe(RS.EVENTS);
    expect(r.events.at(-1)!.text).toBe(`x${RS.EVENTS + 9}`);
  });
  it('rate: over the run (10 min at least), then the last hour', () => {
    const r = RS.newRun(T);
    expect(RS.rate(r, T)).toBe(0);
    r.qsos.push({ call: 'A1A', ms: T + MIN, band: '20m', news: [], hunted: false });
    expect(RS.rate(r, T + 2 * MIN)).toBeCloseTo(6);
    expect(RS.rate(r, T + 30 * MIN)).toBeCloseTo(2);
    expect(RS.rate(r, T + 90 * MIN)).toBe(0);
  });
  it('new ones counted, and the share of hunted stations worked', () => {
    const r = RS.newRun(T);
    expect(RS.huntRate(r)).toBeNull();
    r.hunts = 4;
    r.qsos.push({ call: 'A1A', ms: T, band: '20m', news: ['cont', 'dxcc', 'grid'], hunted: true }, { call: 'B1B', ms: T, band: '20m', news: ['grid'], hunted: false });
    expect(RS.newCounts(r)).toEqual({ cont: 1, dxcc: 1, grid: 2 });
    expect(RS.huntRate(r)).toBe(0.25);
  });
});
