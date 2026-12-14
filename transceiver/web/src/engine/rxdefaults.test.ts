import { describe, expect, it } from 'vitest';
import { defaultMode, defaultWidth } from './rxdefaults';
import { defaultPlan } from './bandplan';
import { Mode } from '../wire/gen/control_pb';

describe('a new receiver’s mode follows the band plan', () => {
  const plan = defaultPlan(1);
  it('CW where the plan has CW and beacons; USB for digital; the sideband for phone and off the plan', () => {
    expect(defaultMode(7.027e6, plan)).toBe(Mode.CWU);
    expect(defaultMode(14.1e6, plan)).toBe(Mode.CWU);
    expect(defaultMode(7.074e6 - 20e3, plan)).toBe(Mode.USB);
    expect(defaultMode(7.15e6, plan)).toBe(Mode.LSB);
    expect(defaultMode(14.2e6, plan)).toBe(Mode.USB);
    expect(defaultMode(5.36e6, plan)).toBe(Mode.USB);
    expect(defaultMode(9.5e6, plan)).toBe(Mode.LSB);
    expect(defaultWidth(Mode.CWU)).toBe(500);
    expect(defaultWidth(Mode.LSB)).toBe(2700);
  });
});
