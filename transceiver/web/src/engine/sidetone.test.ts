import { describe, expect, it } from 'vitest';
import { runs } from './sidetone';

const dits = (t: string) => runs(t).reduce((n, [, d]) => n + d, 0);

describe('CW keyer timing (as the server, engine::cw)', () => {
  it('PARIS and a word space is 50 dits', () => {
    expect(dits('PARIS ')).toBe(50);
  });
  it('K is dah dit dah, then a character gap', () => {
    expect(runs('k')).toEqual([[true, 3], [false, 1], [true, 1], [false, 1], [true, 3], [false, 3]]);
  });
  it('a prosign runs its letters together', () => {
    expect(runs('<AR>').filter(([d]) => d).length).toBe(5);
    expect(dits('<AR>')).toBe(dits('+'));
  });
  it('skips characters without a code', () => {
    expect(runs('~')).toEqual([]);
  });
});
