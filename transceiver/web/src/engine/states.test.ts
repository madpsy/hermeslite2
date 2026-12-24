import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as LB from './logbook';
import * as LF from './logfields';
import * as Q from './qrz';
import * as S from './states';
import { GAP_MS, PER_HOUR } from './gridfill';

const log = (rows: [string, string][]) =>
  LB.useLog.setState({ lookup: LF.lookupOf({ ...LF.EMPTY_INDEX, id: rows.map((_, i) => i), book: rows.map(() => 1), call: rows.map((r) => r[0]), at: rows.map((_, i) => i), band: rows.map(() => '20m'), mode: rows.map(() => 'CW'), grid: rows.map(() => ''), state: rows.map((r) => r[1]) }) });
let asked: string[];
beforeEach(() => {
  vi.useFakeTimers();
  S.reset();
  log([]);
  asked = [];
  Q.useQrz.setState({ account: { user: 'X', passwordSet: true } as never });
  vi.spyOn(Q, 'record').mockImplementation(async (c) => (asked.push(c), c === 'K9NONE' ? null : ({ record: { state: c === 'K9ODD' ? 'Bavaria' : 'il' } } as never)));
});
afterEach(() => {
  Q.useQrz.setState({ account: null });
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('the logbook’s own, the latest; nobody asked about it', () => {
  log([['K1ABC', 'MA'], ['K1ABC', 'NH'], ['K1ABC', ''], ['K2ABC', 'Kent']]);
  expect([S.stateOf('K1ABC'), S.stateOf('K2ABC'), S.stateOf('W6XYZ')]).toEqual(['NH', '', '']);
  expect(asked).toEqual([]);
});

it('else QRZ’s, one at a time, said when found; one it has none for isn’t asked again', async () => {
  const found = vi.fn();
  const off = S.onFound(found);
  S.want(['K9AAA', 'K9NONE', 'K9ODD']);
  await vi.advanceTimersByTimeAsync(0);
  expect(asked).toEqual(['K9AAA']);
  await vi.advanceTimersByTimeAsync(GAP_MS * 3);
  expect(asked).toEqual(['K9AAA', 'K9NONE', 'K9ODD']);
  expect([S.stateOf('K9AAA'), S.stateOf('K9NONE'), S.stateOf('K9ODD'), found.mock.calls.length]).toEqual(['IL', '', '', 1]);
  S.want(['K9AAA', 'K9NONE', 'K9ODD']);
  await vi.advanceTimersByTimeAsync(GAP_MS * 3);
  expect(asked.length).toBe(3);
  off();
});

it('those wanted now, not those wanted before; no account, nobody asked; so many an hour', async () => {
  S.want(['K9AAA', 'K9BBB', 'K9CCC']);
  S.want(['K9DDD']);
  await vi.advanceTimersByTimeAsync(GAP_MS * 5);
  expect(asked).toEqual(['K9AAA', 'K9DDD']);
  Q.useQrz.setState({ account: null });
  S.want(['K9EEE']);
  await vi.advanceTimersByTimeAsync(GAP_MS * 2);
  expect(asked.length).toBe(2);
  Q.useQrz.setState({ account: { user: 'X', passwordSet: true } as never });
  for (let k = 0; k < PER_HOUR; k += 50) {
    S.want(Array.from({ length: 50 }, (_, i) => `K8${k + i}`));
    await vi.advanceTimersByTimeAsync(Math.min(GAP_MS * 51, 3_000_000));
  }
  expect(asked.length).toBeLessThanOrEqual(PER_HOUR + (GAP_MS * PER_HOUR >= 3_000_000 ? 60 : 0));
});
