import { beforeEach, describe, expect, it, vi } from 'vitest';
import { AWAY_MS, CLOSE_MS, createPeek, FAR_MS, OPEN_MS, SWITCH_MS } from './peek';

describe('a widget opened by pointing at its icon', () => {
  beforeEach(() => void vi.useFakeTimers());
  const go = (ms: number) => vi.advanceTimersByTime(ms);

  it('opens once the pointer has rested, not as it crosses, and closes a moment after it leaves', () => {
    const p = createPeek();
    p.enter('a');
    go(OPEN_MS - 1);
    p.leave();
    go(1000);
    expect(p.get()).toBe(null);
    p.enter('a');
    go(OPEN_MS);
    expect(p.get()).toBe('a');
    p.leave();
    go(CLOSE_MS - 1);
    expect(p.get()).toBe('a');
    p.hold(); // (into the panel)
    go(5000);
    expect(p.get()).toBe('a');
    p.leave();
    go(CLOSE_MS);
    expect(p.get()).toBe(null);
  });

  it('goes from icon to icon quicker', () => {
    const p = createPeek();
    p.show('a');
    p.enter('b');
    go(SWITCH_MS);
    expect(p.get()).toBe('b');
  });

  it('waits longer when it opened away from its icon, or the pointer left the page', () => {
    const p = createPeek();
    p.show('a');
    p.setFar(true);
    p.leave();
    go(FAR_MS - 1);
    expect(p.get()).toBe('a');
    p.leave(true);
    go(AWAY_MS - 1);
    expect(p.get()).toBe('a');
    go(1);
    expect(p.get()).toBe(null);
  });

  it('isn’t closed, or changed for another, while it’s in use', () => {
    const p = createPeek();
    let busy = true;
    p.setBusy(() => busy);
    p.show('a');
    p.leave();
    go(5000);
    p.enter('b');
    go(5000);
    expect(p.get()).toBe('a');
    busy = false;
    p.leave();
    go(CLOSE_MS);
    expect(p.get()).toBe(null);
  });

  it('clicked shut, it stays shut until the pointer has left its icon', () => {
    const p = createPeek();
    p.show('a');
    p.drop('a');
    p.enter('a');
    go(1000);
    expect(p.get()).toBe(null);
    p.leave();
    p.enter('a');
    go(OPEN_MS);
    expect(p.get()).toBe('a');
  });

  it('tells those listening', () => {
    const p = createPeek();
    const f = vi.fn();
    const off = p.subscribe(f);
    p.show('a');
    p.show('a');
    p.drop();
    off();
    p.show('b');
    expect(f).toHaveBeenCalledTimes(2);
  });
});
