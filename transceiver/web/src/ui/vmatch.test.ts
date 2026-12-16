import { describe, expect, it } from 'vitest';
import { step, summary, START_MS, type Wait } from './vmatch';

const G = [-3, -6, -2, -1, 0, 1, 3, 7, 9, 0];

describe('match my voice', () => {
  it('says the correction in a few words', () => {
    expect(summary(G)).toBe('+9 dB at 4 kHz, −6 dB at 125 Hz');
    expect(summary([0, 0, 0, 0.5, -0.4, 0, 0, 0, 0, 0])).toBe('within a dB of standard speech');
    expect(summary([0, 0, 0, 0, 0, 0, 0, 2.6, 0, 0])).toBe('+3 dB at 2.5 kHz');
    expect(summary([0, 0, -1.2, 0, 0, 0, 0, 0, 0, 0])).toBe('−1 dB at 250 Hz');
  });

  it('sets a new result once, only for the run it started', () => {
    const w: Wait = { from: 2, seen: false, at: 0 };
    // Nothing started here: nothing set, whatever the status says.
    expect(step(null, { running: false, done: 3, gains: G }, 0)).toEqual({ wait: null });
    // Started, the old result still there: waiting.
    expect(step(w, { running: false, done: 2, gains: G }, 100)).toEqual({ wait: w });
    const seen = step(w, { running: true, done: 2, gains: [] }, 200).wait!;
    expect(seen.seen).toBe(true);
    expect(step(seen, { running: true, done: 2, gains: [] }, 300).wait).toBe(seen);
    // Finished: set, and the wait over (the next status sets nothing again).
    const r = step(seen, { running: false, done: 3, gains: G }, 400);
    expect(r).toEqual({ wait: null, apply: G });
    expect(step(r.wait, { running: false, done: 3, gains: G }, 500).apply).toBeUndefined();
    // (a result that came before the first "running" was seen counts too)
    expect(step(w, { running: false, done: 3, gains: G }, 100).apply).toEqual(G);
  });

  it('stops waiting for a run that stopped without a result or never started', () => {
    const seen: Wait = { from: 0, seen: true, at: 0 };
    expect(step(seen, { running: false, done: 0, gains: [] }, 100)).toEqual({ wait: null });
    // (the radio's engine started again: its count back to 0)
    expect(step({ from: 4, seen: true, at: 0 }, { running: false, done: 0, gains: [] }, 100)).toEqual({ wait: null });
    const w: Wait = { from: 0, seen: false, at: 0 };
    expect(step(w, { running: false, done: 0, gains: [] }, START_MS - 1).wait).toBe(w);
    expect(step(w, { running: false, done: 0, gains: [] }, START_MS + 1).wait).toBeNull();
    // A result of the wrong size isn't set.
    expect(step(w, { running: false, done: 1, gains: [1, 2] }, 100).apply).toBeUndefined();
  });
});
