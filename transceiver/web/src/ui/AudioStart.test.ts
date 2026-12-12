import { describe, expect, it } from 'vitest';
import { audioWaits } from './AudioStart';

describe('the Start audio button', () => {
  it('shows while a receiver here has yet to be heard, and goes once it is', () => {
    expect(audioWaits(false, true, [1], {})).toBe(true);
    expect(audioWaits(true, true, [1], {})).toBe(false);
  });
  it('not without a radio or a receiver', () => {
    expect(audioWaits(false, false, [1], {})).toBe(false);
    expect(audioWaits(false, true, [], {})).toBe(false);
  });
  it('not when every receiver plays on the server computer, but when one still plays here', () => {
    expect(audioWaits(false, true, [1], { A: 'coreaudio:x' })).toBe(false);
    expect(audioWaits(false, true, [1, 2], { A: 'coreaudio:x' })).toBe(true);
  });
});
