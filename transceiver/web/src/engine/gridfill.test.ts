import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const asked: string[] = [];
let account: { user: string; passwordSet: boolean } | null = { user: 'me', passwordSet: true };
vi.mock('./qrz', () => ({
  useQrz: { getState: () => ({ account }) },
  signedIn: (a: typeof account) => !!a?.user && !!a?.passwordSet,
  loadAccount: async () => {},
  record: async (call: string) => {
    asked.push(call);
    return call === 'K1ABC' ? { record: { grid: 'FN42aa' }, at_ms: 0 } : call === 'NOGRID' ? { record: {}, at_ms: 0 } : null;
  },
}));

describe('locators from QRZ', () => {
  beforeEach(async () => {
    vi.useFakeTimers();
    asked.length = 0;
    account = { user: 'me', passwordSet: true };
    (await import('./gridfill')).reset();
    (await import('./grids')).clear();
  });
  afterEach(() => vi.useRealTimers());

  it('those without one looked up one at a time, each once; what is found placed as if heard', async () => {
    const F = await import('./gridfill');
    const G = await import('./grids');
    G.learn('G4XYZ', 'IO91');
    F.want(['K1ABC', 'G4XYZ', 'NOGRID', '<K1ABC>']);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(asked.sort()).toEqual(['K1ABC', 'NOGRID']);
    expect(G.gridOf('K1ABC')).toBe('FN42AA');
    F.want(['K1ABC', 'NOGRID']);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(asked.length).toBe(2);
  });

  it('a lookup every 1.5 s at most, and no more than 300 an hour (the newest 50 wanted kept)', async () => {
    const F = await import('./gridfill');
    F.want(['A1A', 'B1B', 'C1C']);
    await vi.advanceTimersByTimeAsync(10);
    expect(asked.length).toBe(1);
    await vi.advanceTimersByTimeAsync(F.GAP_MS);
    expect(asked.length).toBe(2);
    // (20 new calls each 30 s, as a busy band gives: the hour's limit reached)
    for (let k = 0; k < 20; k++) {
      F.want(Array.from({ length: 20 }, (_, i) => `X${k}X${i}`));
      await vi.advanceTimersByTimeAsync(30_000);
    }
    await vi.advanceTimersByTimeAsync(600_000);
    expect(asked.length).toBe(F.PER_HOUR);
  });

  it('none without a QRZ account', async () => {
    account = null;
    const F = await import('./gridfill');
    F.want(['K1ABC']);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(asked).toEqual([]);
  });
});
