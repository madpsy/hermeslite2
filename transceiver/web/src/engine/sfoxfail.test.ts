// The SuperFox decoder's module not there (a build without it), or its worker dead: said in the window, once, and an
// ordinary Fox is still worked.

import { expect, it, onTestFinished, vi } from 'vitest';

vi.hoisted(() => {
  const mem = new Map<string, string>([['hl2trx.station', JSON.stringify({ call: 'W9XYZ', locator: 'EN37ab' })]]);
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: () => {}, key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => true });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
  g.location = { href: 'http://localhost/' };
});
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.mock('react', async (real) => ({ ...(await real<object>()), useSyncExternalStore: (_s: unknown, get: () => unknown) => get() }));
// (a start is taken too: just before a slot of mine one is asked for at once)
vi.mock('./datatx', async (real) => ({ ...(await real<object>()), ready: () => true, start: () => 1, onChange: () => () => {} }));
let heard: ((d: FtDecode[], p: number) => void) | null = null;
const inst = { onDecodes: (f: typeof heard) => ((heard = f), () => {}) };
vi.mock('./decoders/host', async (real) => ({ ...(await real<object>()), instance: () => inst, setNoSpots: () => {}, onChange: () => () => {} }));

import { renderToStaticMarkup } from 'react-dom/server';
import { createElement } from 'react';
import type { FtDecode } from './decoders/ft';
import * as F from './ftqso';
import { FtTx } from '../ui/FtTx';

it('says it can’t, and leaves the ordinary Hound alone', async () => {
  let say: (m: unknown) => void = () => {};
  (globalThis as Record<string, unknown>).Worker = class {
    addEventListener(t: string, f: (e: { data: unknown }) => void) {
      if (t === 'message') say = (data) => f({ data });
    }
    postMessage() {}
  };
  const q = F.of(1, 'ft8', { dialHz: () => 14_095_000, source: () => 'FT8 on A' });
  onTestFinished(() => F.drop(1));
  const html = () => renderToStaticMarkup(createElement(FtTx, { q }));
  q.act((s) => s.setSpecOp('HOUND'));
  expect(html()).not.toContain('SuperFox can');
  say({ type: 'error', message: 'sfox.wasm: HTTP 404' });
  expect(html()).toContain('SuperFox can’t be decoded (sfox.wasm: HTTP 404); an ordinary Fox still can');
  const cq: FtDecode = { id: 1, periodMs: Date.UTC(2026, 11, 10, 12), mode: 'ft8', snr: -7, dt: 0.1, freq: 480, dialHz: 14_095_000, message: 'CQ KH7Z', lowConfidence: false, ap: 0 };
  heard!([cq], cq.periodMs);
  await q.doubleClick(cq, []);
  expect([q.seq.dxCall, q.seq.auto, q.seq.tx[1]]).toEqual(['KH7Z', true, 'KH7Z W9XYZ EN37']);
  q.act((s) => (s.haltTx(), s.setSpecOp('NONE')));
  expect(html()).not.toContain('SuperFox can');
  // (on again: still said, no second worker tried)
  q.act((s) => s.setSpecOp('HOUND'));
  expect(html()).toContain('SuperFox can’t be decoded');
});
