import { describe, expect, it, vi } from 'vitest';
import { ask, every, says, turn, type TunnelStatus } from './tunnel';

const at = (p: Partial<TunnelStatus>): TunnelStatus => ({ on: true, state: 'up', url: null, note: null, retry_s: null, received: 0, total: 0, via: false, password: true, trusted: true, local: true, ...p });

describe('the internet link, in words', () => {
  it('says what it is doing', () => {
    expect(says(at({ state: 'off', on: false }))).toBe('');
    expect(says(at({ state: 'downloading', received: 12_400_000, total: 40_420_102 }))).toBe('Getting Cloudflare’s program, the first time only: 12 of 40 MB');
    expect(says(at({ state: 'starting' }))).toMatch(/^Asking/);
    expect(says(at({ state: 'checking' }))).toMatch(/waiting/);
    expect(says(at({ url: 'https://a.trycloudflare.com/' }))).toBe('');
    expect(says(at({ note: 'It may not work.' }))).toBe('It may not work.');
  });

  it('says why it waits and for how long', () => {
    expect(says(at({ state: 'waiting', note: 'the link has ended', retry_s: 5 }))).toBe('The link has ended. Trying again in 5 s.');
    expect(says(at({ state: 'waiting', note: 'GitHub was slow. Try again.', retry_s: 300 }))).toBe('GitHub was slow. Try again. Trying again in 5 min.');
    expect(says(at({ state: 'waiting', retry_s: 0 }))).toBe('No link. Trying again now.');
    expect(says(at({ state: 'failed', note: 'there’s none for this system' }))).toBe('There’s none for this system.');
  });

  it('asks often only while something is happening', () => {
    expect([null, at({}), at({ state: 'off' }), at({ state: 'failed' })].map(every)).toEqual([5000, 5000, 5000, 5000]);
    expect(every(at({ state: 'downloading' }))).toBe(1000);
  });

  it('asks the server, and says why it refused', async () => {
    const f = vi.fn(async (_url: string, init?: RequestInit) =>
      init?.method === 'PUT' && !String(init.body).includes('password')
        ? new Response(JSON.stringify({ error: 'set a password first' }), { status: 409 })
        : new Response(JSON.stringify(at({ state: 'starting' }))),
    );
    vi.stubGlobal('fetch', f);
    expect((await ask()).state).toBe('starting');
    await expect(turn(true)).rejects.toThrow('set a password first');
    expect((await turn(true, 'long enough')).on).toBe(true);
    expect(JSON.parse(String(f.mock.calls[2]![1]!.body))).toEqual({ on: true, password: 'long enough' });
    vi.unstubAllGlobals();
  });
});
