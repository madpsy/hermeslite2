import { describe, expect, it } from 'vitest';
import { CwSpeed, speedOf } from './cwspeed';

const MORSE: Record<string, string> = { C: '-.-.', Q: '--.-', T: '-', E: '.', S: '...', D: '-..', M: '--', '0': '-----', A: '.-', B: '-...', K: '-.-' };

/** CW at `wpm`, `pitch` Hz, 5 ms edges, in noise `noise` (rms) at 12 kHz; `weight` dits added to every key-down
 * and taken from the gap after it (a keyer's weighting). */
function cw(text: string, wpm: number, pitch = 600, noise = 0.01, weight = 0): Float32Array {
  const rate = 12000;
  const dit = 1.2 / wpm;
  const runs: [number, number][] = [[0, 20]];
  for (const word of text.split(' ')) {
    for (const ch of word) {
      for (const e of MORSE[ch]!) runs.push([1, (e === '.' ? 1 : 3) + weight], [0, 1 - weight]);
      runs.push([0, 2]);
    }
    runs.push([0, 4]);
  }
  const n = Math.round(runs.reduce((a, r) => a + r[1], 0) * dit * rate);
  const x = new Float32Array(n);
  let i = 0;
  let seed = 1;
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 2 - 1;
  for (const [on, d] of runs) {
    const len = Math.round(d * dit * rate);
    for (let k = 0; k < len && i < n; k++, i++) {
      const env = on ? Math.min(1, k / 60, (len - k) / 60) : 0;
      x[i] = 0.3 * env * Math.sin((2 * Math.PI * pitch * i) / rate) + noise * 1.7 * rnd();
    }
  }
  return x;
}

describe('CW speed from the keying', () => {
  for (const wpm of [12, 15, 20, 25, 30, 40]) {
    it(`${wpm} WPM`, () => {
      const s = new CwSpeed(12000);
      const x = cw('CQ TEST DE M0ABC M0ABC K', wpm);
      for (let o = 0; o < x.length; o += 1200) s.push(x.subarray(o, o + 1200), 600);
      expect(Math.abs(s.wpm() - wpm)).toBeLessThan(wpm * 0.08);
    });
  }

  it('in noise, and heavy keying (weighted: every key-down a third of a dit longer)', () => {
    const s = new CwSpeed(12000);
    const x = cw('CQ TEST DE M0ABC M0ABC K', 22, 600, 0.06, 0.33);
    for (let o = 0; o < x.length; o += 1200) s.push(x.subarray(o, o + 1200), 600);
    expect(Math.abs(s.wpm() - 22)).toBeLessThan(2.5);
  });

  it('nothing until there are dits and dahs both; a steady carrier is no speed', () => {
    expect(speedOf([60, 60, 60])).toBe(0);
    expect(speedOf(Array(10).fill(60))).toBe(0);
    expect(speedOf([60, 180, 60, 180, 60, 60, 180, 180])).toBe(20);
    // (every key-down 5 ms short: the same)
    expect(speedOf([55, 175, 55, 175, 55, 55, 175, 175])).toBe(20);
    // (noise after the signal ends, short key-downs of its own: left out)
    expect(speedOf([59, 179, 60, 178, 59, 180, 58, 179, 59, 180, 13, 13, 17, 13, 12, 14, 13, 33, 16, 22, 17, 12, 12, 15, 32, 24, 25])).toBe(20);
    const s = new CwSpeed(12000);
    const x = new Float32Array(12000 * 5).map((_, i) => 0.3 * Math.sin((2 * Math.PI * 600 * i) / 12000));
    s.push(x, 600);
    expect(s.wpm()).toBe(0);
  });

  it('how long since the last dit or dah: not told until the speed is known; static in the silence isn’t keying', () => {
    const s = new CwSpeed(12000);
    s.push(new Float32Array(12000), 600);
    expect(s.quietMs()).toBeNaN();
    const x = cw('CQ TEST DE M0ABC M0ABC K', 20, 600, 0.03);
    for (let o = 0; o < x.length; o += 1200) {
      s.push(x.subarray(o, o + 1200), 600);
      s.wpm();
    }
    // (the last gap: seven dits, less the edges)
    expect(s.ditMs()).toBeGreaterThan(50);
    expect(s.quietMs()).toBeGreaterThan(250);
    expect(s.quietMs()).toBeLessThan(550);
    const at = s.quietMs();
    s.push(cw('', 20, 600, 0.03).subarray(0, 12000), 600);
    expect(s.quietMs()).toBeGreaterThan(at + 900);
    // (the note no longer told: the time still goes by)
    s.push(new Float32Array(12000), 0);
    expect(s.quietMs()).toBeGreaterThan(at + 1900);
    s.reset();
    expect(s.quietMs()).toBeNaN();
  });
});
