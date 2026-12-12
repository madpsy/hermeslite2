import { describe, expect, it } from 'vitest';
import { TalkPower, talkText } from './talkpower';

const run = (p: TalkPower, db: number | null, t: number, ms: number) => {
  for (const end = t + ms; t < end; t += 66) p.tick(db, t);
  return t;
};

describe('the talk power', () => {
  it('is the average over the speech, its pauses left out', () => {
    const p = new TalkPower();
    expect(p.db).toBeNull();
    let t = run(p, -8, 0, 5000);
    expect(p.db).toBeCloseTo(-8, 5);
    t = run(p, -90, t, 20_000);
    expect(p.db).toBeCloseTo(-8, 5);
    run(p, -4, t, 20_000);
    expect(p.db).toBeCloseTo(-4, 1);
  });

  it('averages power, not decibels', () => {
    const p = new TalkPower();
    for (let i = 0; i < 1000; i++) p.tick(i % 2 ? 0 : -20, i * 66);
    expect(p.db).toBeGreaterThan(-3.3);
    expect(p.db).toBeLessThan(-2.6);
  });

  it('starts afresh with each over, keeping the last one’s figure until then', () => {
    const p = new TalkPower();
    const t = run(p, -3, 0, 5000);
    p.tick(null, t);
    expect(p.db).toBeCloseTo(-3, 5);
    run(p, -12, t + 5000, 1000);
    expect(p.db).toBeCloseTo(-12, 5);
  });

  it('says it as a share of the peak power', () => {
    expect(talkText(-3.0103)).toBe('50% (−3.0 dB)');
    expect(talkText(0)).toBe('100% (0.0 dB)');
  });
});
