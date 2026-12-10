import { describe, expect, it } from 'vitest';
import * as T from './tuning';
import { Mode } from '../wire/gen/control_pb';

describe('tuning', () => {
  it('steps onto the grid, then along it', () => {
    expect(T.stepTo(14_201_230, 1, 100)).toBe(14_201_300);
    expect(T.stepTo(14_201_230, -1, 100)).toBe(14_201_200);
    expect(T.stepTo(14_201_300, 1, 100)).toBe(14_201_400);
    expect(T.stepTo(14_201_300, -1, 100)).toBe(14_201_200);
    expect(T.stepTo(14_201_230, 1, 1000, 3)).toBe(14_204_000);
    expect(T.stepTo(7_000_000, 1, 9000)).toBe(7_002_000); // the 9 kHz broadcast grid
    expect(T.stepTo(5, -1, 10)).toBe(0);
    expect(T.stepTo(38.4e6, 1, 10)).toBe(38.4e6);
  });

  it('picks a step by the kind of mode, and moves along the list', () => {
    expect(T.family(Mode.CWU)).toBe('cw');
    expect(T.family(Mode.SAM)).toBe('am');
    expect(T.family(Mode.LSB)).toBe('ssb');
    expect(T.family(undefined)).toBe('ssb');
    expect(T.nextStep(100, 1)).toBe(500);
    expect(T.nextStep(100, -1)).toBe(50);
    expect(T.nextStep(1, -1)).toBe(1);
    expect(T.nextStep(25000, 1)).toBe(25000);
    expect(T.nextStep(300, 1)).toBe(1000); // not in the list: from the next one up
    expect(T.fmtStep(12500)).toBe('12.5 kHz');
    expect(T.fmtStep(50)).toBe('50 Hz');
  });

  it('turns a mouse wheel and a trackpad into the same steps', () => {
    const w = new T.Wheel();
    expect(w.feed(-100, 0, 0)).toBe(1); // one notch away: up
    expect(w.feed(100, 0, 10)).toBe(-1);
    // A trackpad: 25 small deltas of 8 px = 200 px, two steps, none lost or doubled.
    const t = new T.Wheel();
    let n = 0;
    for (let i = 0; i < 25; i++) n += t.feed(-8, 0, i * 16);
    expect(n).toBe(2);
    // Firefox's lines: a step an event.
    expect(new T.Wheel().feed(3, 1, 0)).toBe(-1);
    // A remainder doesn't linger past a pause or a change of direction.
    const p = new T.Wheel();
    expect(p.feed(-90, 0, 0)).toBe(0);
    expect(p.feed(-20, 0, 1000)).toBe(0);
    expect(p.feed(-90, 0, 1010)).toBe(1);
    expect(p.feed(60, 0, 1020)).toBe(0);
    expect(p.feed(-60, 0, 1030)).toBe(0);
  });
});

describe('steps per mode', () => {
  it('start from sensible defaults: SSB 500 Hz, CW 100 Hz, AM 5 kHz, FM 10 kHz', () => {
    const d = T.DEFAULT_STEPS;
    expect(T.stepFor(d, Mode.USB)).toBe(500);
    expect(T.stepFor(d, Mode.LSB)).toBe(500);
    expect(T.stepFor(d, Mode.CWU)).toBe(100);
    expect(T.stepFor(d, Mode.CWL)).toBe(100);
    expect(T.stepFor(d, Mode.AM)).toBe(5000);
    expect(T.stepFor(d, Mode.SAM)).toBe(5000);
    expect(T.stepFor(d, Mode.FM)).toBe(10000);
  });

  it('every mode has a default, one of the steps offered', () => {
    for (const m of T.STEP_MODES) expect(T.STEPS, Mode[m]).toContain(T.stepFor({}, m));
  });

  it('each mode keeps its own (USB changed, LSB not)', () => {
    const s = T.withStep(T.DEFAULT_STEPS, Mode.USB, 100);
    expect(T.stepFor(s, Mode.USB)).toBe(100);
    expect(T.stepFor(s, Mode.LSB)).toBe(500);
    expect(T.stepFor(s, Mode.CWU)).toBe(100);
  });

  it('a click snaps to the nearest step', () => {
    expect(T.snap(14_201_260, 500)).toBe(14_201_500);
    expect(T.snap(14_201_240, 500)).toBe(14_201_000);
    expect(T.snap(7_030_049, 100)).toBe(7_030_000);
    expect(T.snap(38_399_900, 1000)).toBe(38_400_000);
    expect(T.snap(38_399_999, 25000)).toBe(38_400_000);
  });
});
