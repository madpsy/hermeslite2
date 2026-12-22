import { describe, expect, it } from 'vitest';
import { Awake } from './awake';

class FakeLock extends EventTarget {
  released = 0;
  release() {
    this.released++;
    this.dispatchEvent(new Event('release'));
    return Promise.resolve();
  }
}
const settle = async () => {
  for (let i = 0; i < 6; i++) await Promise.resolve();
};
function rig() {
  const locks: FakeLock[] = [];
  const env = { shown: true, refuse: false };
  const a = new Awake({
    request: () => {
      if (env.refuse) return Promise.reject(new Error('no'));
      const l = new FakeLock();
      locks.push(l);
      return Promise.resolve(l);
    },
    visible: () => env.shown,
  });
  return { a, locks, env };
}

describe('the screen kept on', () => {
  it('is asked for once, and let go of', async () => {
    const { a, locks } = rig();
    a.set(true);
    a.set(true);
    await settle();
    expect(locks.length).toBe(1);
    expect(a.held).toBe(true);
    a.set(false);
    expect(locks[0]!.released).toBe(1);
    expect(a.held).toBe(false);
  });
  it('is asked for again when the page is back in view', async () => {
    const { a, locks, env } = rig();
    a.set(true);
    await settle();
    env.shown = false;
    void locks[0]!.release();
    a.look();
    await settle();
    expect(locks.length).toBe(1);
    env.shown = true;
    a.look();
    await settle();
    expect(locks.length).toBe(2);
    expect(a.held).toBe(true);
  });
  it('is let go of when no longer wanted by the time it comes; a refusal is no trouble', async () => {
    const { a, locks, env } = rig();
    a.set(true);
    a.set(false);
    await settle();
    expect(locks[0]!.released).toBe(1);
    expect(a.held).toBe(false);
    env.refuse = true;
    a.set(true);
    await settle();
    expect(a.held).toBe(false);
  });
});
