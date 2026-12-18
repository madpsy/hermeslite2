import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});
import { useStore } from '../store';
import { saveStation } from '../engine/station';
import * as rot from './rotctl';

describe('rotator', () => {
  beforeEach(() => useStore.setState({ access: 'full', rotator: null }));

  it('may point only signed in and connected', () => {
    expect(rot.canPoint()).toBe(false);
    useStore.setState({ rotator: { connected: true } as never });
    expect(rot.canPoint()).toBe(true);
    useStore.setState({ access: 'listen' });
    expect(rot.canPoint()).toBe(false);
  });

  it('bearings from the station, readouts, the rose', () => {
    saveStation({ call: 'G4ABC', locator: '' });
    expect(rot.bearingTo({ lat: 40, lon: -74 })).toBeNull();
    saveStation({ call: 'G4ABC', locator: 'IO91' });
    // (London to New York: about 288°)
    expect(Math.round(rot.bearingTo({ lat: 40.7, lon: -74 })!)).toBeGreaterThan(284);
    expect(Math.round(rot.bearingTo({ lat: 40.7, lon: -74 })!)).toBeLessThan(292);
    expect(rot.readout({ hasPosition: false, azimuth: 0 })).toBe('—');
    expect(rot.readout({ hasPosition: true, azimuth: -90 })).toBe('270.0°');
    expect(rot.readout({ hasPosition: true, azimuth: 62.9, targetAz: 64.3 })).toBe('62.9° · asked 64.3° · Δ1.4°');
    expect(rot.readout({ hasPosition: true, azimuth: 359, targetAz: 1 })).toBe('359.0° · asked 1.0° · Δ2.0°');
    expect(rot.roseHeading(100, 0, 200)).toBe(0);
    expect(rot.roseHeading(200, 100, 200)).toBe(90);
    expect(rot.roseHeading(100, 200, 200)).toBe(180);
    expect(rot.roseHeading(0, 100, 200)).toBe(270);
  });

  it('commands go to the server, refusals said', async () => {
    const calls: [string, RequestInit | undefined][] = [];
    let answer = new Response(null, { status: 204 });
    vi.stubGlobal('fetch', async (u: string, i?: RequestInit) => (calls.push([u, i]), answer));
    expect(await rot.point(-10)).toBe(true);
    expect(calls[0]![0]).toBe('/api/rotator/move');
    expect(JSON.parse(String(calls[0]![1]!.body))).toEqual({ what: 'point', az: 350 });
    await rot.stop();
    await rot.park();
    expect(calls.map(([, i]) => JSON.parse(String(i!.body)).what)).toEqual(['point', 'stop', 'park']);
    answer = new Response(JSON.stringify({ error: 'the rotator isn’t connected' }), { status: 409 });
    expect(await rot.point(10)).toBe(false);
    expect(useStore.getState().notice?.text).toBe('Rotator: the rotator isn’t connected');
    vi.unstubAllGlobals();
  });
});

describe('the rotator connection, as words', () => {
  const st = { enabled: true, connected: false, address: '127.0.0.1:4533', error: '', nextTryMs: 0, tries: 0 };
  it('off, connected, connecting, and retrying with the next attempt counted down', () => {
    expect(rot.linkState(null)).toEqual({ text: 'Off', kind: 'off' });
    expect(rot.linkState({ ...st, enabled: false })).toEqual({ text: 'Off', kind: 'off' });
    expect(rot.linkState({ ...st, connected: true })).toEqual({ text: 'Connected to 127.0.0.1:4533', kind: 'ok' });
    expect(rot.linkState(st)).toEqual({ text: 'Connecting to 127.0.0.1:4533…', kind: 'warn' });
    const r = rot.linkState({ ...st, error: 'refused', nextTryMs: 20_000, tries: 4 }, 8_200);
    expect(r).toEqual({ text: 'Retrying in 12 s (attempt 5): refused', kind: 'warn' });
    expect(rot.linkState({ ...st, nextTryMs: 1000, tries: 6 }, 2000).text).toBe('Retrying now (attempt 7)');
  });

  it('the Test button: what rotctld said, or why not', async () => {
    const f = vi.fn(async () => new Response(JSON.stringify({ ok: true, model: 'Dummy', min: 0, max: 360, azimuth: 12.5, elevation: 0 })));
    vi.stubGlobal('fetch', f);
    expect(await rot.probe('rot.local', 4533)).toMatchObject({ ok: true, model: 'Dummy', azimuth: 12.5 });
    expect(JSON.parse((f.mock.calls[0] as unknown as [string, RequestInit])[1].body as string)).toEqual({ host: 'rot.local', port: 4533 });
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ error: 'host: must not be empty' }), { status: 400 }));
    expect(await rot.probe('', 4533)).toEqual({ ok: false, error: 'host: must not be empty' });
    vi.stubGlobal('fetch', async () => Promise.reject(new Error('offline')));
    expect(await rot.probe('x', 1)).toEqual({ ok: false, error: 'offline' });
    vi.unstubAllGlobals();
  });
});
