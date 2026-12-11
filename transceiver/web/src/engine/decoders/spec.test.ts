import { describe, expect, it } from 'vitest';
import { clean, codecFor, ftSpec, onDial, RTTY_DEFAULT } from './spec';

describe('decoder specs', () => {
  it('are cleaned as they are loaded', () => {
    expect(clean({ kind: 'ft', opts: { mode: 'ft4', depth: 9 }, lossless: false, shown: true, win: { x: 1, y: 2, w: 500, h: 400 } })).toEqual({
      kind: 'ft',
      opts: { mode: 'ft4', depth: 3 },
      lossless: false,
      shown: true,
      win: { x: 1, y: 2, w: 500, h: 400 },
    });
    expect(clean({ kind: 'ft', opts: { mode: 'x' } })).toEqual({ kind: 'ft', opts: { mode: 'ft8', depth: 3 }, lossless: true });
    expect(clean({ kind: 'psk' })).toBeNull();
    // RTTY: its options checked, each on its own
    expect(clean({ kind: 'rtty' })).toEqual({ kind: 'rtty', opts: RTTY_DEFAULT, lossless: true });
    expect(clean({ kind: 'rtty', opts: { baud: 75, shift: 850, markHz: 2125, polarity: 'reverse', usos: false, afc: false } })?.opts).toEqual({ baud: 75, shift: 850, markHz: 2125, polarity: 'reverse', usos: false, afc: false });
    expect(clean({ kind: 'rtty', opts: { baud: 33, shift: -1, markHz: 'x', polarity: 'x' } })?.opts).toEqual(RTTY_DEFAULT);
    expect(clean('x')).toBeNull();
  });

  it('ask for lossless audio unless told not to, or it is already', () => {
    expect(codecFor('opus', ftSpec('ft8'))).toBe('pcm12');
    expect(codecFor('opus', { ...ftSpec('ft8'), lossless: false })).toBe('opus');
    expect(codecFor('pcm48', ftSpec('ft8'))).toBe('pcm48');
    expect(codecFor('opus', undefined)).toBe('opus');
  });

  it('know the usual dials', () => {
    expect(onDial('ft8', 14.0742e6)).toBe(14.074e6);
    expect(onDial('ft4', 14.074e6)).toBeNull();
  });
});
