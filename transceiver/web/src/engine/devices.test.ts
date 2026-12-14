import { describe, expect, it } from 'vitest';
import { looksVirtual, nameOf } from './devices';

describe('audio devices', () => {
  it('names a device, or the default', () => {
    const l = [{ id: 'a', label: 'BlackHole 2ch' }];
    expect(nameOf('a', l)).toBe('BlackHole 2ch');
    expect(nameOf('', l)).toBe('Default');
    expect(nameOf('gone', l)).toBe('Default');
  });
  it('spots virtual cables', () => {
    for (const n of ['BlackHole 2ch', 'CABLE Input (VB-Audio Virtual Cable)', 'Loopback Audio', 'Monitor of Null Sink']) expect(looksVirtual(n)).toBe(true);
    for (const n of ['MacBook Pro Microphone', 'USB Audio CODEC', 'Speakers (Realtek)']) expect(looksVirtual(n)).toBe(false);
  });
});
