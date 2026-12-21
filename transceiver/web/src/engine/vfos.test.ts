import { describe, expect, it } from 'vitest';
import * as V from './vfos';
import * as bandplan from './bandplan';

const A = { freqMhz: 14_025_000_000n, mode: 3, lowHz: 300, highHz: 800, cwPitchHz: 600, rit: { on: true, hz: 120 } };
const B = { freqMhz: 14_030_000_000n, mode: 3, lowHz: 200, highHz: 1000, cwPitchHz: 700 };

describe('vfos', () => {
  it('letters by creation order, whatever order the map gives', () => {
    expect(V.letter([7, 3, 5], 3)).toBe('A');
    expect(V.letter([7, 3, 5], 5)).toBe('B');
    expect(V.letter([7, 3, 5], 7)).toBe('C');
    expect(V.letter([3], 9)).toBe('?');
  });

  it('finds the other VFO of the pair', () => {
    expect(V.other([3, 5], 3)).toBe(5);
    expect(V.other([3, 5], 5)).toBe(3);
    expect(V.other([3, 5, 7], 7)).toBe(3); // C selected: its other is A
    expect(V.other([3], 3)).toBeNull();
  });

  it('swaps the tuning, not the DSP', () => {
    const [a, b] = V.swap({ ...A, nr: 'x' } as V.Tuning, B);
    expect(a.freqMhz).toBe(B.freqMhz);
    expect(a.cwPitchHz).toBe(700);
    expect(a.rit).toBeUndefined();
    expect(b.freqMhz).toBe(A.freqMhz);
    expect(b.rit).toEqual({ on: true, hz: 120 });
    expect('nr' in b).toBe(false);
  });

  it('puts the pair in stereo and back, leaving the rest of the mix', () => {
    const mix = { 3: { level: 0.7, pan: 0, mute: false, solo: false }, 9: { level: 1, pan: 0.5, mute: true, solo: false } };
    const s = V.stereo(mix, 3, 5, true);
    expect(V.isStereo(s, 3, 5)).toBe(true);
    expect(s[3]!.level).toBe(0.7);
    expect(s[9]).toEqual(mix[9]);
    expect(V.side(s, 3)).toBe('L');
    expect(V.side(s, 5)).toBe('R');
    // Muted B (as split makes it) is heard again; a solo elsewhere moves to the pair.
    const m = V.stereo({ 5: { level: 1, pan: 0, mute: true, solo: false }, 9: { level: 1, pan: 0, mute: false, solo: true } }, 3, 5, true);
    expect(m[5]!.mute).toBe(false);
    expect([m[3]!.solo, m[5]!.solo, m[9]!.solo]).toEqual([true, true, false]);
    const c = V.stereo(s, 3, 5, false);
    expect(V.isStereo(c, 3, 5)).toBe(false);
    expect(V.side(c, 5)).toBe('C');
  });

  it('transmits on the split VFO while it exists, else on the selected one', () => {
    expect(V.txReceiver([3, 5], 3, 5)).toBe(5);
    expect(V.txReceiver([3, 5], 3, null)).toBe(3);
    expect(V.txReceiver([3], 3, 5)).toBe(3); // the split VFO was removed
    expect(V.txReceiver([], null, null)).toBeNull();
  });

  it('makes a split VFO up (or down) from A, without A’s RIT', () => {
    const b = V.splitFrom(A, 5);
    expect(b.freqMhz).toBe(14_030_000_000n);
    expect(b.mode).toBe(3);
    expect(b.rit).toEqual({ on: false, hz: 0 });
    expect(V.splitFrom(A, -1.5).freqMhz).toBe(14_023_500_000n);
  });
});

describe('dual watch', () => {
  it('moves B with A, and takes a new offset when B is tuned on its own', () => {
    let t: V.Track = { a: 3, b: 5, offset: 2_000 };
    const sent: number[] = [];
    // A tuned to 14.205: B to 14.207.
    t = V.follow(t, 3, 14_205_000, 14_202_000, (hz) => sent.push(hz));
    expect(sent).toEqual([14_207_000]);
    // B's echo, where tracking put it: nothing changes.
    t = V.follow(t, 5, 14_205_000, 14_207_000, (hz) => sent.push(hz));
    expect(t.offset).toBe(2_000);
    // B tuned by hand to 14.210: the offset is now 5 kHz; A's next move keeps it.
    t = V.follow(t, 5, 14_205_000, 14_210_000, (hz) => sent.push(hz));
    expect(t.offset).toBe(5_000);
    t = V.follow(t, 3, 14_206_000, 14_210_000, (hz) => sent.push(hz));
    expect(sent).toEqual([14_207_000, 14_211_000]);
    // A's echo with B already right: nothing sent.
    V.follow(t, 3, 14_206_000, 14_211_000, (hz) => sent.push(hz));
    expect(sent.length).toBe(2);
    // A swept fast: B's echo of an earlier step comes back after A has moved on: still tracking's own.
    t = V.follow(t, 3, 14_206_050, 14_211_000, (hz) => sent.push(hz));
    expect(sent.at(-1)).toBe(14_211_050);
    t = V.follow(t, 5, 14_206_100, 14_211_050, (hz) => sent.push(hz));
    expect(t.offset).toBe(5_000);
    t = V.follow(t, 3, 14_206_100, 14_211_050, (hz) => sent.push(hz));
    expect(sent.at(-1)).toBe(14_211_100);
    // Another receiver: no effect.
    expect(V.follow(t, 9, 1, 2, () => sent.push(0))).toBe(t);
  });
});

describe('the band under a VFO letter', () => {
  it('is its band, off any band its frequency, nothing before it is known', () => {
    const plan = bandplan.defaultPlan(1);
    expect(V.bandTag(plan, 14_230_000)).toBe('20 m');
    expect(V.bandTag(plan, 1_840_000)).toBe('160 m');
    expect(V.bandTag(plan, 7_020_000)).toBe('40 m');
    expect(V.bandTag(plan, 9_500_000)).toBe('9.500');
    expect(V.bandTag(plan, 0)).toBe('');
  });
});
