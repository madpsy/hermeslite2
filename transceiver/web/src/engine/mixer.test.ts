import { describe, expect, it } from 'vitest';
import { gains, heardOnly, prune } from './mixer';

describe('mixer', () => {
  it('levels and pans under the master', () => {
    const g = gains({ 1: { level: 0.5, pan: -1, mute: false, solo: false } }, [1, 2], 0.8);
    expect(g.get(1)).toEqual({ gain: 0.4, pan: -1 });
    expect(g.get(2)).toEqual({ gain: 0.8, pan: 0 });
  });
  it('mute silences; solo silences the others', () => {
    const mix = { 1: { level: 1, pan: 0, mute: true, solo: false }, 3: { level: 1, pan: 0.5, mute: false, solo: true } };
    const g = gains(mix, [1, 2, 3], 1);
    expect([g.get(1)!.gain, g.get(2)!.gain, g.get(3)!.gain]).toEqual([0, 0, 1]);
    // A soloed receiver that is also muted stays muted.
    const h = gains({ 1: { level: 1, pan: 0, mute: true, solo: true } }, [1, 2], 1);
    expect([h.get(1)!.gain, h.get(2)!.gain]).toEqual([0, 0]);
  });
  it('hears only the selected receiver (and its pair) when asked', () => {
    const mix = { 1: { level: 0.5, pan: -1, mute: false, solo: false }, 3: { level: 1, pan: 0, mute: false, solo: true } };
    const only = heardOnly([1, 2, 3], 1, []);
    expect(only).toEqual([1]);
    const g = gains(mix, [1, 2, 3], 1, only);
    // (its level and pan kept; another's solo doesn't silence it)
    expect([g.get(1), g.get(2)!.gain, g.get(3)!.gain]).toEqual([{ gain: 0.5, pan: -1 }, 0, 0]);
    // muted stays muted
    expect(gains({ 1: { level: 1, pan: 0, mute: true, solo: false } }, [1, 2], 1, [1]).get(1)!.gain).toBe(0);
    // the pair it's heard with (dual watch, or A/B in stereo); none selected: all
    expect(heardOnly([1, 2, 3], 2, [[1, 2]])).toEqual([2, 1]);
    expect(heardOnly([1, 2, 3], 3, [[1, 2]])).toEqual([3]);
    expect(heardOnly([1, 2, 3], null, [[1, 2]])).toEqual([1, 2, 3]);
    expect(heardOnly([1, 2], 9, [])).toEqual([1, 2]);
  });
  it('forgets receivers that are gone', () => {
    expect(Object.keys(prune({ 1: { level: 1, pan: 0, mute: false, solo: false }, 2: { level: 1, pan: 0, mute: true, solo: false } }, [2]))).toEqual(['2']);
  });
});
