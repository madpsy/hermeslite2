import { describe, expect, it } from 'vitest';
import { Hold, HOLD_MS, needle, zeroDial } from './zerobeat';

describe('zero-beat', () => {
  it('holds a reading through the gaps, then lets it go', () => {
    const h = new Hold();
    expect(h.get(0)).toBeNull();
    h.update(42, 20, 1000);
    h.update(null, NaN, 1100); // a gap: no carrier
    expect(h.get(1500)).toEqual({ off: 42, db: 20, age: 0.25 });
    h.update(-8, 18, 1600);
    expect(h.get(1600)?.off).toBe(-8);
    expect(h.get(1600 + HOLD_MS + 1)).toBeNull();
    expect(h.get(1600)).toBeNull();
  });

  it('zero moves the dial by the offset; the needle is held at the scale ends', () => {
    expect(zeroDial(14_025_000, 37.4)).toBe(14_025_037);
    expect(zeroDial(7_030_000, -120.6)).toBe(7_029_879);
    expect(needle(125, 250)).toBe(0.5);
    expect(needle(-900, 250)).toBe(-1);
  });
});
