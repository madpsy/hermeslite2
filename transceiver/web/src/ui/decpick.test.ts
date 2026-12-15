import { describe, expect, it } from 'vitest';
import { pickedClass } from './decpick';

describe('the decode clicked', () => {
  it('is marked; a double-click flashes it, and each one restarts the flash', () => {
    expect(pickedClass(null, 7)).toBe('');
    expect(pickedClass({ id: 8, n: 0 }, 7)).toBe('');
    expect(pickedClass({ id: 7, n: 0 }, 7)).toBe(' dec-picked');
    expect(pickedClass({ id: 7, n: 1 }, 7)).toBe(' dec-picked dec-fired1');
    expect(pickedClass({ id: 7, n: 2 }, 7)).toBe(' dec-picked dec-fired0');
  });
});
