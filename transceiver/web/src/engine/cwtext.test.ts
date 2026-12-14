import { describe, expect, it } from 'vitest';
import { append } from './cwtext';

describe('decoded CW', () => {
  it('appends, one space between words, the newest kept', () => {
    expect(append('', ' CQ ')).toBe('CQ ');
    expect(append('CQ ', ' DE  G4ABC')).toBe('CQ DE G4ABC');
    const long = append('', 'PARIS '.repeat(100), 50);
    expect(long.length).toBeLessThanOrEqual(50);
    expect(long.startsWith('PARIS')).toBe(true);
    expect(long.endsWith('PARIS ')).toBe(true);
  });
});
