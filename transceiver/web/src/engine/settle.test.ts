import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Settle } from './settle';

describe('Settle: a change is saved within the moment, however often the same is reported', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('saves though the same settings keep arriving every 66 ms (a transmitter’s status)', () => {
    const s = new Settle(400);
    const saved: string[] = [];
    s.offer('level -20', () => saved.push('level -20'));
    for (let i = 0; i < 30; i++) {
      vi.advanceTimersByTime(66);
      s.offer('level -20', () => saved.push('again'));
    }
    expect(saved).toEqual(['level -20']);
  });

  it('a stream of changes (a slider dragged) is saved at least every 400 ms, the latest last', () => {
    const s = new Settle(400);
    const saved: number[] = [];
    for (let v = 0; v <= 20; v++) {
      s.offer(`v${v}`, () => saved.push(v));
      vi.advanceTimersByTime(50);
    }
    vi.advanceTimersByTime(400);
    expect(saved.length).toBeGreaterThanOrEqual(2);
    expect(saved.at(-1)).toBe(20);
  });

  it('cancel drops what was pending, and the same offered again then saves', () => {
    const s = new Settle(400);
    const saved: string[] = [];
    s.offer('a', () => saved.push('a'));
    s.cancel();
    vi.advanceTimersByTime(1000);
    expect(saved).toEqual([]);
    s.offer('a', () => saved.push('a'));
    vi.advanceTimersByTime(400);
    expect(saved).toEqual(['a']);
  });
});
