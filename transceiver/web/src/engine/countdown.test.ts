import { describe, expect, it } from 'vitest';
import { countdownClass, fmtMS } from './countdown';

describe('the transmit countdown', () => {
  it('reads m:ss', () => {
    expect(fmtMS(0)).toBe('0:00');
    expect(fmtMS(9.9)).toBe('0:09');
    expect(fmtMS(600)).toBe('10:00');
    expect(fmtMS(3599)).toBe('59:59');
    expect(fmtMS(-3)).toBe('0:00');
    expect(fmtMS(NaN)).toBe('0:00');
  });
  it('turns orange at 20 s and red at 10 s', () => {
    expect(countdownClass(600)).toBe('');
    expect(countdownClass(20.5)).toBe('');
    expect(countdownClass(20)).toBe('soon');
    expect(countdownClass(10.5)).toBe('soon');
    expect(countdownClass(10)).toBe('now');
    expect(countdownClass(0)).toBe('now');
  });
});
