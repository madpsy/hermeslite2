import { describe, expect, it } from 'vitest';
import { cleanVox, fmtLock, lockTime, Vox, VOX_DEFAULTS, voxLevel } from './vox';

const on = { ...VOX_DEFAULTS, on: true, thresholdDb: -30, hangMs: 500, antiVox: false };

describe('VOX', () => {
  it('keys above the threshold and holds for the hang time', () => {
    const v = new Vox();
    expect(v.update(-50, -120, 0, on)).toBe(false);
    expect(v.update(-20, -120, 20, on)).toBe(true);
    // Gaps between words shorter than the hang: still keyed.
    expect(v.update(-60, -120, 300, on)).toBe(true);
    expect(v.update(-20, -120, 400, on)).toBe(true);
    expect(v.update(-60, -120, 880, on)).toBe(true);
    // Hang over: unkeys.
    expect(v.update(-60, -120, 920, on)).toBe(false);
  });

  it('a closed noise gate keeps it from keying; it hangs on as usual once the gate closes', () => {
    const v = new Vox();
    expect(v.update(-10, -120, 0, on, false)).toBe(false);
    expect(v.update(-10, -120, 20, on, true)).toBe(true);
    // The gate closes in a gap: the hang carries on from the last level that was over the threshold with it open.
    expect(v.update(-10, -120, 300, on, false)).toBe(true);
    expect(v.update(-10, -120, 540, on, false)).toBe(false);
  });

  it('does nothing when off, and lets go when switched off', () => {
    const v = new Vox();
    expect(v.update(-5, -120, 0, { ...on, on: false })).toBe(false);
    expect(v.update(-5, -120, 20, on)).toBe(true);
    expect(v.update(-5, -120, 40, { ...on, on: false })).toBe(false);
  });

  it('anti-VOX: the speaker raises the threshold, and its hold decays', () => {
    const s = { ...on, antiVox: true, antiVoxDb: -15 };
    const v = new Vox();
    // The speaker at −5 dBFS: threshold −20; the mic hearing it at −25 doesn't key.
    expect(v.update(-25, -5, 0, s)).toBe(false);
    expect(v.threshold).toBeCloseTo(-20);
    // Speech louder than that does.
    expect(v.update(-12, -5, 20, s)).toBe(true);
    // Without anti-VOX the speaker's pickup would have keyed.
    const w = new Vox();
    expect(w.update(-25, -5, 0, on)).toBe(true);
    // The held level falls at 40 dB/s once the speaker stops.
    const x = new Vox();
    x.update(-60, -5, 0, s);
    x.update(-60, -120, 500, s);
    expect(x.speaker).toBeCloseTo(-25);
    expect(x.threshold).toBeCloseTo(-30); // back to the plain threshold (−25 − 15 = −40 is below it)
  });

  it('measures a frame as its loudest 5 ms', () => {
    const x = new Float32Array(960);
    expect(voxLevel(x)).toBeLessThan(-100);
    for (let i = 480; i < 720; i++) x[i] = 0.5 * Math.sin((2 * Math.PI * 1000 * i) / 48000);
    expect(voxLevel(x)).toBeCloseTo(-6.02, 1);
    // A single-sample click barely registers.
    const c = new Float32Array(960);
    c[100] = 1;
    expect(voxLevel(c)).toBeLessThan(-20);
  });

  it('keeps stored settings in range', () => {
    expect(cleanVox(null)).toEqual(VOX_DEFAULTS);
    const c = cleanVox({ on: true, thresholdDb: 20, hangMs: 5, antiVoxDb: 'x', leadMs: 1000 });
    expect(c).toMatchObject({ on: true, thresholdDb: 0, hangMs: 100, antiVoxDb: VOX_DEFAULTS.antiVoxDb, leadMs: 300 });
  });
});

describe('PTT lock', () => {
  it('is capped by the time-out', () => {
    expect(lockTime(300, 180)).toBe(180);
    expect(lockTime(60, 180)).toBe(60);
    expect(lockTime(1, undefined)).toBe(5);
  });
  it('says its time', () => {
    expect(fmtLock(45)).toBe('45 s');
    expect(fmtLock(125)).toBe('2:05');
    expect(fmtLock(59.2)).toBe('1:00');
  });
});
