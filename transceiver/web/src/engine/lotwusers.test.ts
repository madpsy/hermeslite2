import { afterEach, describe, expect, it, vi } from 'vitest';
import * as LU from './lotwusers';

describe("LoTW's users", () => {
  afterEach(() => vi.unstubAllGlobals());
  const DAY = 86_400_000;
  const now = Date.UTC(2026, 11, 16, 12);

  it('how stale: a week, a month, a year (as the reference colours them)', () => {
    expect(LU.staleness(now - 7 * DAY, now)).toBe('fresh');
    expect(LU.staleness(now - 8 * DAY, now)).toBe('week');
    expect(LU.staleness(now - 31 * DAY, now)).toBe('month');
    expect(LU.staleness(now - 366 * DAY, now)).toBe('year');
  });

  it('days by UTC date, and the words', () => {
    expect(LU.daysSince(Date.UTC(2026, 11, 15, 23, 59), now)).toBe(1);
    expect(LU.daysSince(Date.UTC(2026, 11, 16, 0, 1), now)).toBe(0);
    expect(LU.title('k1abc', Date.UTC(2026, 11, 13, 1), now)).toBe('K1ABC: LoTW user. Last upload was 3 days ago (2026-12-13)');
  });

  it('calls asked together, each once; a call not a user known as such', async () => {
    const asked: string[][] = [];
    vi.stubGlobal('fetch', async (_u: string, init: RequestInit) => {
      const { calls } = JSON.parse(String(init.body)) as { calls: string[] };
      asked.push(calls);
      return new Response(JSON.stringify({ users: { K1ABC: 1000 }, info: {} }), { status: 200 });
    });
    LU.want('k1abc');
    LU.want('G4ABC');
    LU.want('K1ABC');
    LU.want('<bad>');
    await new Promise((r) => setTimeout(r, 200));
    expect(asked).toEqual([['K1ABC', 'G4ABC']]);
    expect(LU.useLotwUsers.getState().users).toMatchObject({ K1ABC: 1000, G4ABC: null });
    LU.want('G4ABC');
    await new Promise((r) => setTimeout(r, 200));
    expect(asked.length).toBe(1);
  });

  it('the server without a list: not known, rather than not a user; asked again after a while', async () => {
    let n = 0;
    vi.stubGlobal('fetch', async () => (n++, new Response(JSON.stringify({ users: {}, info: { count: 0 } }), { status: 200 })));
    LU.want('W1NEW');
    await new Promise((r) => setTimeout(r, 200));
    expect(LU.useLotwUsers.getState().users.W1NEW).toBeUndefined();
    LU.want('W1NEW');
    await new Promise((r) => setTimeout(r, 200));
    expect(n).toBe(1);
  });
});
