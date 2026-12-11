import { describe, expect, it } from 'vitest';
import { settledNumber, typedNumber } from './controls';

describe('a typed number box', () => {
  it('uses what is typed once it is a whole number in range, and not before', () => {
    // Typing 25 into a 5–50 box: "2" is on the way (below 5), not clamped to 5; "25" is used.
    expect(typedNumber('2', 5, 50)).toBeNull();
    expect(typedNumber('25', 5, 50)).toBe(25);
    // Over the top while typing ("255"): not used, not clamped to 50 under the cursor.
    expect(typedNumber('255', 5, 50)).toBeNull();
    expect(typedNumber('', 5, 50)).toBeNull();
    expect(typedNumber('2.5', 5, 50)).toBeNull();
    expect(typedNumber(' 30 ', 5, 50)).toBe(30);
  });
  it('settles in range when left, or keeps the last value for nothing usable', () => {
    expect(settledNumber('2', 5, 50, 20)).toBe(5);
    expect(settledNumber('255', 5, 50, 20)).toBe(50);
    expect(settledNumber('', 5, 50, 20)).toBe(20);
    expect(settledNumber('abc', 5, 50, 20)).toBe(20);
    expect(settledNumber('17.6', 5, 50, 20)).toBe(18);
  });
});
