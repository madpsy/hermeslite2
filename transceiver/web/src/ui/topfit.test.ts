import { describe, expect, it } from 'vitest';
import { LAST, steps } from './topfit';

describe('the top bar on a narrow window', () => {
  it('gives up no more than it must', () => {
    const tried: number[] = [];
    expect(steps((n) => (tried.push(n), n >= 2))).toBe(2);
    expect(tried).toEqual([0, 1, 2]);
    expect(steps(() => true)).toBe(0);
    expect(steps(() => false)).toBe(LAST);
  });
});
