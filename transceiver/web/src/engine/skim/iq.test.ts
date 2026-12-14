import { describe, expect, it } from 'vitest';
import { LEVEL, parse, toAudio } from './iq';
import { MODES } from './modes';

/** The power at `hz` in 12 kHz audio, over whole seconds, as an amplitude. */
function tone(x: Float32Array, hz: number, from: number, secs: number): { amp: number; phase: number } {
  let re = 0;
  let im = 0;
  const n = secs * 12000;
  for (let i = from; i < from + n; i++) {
    re += x[i]! * Math.cos((2 * Math.PI * hz * i) / 12000);
    im += x[i]! * Math.sin((2 * Math.PI * hz * i) / 12000);
  }
  return { amp: (2 * Math.hypot(re, im)) / n, phase: Math.atan2(-im, re) };
}

describe('I/Q to audio', () => {
  for (const m of MODES.filter((x) => x.id !== 'ft4')) {
    it(`${m.name}: a signal is where it was above the dial, at its time, and nowhere else`, () => {
      const edge = m.id === 'wspr' ? 110 : 1550;
      for (const d of [-edge, -20, edge]) {
        const hz = m.offset + d;
        const n = m.rate * 4;
        const iq = new Float32Array(2 * n);
        for (let i = 0; i < n; i++) {
          const a = (2 * Math.PI * d * i) / m.rate + 0.7;
          iq[2 * i] = 1e-5 * Math.cos(a);
          iq[2 * i + 1] = 1e-5 * Math.sin(a);
        }
        const x = toAudio(iq, m.rate, m.offset, m.half);
        expect(x.length).toBe(48000);
        const got = tone(x, hz, 12000, 2);
        // (its power set to LEVEL's, its phase what it was: no delay)
        expect(got.amp).toBeCloseTo(LEVEL * Math.SQRT2, 3);
        expect(got.phase).toBeCloseTo(0.7, 2);
        // the images of it, a slice's width away: 70 dB down
        for (const k of [-1, 1]) {
          const im = hz + k * m.rate;
          if (Math.abs(im) < 6000) expect(tone(x, Math.abs(im), 12000, 2).amp).toBeLessThan(got.amp / 3000);
        }
      }
    });
  }

  it('a burst, or a part that never came, does not set the level', () => {
    const n = 4000 * 15;
    const iq = new Float32Array(2 * n);
    // (the first third missing, then noise, then a second of something 40 dB over it)
    let s = 1;
    const r = () => ((s = (s * 48271) % 2147483647) / 2147483647 - 0.5) * 1e-4;
    for (let i = 4000 * 5; i < n; i++) {
      const g = i >= 4000 * 13 && i < 4000 * 14 ? 100 : 1;
      iq[2 * i] = r() * g;
      iq[2 * i + 1] = r() * g;
    }
    const x = toAudio(iq, 4000, 1650, 1700);
    let p = 0;
    for (let i = 12000 * 7; i < 12000 * 11; i++) p += x[i]! * x[i]!;
    expect(Math.sqrt(p / 48000)).toBeGreaterThan(LEVEL * 0.9);
    expect(Math.sqrt(p / 48000)).toBeLessThan(LEVEL * 1.1);
    expect(x.every((v) => Math.abs(v) <= 1)).toBe(true);
  });

  it('nothing: silence', () => {
    expect(toAudio(new Float32Array(8000), 4000, 1650, 1700).every((v) => v === 0)).toBe(true);
  });

  it("reads the server's frame", () => {
    // (as wire/meters.rs's test writes it)
    const b = new ArrayBuffer(32);
    const d = new DataView(b);
    [0x24, 24, 1, 2, 7, 0, 1, 0, 0xa0, 0x0f, 0, 0].forEach((v, i) => d.setUint8(i, v));
    d.setFloat32(12, 2e-6 / 32767, true);
    d.setBigInt64(16, 1_797_076_800_123_456_789n, true);
    [16384, -32767, 0, 8192].forEach((v, i) => d.setInt16(24 + 2 * i, v, true));
    const f = parse(b)!;
    expect([f.id, f.seq, f.gap, f.rate]).toEqual([513, 7, true, 4000]);
    expect(f.utcMs).toBeCloseTo(1_797_076_800_123.456, 2);
    expect([...f.iq].map((v) => +(v * 1e6).toFixed(3))).toEqual([1, -2, 0, 0.5]);
    expect(parse(b.slice(0, 10))).toBeNull();
  });
});
