import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { News } from '../js8';

/** The worker, as the pool sees it. */
class FakeWorker {
  static all: FakeWorker[] = [];
  said: { type: string; [k: string]: unknown }[] = [];
  on = new Map<string, (e: unknown) => void>();
  constructor(readonly url: URL) {
    FakeWorker.all.push(this);
  }
  addEventListener(t: string, f: (e: unknown) => void) {
    this.on.set(t, f);
  }
  postMessage(m: { type: string }) {
    this.said.push(m);
  }
  says(data: unknown) {
    this.on.get('message')!({ data });
  }
}
const news = {} as News;
let pool: typeof import('./js8pool');
beforeEach(async () => {
  FakeWorker.all = [];
  vi.resetModules();
  vi.stubGlobal('Worker', FakeWorker);
  vi.stubGlobal('location', { href: 'https://radio.test/page' });
  pool = await import('./js8pool');
});
const me = { call: 'K1ABC', grid: 'FN42' };
const types = () => FakeWorker.all[0]!.said.map((m) => m.type);

describe('the JS8 receiver’s worker, as the page uses it', () => {
  it('one, made with the first decoder, told of all there are once it’s ready', () => {
    expect(pool.poolState().state).toBe('idle');
    const got: unknown[] = [];
    pool.open('a', 1, me, (m) => got.push(['a', m.dial]));
    pool.open('b', 3, me, (m) => got.push(['b', m.dial]));
    pool.listen('b', 7);
    pool.audio('a', 0, 7_078_000, new Float32Array(1200));
    expect(FakeWorker.all).toHaveLength(1);
    const w = FakeWorker.all[0]!;
    expect(w.said).toEqual([{ type: 'init', base: 'https://radio.test/js8/' }]);
    w.says({ type: 'ready' });
    expect(w.said.slice(1)).toEqual([
      { type: 'open', key: 'a', set: 1, me },
      { type: 'open', key: 'b', set: 7, me },
    ]);
    w.says({ type: 'news', key: 'b', dial: 7_078_000, news });
    w.says({ type: 'news', key: 'gone', dial: 1, news });
    expect(got).toEqual([['b', 7_078_000]]);
  });
  it('says only what changed', () => {
    pool.open('a', 1, me, () => {});
    FakeWorker.all[0]!.says({ type: 'ready' });
    pool.listen('a', 1);
    pool.station('a', { ...me });
    expect(types()).toEqual(['init', 'open']);
    pool.listen('a', 3);
    pool.station('a', { call: 'W9XYZ', grid: '' });
    pool.close('a');
    pool.audio('a', 0, 1, new Float32Array(10));
    expect(types()).toEqual(['init', 'open', 'listen', 'me', 'close']);
  });
  it('getting a speed ready is said, and an error stays', () => {
    let told = 0;
    pool.onPoolState(() => told++);
    pool.open('a', 1, me, () => {});
    const w = FakeWorker.all[0]!;
    w.says({ type: 'ready' });
    w.says({ type: 'making', on: true });
    expect(pool.poolState()).toEqual({ state: 'ready', making: true });
    w.says({ type: 'making', on: false });
    expect(pool.poolState().making).toBe(false);
    w.says({ type: 'error', message: 'no memory' });
    expect(pool.poolState()).toEqual({ state: 'error', error: 'no memory', making: false });
    w.says({ type: 'ready' });
    expect(pool.poolState().state).toBe('error');
    expect(told).toBeGreaterThan(3);
  });
  it('a computer that can’t keep up: what comes is dropped, said, and taken up again once it has caught up', () => {
    pool.open('a', 1, me, () => {});
    const w = FakeWorker.all[0]!;
    w.says({ type: 'ready' });
    const s = 12_000;
    for (let i = 0; i < 40; i++) pool.audio('a', i * 1000, 1, new Float32Array(s));
    const sent = w.said.filter((m) => m.type === 'audio').length;
    expect(sent).toBe(pool.MAX_BEHIND / s + 1);
    expect(pool.behind('a')).toBe(true);
    w.says({ type: 'took', key: 'a', n: 10 * s });
    expect(pool.behind('a')).toBe(true);
    w.says({ type: 'took', key: 'a', n: 9 * s });
    expect(pool.behind('a')).toBe(false);
    pool.audio('a', 41_000, 1, new Float32Array(s));
    expect(w.said.filter((m) => m.type === 'audio')).toHaveLength(sent + 1);
  });
  it('the audio sent is a copy', () => {
    pool.open('a', 1, me, () => {});
    const w = FakeWorker.all[0]!;
    w.says({ type: 'ready' });
    const x = new Float32Array([0.5]);
    pool.audio('a', 5, 7, x);
    x[0] = 0;
    expect(w.said.at(-1)).toEqual({ type: 'audio', key: 'a', utc: 5, dial: 7, x: new Float32Array([0.5]) });
  });
});
