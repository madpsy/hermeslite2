import { describe, expect, it } from 'vitest';
import { NO_PACE, Pace, paceText } from './pace';

describe('a decoder keeping up', () => {
  it('says nothing while it does', () => {
    const p = new Pace(15_000);
    expect(p.get()).toBe(NO_PACE);
    p.took(0, 2000);
    expect(paceText(p.get(), 'FT8', 15_000, 3)).toBeNull();
  });
  it('says what it takes and what it dropped, and what to try', () => {
    const p = new Pace(7500);
    p.took(0, 8000);
    p.dropped(7500);
    expect(paceText(p.get(), 'FT4', 7500, 3)).toBe('FT4 decoding is falling behind: 8.0 s of its 7.5 s; 1 cycle dropped in 10 minutes. Try depth 2.');
    const q = new Pace(120_000);
    for (let i = 0; i < 3; i++) q.took(i * 120_000, 100_000);
    expect(paceText(q.get(), 'WSPR', 120_000, 1)).toBe('WSPR decoding takes 100.0 s of its 120 s: close to falling behind. Try fewer decoders at once.');
  });
  it('drops older than ten minutes are forgotten', () => {
    const p = new Pace(15_000);
    p.dropped(0);
    for (let i = 1; i <= 41; i++) p.took(i * 15_000, 100);
    expect(p.get()).toMatchObject({ level: 'ok', dropped: 0 });
  });
});
