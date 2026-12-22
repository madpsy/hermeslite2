import { describe, expect, it } from 'vitest';
import { cleanDwell, DWELL_DEFAULT_S, nextStation, scanOrder, stepDue, stopReason, stopText, TUNE_GRACE_MS, type Now } from './voicescanstep';

const st = (id: number, hz: number) => ({ id, hz });
// (40 m and 20 m, listed out of order)
const LIST = scanOrder([st(4, 14_250_000), st(1, 7_090_000), st(3, 14_200_000), st(2, 7_150_000)]);
const now = (p: Partial<Now> = {}): Now => ({ stations: 4, selected: 0, rx: 0, keyed: false, locked: false, dialHz: 7_090_000, setHz: 7_090_000, sinceSetMs: 500, ...p });

describe('voice scan order', () => {
  it('is by frequency all through (the bands low to high, then within each)', () => {
    expect(LIST.map((s) => s.id)).toEqual([1, 2, 3, 4]);
  });
});

describe('the next station', () => {
  it('is the first when the scan starts', () => {
    expect(nextStation(LIST, null)).toEqual(st(1, 7_090_000));
  });
  it('is the one after the current, across bands', () => {
    expect(nextStation(LIST, st(1, 7_090_000))?.id).toBe(2);
    expect(nextStation(LIST, st(2, 7_150_000))?.id).toBe(3);
  });
  it('is the first again after the last', () => {
    expect(nextStation(LIST, st(4, 14_250_000))?.id).toBe(1);
  });
  it('follows the current by its id, though its dial moved', () => {
    expect(nextStation(LIST, st(2, 7_151_000))?.id).toBe(3);
  });
  it('is the next one up in frequency when the current has gone', () => {
    expect(nextStation(LIST, st(9, 7_120_000))?.id).toBe(2);
    expect(nextStation(LIST, st(9, 14_210_000))?.id).toBe(4);
  });
  it('is the first again when the current has gone from above the last', () => {
    expect(nextStation(LIST, st(9, 14_300_000))?.id).toBe(1);
  });
  it('takes stations heard since', () => {
    const more = scanOrder([...LIST, st(5, 7_100_000)]);
    expect(nextStation(more, st(1, 7_090_000))?.id).toBe(5);
  });
  it('is none when nothing is listed', () => {
    expect(nextStation([], null)).toBeNull();
    expect(nextStation([], st(1, 7_090_000))).toBeNull();
  });
});

describe('the scan stops', () => {
  it('not while all is as it set it', () => {
    expect(stopReason(now())).toBeNull();
  });
  it('when nothing is listed', () => {
    expect(stopReason(now({ stations: 0 }))).toBe('empty');
  });
  it('when no receiver is selected, or another is', () => {
    expect(stopReason(now({ selected: null }))).toBe('no-rx');
    expect(stopReason(now({ selected: 1 }))).toBe('other-rx');
  });
  it('when the radio transmits, before anything else', () => {
    expect(stopReason(now({ keyed: true }))).toBe('tx');
    expect(stopReason(now({ keyed: true, stations: 0, selected: null, dialHz: 1 }))).toBe('tx');
  });
  it('when the receiver is locked', () => {
    expect(stopReason(now({ locked: true }))).toBe('locked');
  });
  it('when the receiver is tuned somewhere the scan did not put it', () => {
    expect(stopReason(now({ dialHz: 7_095_000, sinceSetMs: TUNE_GRACE_MS }))).toBe('tuned');
    expect(stopReason(now({ dialHz: 7_095_000, sinceSetMs: 6000, stations: 0 }))).toBe('tuned');
  });
  it('not for its own tune still on its way back (the dial read the one before)', () => {
    expect(stopReason(now({ dialHz: 7_050_000, sinceSetMs: TUNE_GRACE_MS - 1 }))).toBeNull();
  });
  it('not for a hertz of rounding', () => {
    expect(stopReason(now({ dialHz: 7_090_001, sinceSetMs: 9000 }))).toBeNull();
  });
  it('says why', () => {
    expect(stopText('tx')).toBe('transmitting');
    expect(stopText('tuned')).toBe('tuned elsewhere');
  });
});

describe('the dwell', () => {
  it('is due once over', () => {
    expect(stepDue(7999, 8)).toBe(false);
    expect(stepDue(8000, 8)).toBe(true);
  });
  it('is kept in range, whole seconds, 8 s when unset or not a number', () => {
    expect(cleanDwell(null)).toBe(DWELL_DEFAULT_S);
    expect(cleanDwell('')).toBe(8);
    expect(cleanDwell('x')).toBe(8);
    expect(cleanDwell(2)).toBe(5);
    expect(cleanDwell(99)).toBe(30);
    expect(cleanDwell('12.4')).toBe(12);
  });
});
