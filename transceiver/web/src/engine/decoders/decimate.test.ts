import { describe, expect, it } from 'vitest';
import { Decimate4, decimate6, mono } from './decimate';

const tone = (hz: number, n: number, rate = 48000, from = 0) => Float32Array.from({ length: n }, (_, i) => Math.sin((2 * Math.PI * hz * (i + from)) / rate));
const rms = (x: Float32Array) => Math.sqrt(x.reduce((s, v) => s + v * v, 0) / x.length);

describe('48 kHz to 12 kHz', () => {
  it('keeps the audio band, takes out what would fold into it, and joins blocks without a seam', () => {
    const d = new Decimate4();
    const pass = d.process(tone(1500, 48000)).subarray(100);
    expect(rms(pass)).toBeCloseTo(Math.SQRT1_2, 2);
    const d2 = new Decimate4();
    const stop = d2.process(tone(9000, 48000)).subarray(100); // (would land on 3 kHz)
    expect(20 * Math.log10(rms(stop) / Math.SQRT1_2)).toBeLessThan(-70);
    // In odd-sized blocks: the same samples as in one go.
    const one = new Decimate4().process(tone(1000, 9600));
    const d3 = new Decimate4();
    const parts: number[] = [];
    for (let i = 0, k = 0; i < 9600; k++) {
      const n = Math.min(9600 - i, [7, 960, 13, 1001, 3][k % 5]!);
      parts.push(...d3.process(tone(1000, n, 48000, i)));
      i += n;
    }
    expect(parts.length).toBe(one.length);
    for (let i = 0; i < one.length; i++) expect(parts[i]).toBeCloseTo(one[i]!, 5);
  });

  it('to 8 kHz for RADE: its band kept (the signal 750-2250 Hz), what would fold onto it gone, blocks joined', () => {
    for (const hz of [300, 750, 1500, 2250, 2600]) {
      const pass = decimate6().process(tone(hz, 48000)).subarray(100);
      expect(Math.abs(20 * Math.log10(rms(pass) / Math.SQRT1_2))).toBeLessThan(0.05);
    }
    // (6.5 kHz lands on 1.5 kHz; 5.75 on 2.25)
    for (const hz of [5750, 6500, 9000, 12_000]) {
      const stop = decimate6().process(tone(hz, 48000)).subarray(100);
      expect(20 * Math.log10(rms(stop) / Math.SQRT1_2)).toBeLessThan(-70);
    }
    const one = decimate6().process(tone(1000, 9600));
    expect(one.length).toBe(1600);
    const d = decimate6();
    const parts: number[] = [];
    for (let i = 0, k = 0; i < 9600; k++) {
      const n = Math.min(9600 - i, [7, 960, 13, 1001, 5][k % 5]!);
      parts.push(...d.process(tone(1000, n, 48000, i)));
      i += n;
    }
    expect(parts.length).toBe(one.length);
    for (let i = 0; i < one.length; i++) expect(parts[i]).toBeCloseTo(one[i]!, 5);
  });

  it('mixes stereo to mono', () => {
    expect([...mono(Float32Array.from([1, 0, 0.5, 0.5]), 2)]).toEqual([0.5, 0.5]);
  });
});
