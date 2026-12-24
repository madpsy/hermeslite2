// A recording and the QSOs logged in it (recctl.ts), with a pretend recorder and server.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
  g.MediaRecorder = class {
    static isTypeSupported = () => true;
    state = 'recording';
    onstop = () => {};
    ondataavailable = (_: unknown) => {};
    start() {}
    stop() {
      this.state = 'inactive';
      this.ondataavailable({ data: new Blob(['x']) });
      this.onstop();
    }
  };
  return { kept: new Map<string, { startedMs: number; qsos?: { call: string }[] }>(), puts: 0, fail: false, slow: null as null | Promise<void> };
});
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.mock('../engine/blobs', () => ({
  put: async (_s: string, k: string, meta: { startedMs: number }) => {
    if (h.slow) await h.slow;
    if (h.fail) throw new Error('disk full');
    h.puts++;
    h.kept.set(k, meta);
  },
  list: async () => [],
}));

import { useStore } from '../store';
import * as P from '../engine/prefs';
import * as R from '../engine/recorder';
import * as rec from './recctl';

const settle = () => new Promise((r) => setTimeout(r, 5));
const calls = () => [...h.kept.values()].map((m) => (m.qsos ?? []).map((q) => q.call).join(','));
const q = (call: string) => ({ call, atMs: Date.now() });

describe('QSOs in recordings', () => {
  beforeEach(async () => {
    rec.stop();
    await settle();
    Object.assign(h, { puts: 0, fail: false, slow: null });
    h.kept.clear();
    P.put('recQsoOnly', false);
    const ctx = { createMediaStreamDestination: () => ({ stream: {} }) };
    useStore.setState({ rxAudio: { ctx, running: true, tap: () => () => {} }, notice: null } as never);
  });

  it('kept with the QSOs logged in it, and says whose', async () => {
    expect(rec.start(false)).toBeNull();
    rec.qsoLogged(q('K1ABC'));
    rec.qsoLogged(q('N1XX'));
    rec.stop();
    await settle();
    expect(calls()).toEqual(['K1ABC,N1XX']);
    expect(useStore.getState().notice?.text).toContain('with K1ABC, N1XX');
    // (the next one starts with none)
    rec.start(false);
    rec.stop();
    await settle();
    expect(calls().at(-1)).toBe('');
  });

  it('logged just after it ended: written with it, not kept twice, though it was still being kept', async () => {
    let done = () => {};
    h.slow = new Promise((r) => (done = r));
    rec.start(false);
    rec.stop();
    rec.qsoLogged(q('K1ABC'));
    done();
    await settle();
    expect([h.kept.size, h.puts]).toEqual([1, 2]);
    expect(calls()).toEqual(['K1ABC']);
    rec.qsoLogged(q('W9XYZ'), Date.now() + R.LATE_MS + 1000);
    await settle();
    expect(calls()).toEqual(['K1ABC']);
  });

  it('only QSOs: one started on its own with none isn’t kept, unless the QSO comes; one started by hand always is', async () => {
    P.put('recQsoOnly', true);
    rec.start(false, true);
    rec.stop();
    await settle();
    expect(h.kept.size).toBe(0);
    rec.qsoLogged(q('K1ABC'));
    await settle();
    expect(calls()).toEqual(['K1ABC']);
    rec.start(false);
    rec.stop();
    await settle();
    expect(h.kept.size).toBe(2);
  });

  it('can’t be kept: said', async () => {
    h.fail = true;
    rec.start(false);
    rec.stop();
    await settle();
    expect(useStore.getState().notice?.text).toBe('The recording couldn’t be kept: disk full');
  });
});
