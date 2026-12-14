import { beforeEach, describe, expect, it } from 'vitest';
import * as S from './swr';

const pt = (hz: number, swr: number | null): S.Point => ({ hz, fwdW: 0.057, revW: 0.002, swr, fwdRaw: 282.25, revRaw: 21, zeroRaw: 2.5 });
/** A band of points `step` apart, the ends just inside its edges. */
const band = (swr: (number | null)[], o: Partial<S.Band> = {}): S.Band => {
  const [lo, hi] = [7_000_000, 7_200_000];
  return {
    band: '40m',
    lo,
    hi,
    parts: [[lo, hi]],
    points: swr.map((v, i) => pt(lo + 500 + (i * (hi - lo - 1000)) / (swr.length - 1), v)),
    planned: swr.length,
    done: true,
    note: '',
    ...o,
  };
};

describe('what a band’s chart says', () => {
  it('its lowest and highest, and where', () => {
    const b = band([2.5, 1.6, 1.2, 1.9, 3.4]);
    const e = S.extremes(b.points)!;
    expect([e.low.swr, e.low.hz, e.high.swr, e.high.hz]).toEqual([1.2, 7_100_000, 3.4, 7_199_500]);
    expect(S.extremes([pt(7e6, null)])).toBeNull();
  });

  it('where it’s usable: the crossings between points, and to the band’s edges', () => {
    // all of it
    expect(S.usable(band([1.5, 1.2, 1.5]), 3)).toEqual([[7_000_000, 7_200_000]]);
    // in the middle: 4 → 2 crosses 3 half way, and back
    const mid = S.usable(band([4, 2, 2, 4]), 3);
    expect(mid).toHaveLength(1);
    const step = 199_000 / 3;
    expect(mid[0]![0]).toBeCloseTo(7_000_500 + step / 2, 3);
    expect(mid[0]![1]).toBeCloseTo(7_199_500 - step / 2, 3);
    // two ranges (a wire antenna's two dips), the second to the edge
    const two = S.usable(band([4, 2, 4, 5, 4, 2]), 3);
    expect(two).toHaveLength(2);
    expect(two[1]![1]).toBe(7_200_000);
    // exactly at the limit counts; none does
    expect(S.width(S.usable(band([3, 3, 3]), 3))).toBe(200_000);
    expect(S.usable(band([4, 5, 4]), 3)).toEqual([]);
    expect(S.usable(band([4, 5, 4]), 5)).toHaveLength(1);
  });

  it('nothing is said of where nothing was measured', () => {
    // a missing reading splits the line and the range
    const b = band([1.5, 1.5, null, 1.5, 1.5]);
    expect(S.runs(b).map((r) => r.length)).toEqual([2, 2]);
    const u = S.usable(b, 3);
    expect(u).toHaveLength(2);
    expect(u[0]![1]).toBe(b.points[1]!.hz);
    // a sweep stopped half way: usable to the last point, not the edge
    const half = band([1.5, 1.5, 1.5, 1.5, 1.5], { done: false });
    half.points = half.points.slice(0, 3);
    expect(S.usable(half, 3)).toEqual([[7_000_000, half.points[2]!.hz]]);
    expect(S.verdict(half, 3).text).toContain('so far');
    // parts of a band with a stretch between where transmitting isn't allowed
    const parts = band([1.5, 1.5, 1.5, 1.5], { parts: [[7_000_000, 7_080_000], [7_120_000, 7_200_000]] });
    expect(S.runs(parts)).toHaveLength(2);
    expect(S.width(S.usable(parts, 3))).toBeLessThan(160_001);
  });

  it('many small ranges are cut short', () => {
    const v = Array.from({ length: 11 }, (_, i): [number, number] => [5_258_500 + i * 10_000, 5_264_000 + i * 10_000]);
    expect(S.rangesText(v.slice(0, 2))).toEqual(['5.2585–5.2640 MHz (5.5 kHz)', '5.2685–5.2740 MHz (5.5 kHz)']);
    expect(S.rangesText(v)).toHaveLength(4);
    expect(S.rangesText(v)[3]).toBe('and 8 more, to 5.3640 MHz');
  });

  it('said in a line', () => {
    expect(S.verdict(band([1.5, 1.2, 1.5]), 3)).toEqual({ text: 'The whole band is usable at 3:1', tone: 'ok' });
    expect(S.verdict(band([4, 2, 2, 4]), 3).tone).toBe('part');
    expect(S.verdict(band([4, 5, 4]), 2.5)).toEqual({ text: 'None of it usable at 2.5:1', tone: 'no' });
    expect(S.verdict(band([2000, 2000, 900]), 3).text).toContain('nothing connected');
    expect(S.verdict(band([null, null]), 3).tone).toBe('');
    expect(S.hint(band([1.2, 1.5, 2, 2.5, 3]))).toContain('below the band');
    expect(S.hint(band([3, 2.5, 2, 1.5, 1.2]))).toContain('above the band');
    expect(S.hint(band([2, 1.5, 1.2, 1.5, 2]))).toBe('');
    expect(S.hint(band([1.0, 1.02, 1.03, 1.04, 1.05]))).toBe('');
  });

  it('an open reads infinite; the scale stops at 20', () => {
    expect([1, 1.314, 12.34, 47, 2000, null].map(S.swrText)).toEqual(['1.00', '1.31', '12.3', '47', '∞', '—']);
    expect(S.scaleTop([band([1.2, 1.4])], 3)).toBe(5);
    expect(S.scaleTop([band([1.2, 1.4])], 1.5)).toBe(2);
    expect(S.scaleTop([band([1.2, 7])], 3)).toBe(10);
    expect(S.scaleTop([band([1.2, 2000])], 3)).toBe(S.TOP);
    expect(S.returnLoss(2)).toBeCloseTo(9.54, 2);
    expect(S.returnLoss(2000)).toBeLessThan(0.01);
    expect(S.returnLoss(1)).toBe(60);
  });

  it('every reading in the file', () => {
    const t = S.csv([band([1.314, 2000, null])], { at: 0, radio: 'Shack, HL2', antenna: 'Doublet', name: '' }).split('\n');
    expect(t).toHaveLength(4);
    expect(t[1]).toBe('1970-01-01T00:00:00.000Z,"Shack, HL2",Doublet,,40m,7000500,0.057000,0.002000,1.314,17.35,282.3,21.0,2.5');
    expect(t[2]).toContain(',inf,0.01,');
    expect(t[3]).toContain(',0.002000,,,');
    for (const l of t.slice(2)) expect(l.replace(/"[^"]*"/g, '').split(',')).toHaveLength(t[0]!.split(',').length);
  });
});

describe('a sweep from the server', () => {
  const sent: { case: string; value: { id?: number } }[] = [];
  beforeEach(() => {
    sent.length = 0;
    S.attach((m) => sent.push(m as never));
    S.useSwr.setState({ phase: 'idle', bands: [], asked: [] });
  });
  const state = (id: number, st: string, bandName: string, points: number, o: object = {}) =>
    S.receivedState({ id, state: st, band: bandName, reason: '', saved: 0n, update: { band: bandName, loHz: 7e6, hiHz: 7.2e6, planned: 2, done: false, note: '', parts: [7e6, 7.2e6], points: Array.from({ length: points }, (_, i) => ({ freqHz: 7e6 + i, fwdW: 0.05, revW: 0, swr: i ? undefined : 1.2, fwdRaw: 1, revRaw: 2, zeroRaw: 3 })) }, ...o } as never);

  it('fills each band in turn, and ends with its id among the ones kept', () => {
    S.start(['40m', '20m'], 31);
    const id = sent[0]!.value.id!;
    expect(sent[0]).toEqual({ case: 'sweepStart', value: { id, bands: ['40m', '20m'], points: 31 } });
    S.start(['10m'], 31); // (one at a time)
    expect(sent).toHaveLength(1);
    state(id, 'listening', '40m', 0);
    state(id, 'measuring', '40m', 2);
    state(id + 7, 'measuring', '17m', 2); // (another's)
    expect(S.useSwr.getState().bands.map((b) => [b.band, b.points.map((p) => p.swr)])).toEqual([['40m', [1.2, null]]]);
    state(id, 'listening', '20m', 0);
    // (40 m is over, all of it measured)
    expect(S.useSwr.getState().bands.map((b) => b.done)).toEqual([true, false]);
    state(id, 'done', '20m', 2, { saved: 12n });
    expect(S.useSwr.getState()).toMatchObject({ phase: 'done', saved: 12 });
  });

  it('a connection that goes ends it', () => {
    S.start(['40m'], 31);
    S.attach(null);
    expect(S.useSwr.getState()).toMatchObject({ connected: false, phase: 'stopped' });
  });
});
