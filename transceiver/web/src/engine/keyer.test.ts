import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clampSettings, elementMs, Keyer, type KeyerSettings } from './keyer';

// 20 wpm: a dit is 60 ms.
let edges: [boolean, number][];
let k: Keyer;
const at = (ms: number) => vi.advanceTimersByTime(ms - Date.now());
function make(s: Partial<KeyerSettings>) {
  edges = [];
  k = new Keyer((d, t) => edges.push([d, Math.round(t)]), { now: () => Date.now() });
  k.settings = { mode: 'iambicB', weight: 50, reverse: false, autoSpace: false, ctrlPaddles: false, ...s };
  k.wpm = 20;
}
/** The marks sent, as [start, length]. */
const marks = () => {
  const out: [number, number][] = [];
  for (let i = 0; i + 1 < edges.length; i += 2) out.push([edges[i]![1], edges[i + 1]![1] - edges[i]![1]]);
  return out;
};

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
});
afterEach(() => vi.useRealTimers());

describe('keyer', () => {
  it('a dit tap sends one dit, both edges at once', () => {
    make({});
    k.paddle('dit', true);
    expect(edges).toEqual([[true, 0], [false, 60]]);
    at(10);
    k.paddle('dit', false);
    at(1000);
    expect(marks()).toEqual([[0, 60]]);
    expect(k.busy).toBe(false);
  });

  it('a held paddle repeats its element with one-dit gaps', () => {
    make({});
    k.paddle('dit', true);
    at(250);
    k.paddle('dit', false);
    at(1000);
    expect(marks()).toEqual([[0, 60], [120, 60], [240, 60]]);
    make({});
    vi.setSystemTime(0);
    k.paddle('dah', true);
    at(300);
    k.paddle('dah', false);
    at(1000);
    expect(marks()).toEqual([[0, 180], [240, 180]]);
  });

  it('a squeeze alternates, starting with the first paddle', () => {
    make({ mode: 'iambicA' });
    k.paddle('dah', true);
    at(5);
    k.paddle('dit', true);
    at(700);
    k.paddle('dah', false);
    k.paddle('dit', false);
    at(2000);
    // dah, dit, dah, dit… while squeezed: 0 dah, 240 dit, 360 dah, 600 dit, then the paddles were read at 720: none.
    expect(marks()).toEqual([[0, 180], [240, 60], [360, 180], [600, 60]]);
  });

  it('mode B sends one more opposite element after a squeeze is let go; mode A stops', () => {
    for (const [mode, want] of [
      ['iambicB', [[0, 60], [120, 180]]],
      ['iambicA', [[0, 60]]],
    ] as const) {
      vi.setSystemTime(0);
      make({ mode });
      k.paddle('dit', true);
      at(20);
      k.paddle('dah', true);
      at(40);
      k.paddle('dah', false);
      k.paddle('dit', false);
      at(2000);
      expect(marks(), mode).toEqual(want);
    }
  });

  it('mode B remembers a tap during an element (paddle memory)', () => {
    make({ mode: 'iambicB' });
    k.paddle('dah', true);
    at(30);
    k.paddle('dah', false);
    at(50);
    k.paddle('dit', true);
    at(70);
    k.paddle('dit', false);
    at(2000);
    expect(marks()).toEqual([[0, 180], [240, 60]]);
  });

  it('weight moves time from the gap to the mark', () => {
    expect(elementMs(20, 60)).toEqual({ dit: 72, gap: 48, dah: 192, unit: 60 });
    make({ weight: 60 });
    k.paddle('dit', true);
    at(130);
    k.paddle('dit', false);
    at(1000);
    expect(marks()).toEqual([[0, 72], [120, 72]]);
  });

  it('reversed paddles swap dit and dah', () => {
    make({ reverse: true });
    k.paddle('dit', true);
    at(10);
    k.paddle('dit', false);
    at(1000);
    expect(marks()).toEqual([[0, 180]]);
  });

  it('auto space makes a pause into a letter space, and a short tap in it still counts', () => {
    make({ autoSpace: true, mode: 'iambicA' });
    k.paddle('dit', true);
    at(10);
    k.paddle('dit', false);
    // The dit's gap ends at 120; a press 80 ms later (more than a dit) waits for 120 + 120 = 240.
    at(200);
    k.paddle('dah', true);
    at(210);
    k.paddle('dah', false);
    at(2000);
    expect(marks()).toEqual([[0, 60], [240, 180]]);
    // Within a dit of the gap's end: part of the same character, sent at once.
    vi.setSystemTime(0);
    make({ autoSpace: true });
    k.paddle('dit', true);
    at(10);
    k.paddle('dit', false);
    at(150);
    k.paddle('dit', true);
    at(160);
    k.paddle('dit', false);
    at(2000);
    expect(marks()).toEqual([[0, 60], [150, 60]]);
  });

  it('straight: the paddles are the key', () => {
    make({ mode: 'straight' });
    k.paddle('dit', true);
    at(100);
    k.paddle('dah', true);
    at(150);
    k.paddle('dit', false);
    at(200);
    k.paddle('dah', false);
    expect(edges).toEqual([[true, 0], [false, 200]]);
  });

  it('stop drops what is queued and lets go of a straight key', () => {
    make({});
    k.paddle('dit', true);
    at(30);
    k.stop();
    at(1000);
    expect(marks()).toEqual([[0, 60]]);
    make({ mode: 'straight' });
    k.paddle('dah', true);
    at(1050);
    k.stop();
    expect(edges).toEqual([[true, 1000], [false, 1050]]);
  });

  it('a timer that fires late keeps the schedule; very late, the gap stretches', () => {
    const fired: (() => void)[] = [];
    let now = 0;
    edges = [];
    k = new Keyer((d, t) => edges.push([d, t]), { now: () => now, setTimeout: (f) => fired.push(f), clearTimeout: () => {} });
    k.paddle('dit', true);
    now = 125; // 5 ms late
    fired.shift()!();
    now = 300; // 60 ms late
    fired.shift()!();
    expect(marks()).toEqual([[0, 60], [120, 60], [300, 60]]);
  });

  it('settings are limited', () => {
    expect(clampSettings({ mode: 'bug' as never, weight: 99, reverse: 'x' as never })).toEqual({ mode: 'iambicB', weight: 75, reverse: false, autoSpace: false, ctrlPaddles: false });
    expect(clampSettings({ ctrlPaddles: true }).ctrlPaddles).toBe(true);
    expect(clampSettings(null).weight).toBe(50);
  });
});
