// A period of I/Q to the audio its decoder takes: up to 12 kHz (a windowed-sinc filter, worked out whole, so it adds
// no delay), moved up from the slice's middle to where it was above the dial, and the real part: what a USB receiver
// on that dial would have given, at a level of its own.

/** The frame's samples (wire/meters.rs `skim`): I and Q, interleaved. */
export interface IqFrame {
  id: number;
  seq: number;
  gap: boolean;
  rate: number;
  /** The first sample's time at the antenna, ms since the epoch; NaN: not known. */
  utcMs: number;
  iq: Float32Array;
}

export const HLEN = 24;

export function channelOf(buf: ArrayBuffer): number {
  return new DataView(buf).getUint16(2, true);
}

export function parse(buf: ArrayBuffer): IqFrame | null {
  const dv = new DataView(buf);
  const hlen = buf.byteLength >= 2 ? dv.getUint8(1) : 0;
  if (hlen < HLEN || hlen > buf.byteLength) return null;
  const scale = dv.getFloat32(12, true);
  const ns = dv.getBigInt64(16, true);
  const n = (buf.byteLength - hlen) >> 2;
  const iq = new Float32Array(2 * n);
  for (let i = 0; i < iq.length; i++) iq[i] = dv.getInt16(hlen + 2 * i, true) * scale;
  return { id: dv.getUint16(2, true), seq: dv.getUint16(4, true), gap: !!(dv.getUint8(6) & 1), rate: dv.getUint32(8, true), utcMs: ns > 0n ? Number(ns / 1000n) / 1000 : NaN, iq };
}

const filters = new Map<string, Float32Array[]>();

/** The interpolator's phases: a Blackman-windowed sinc, cut half-way between the slice's edge and its image's. */
function phases(up: number, rate: number, half: number): Float32Array[] {
  const key = `${up}/${rate}/${half}`;
  const have = filters.get(key);
  if (have) return have;
  const fs = rate * up;
  const gap = rate - 2 * half;
  // (half the taps, in the input's samples; the window's transition is 5.5 / taps)
  const side = Math.max(4, Math.ceil((5.5 * rate) / gap / 2));
  const m = side * up;
  const fc = rate / 2 / fs;
  const out = Array.from({ length: up }, () => new Float32Array(2 * side));
  for (let ph = 0; ph < up; ph++) {
    // output sample n·up + ph, from inputs n − side + 1 .. n + side
    let sum = 0;
    for (let k = 0; k < 2 * side; k++) {
      const x = (side - 1 - k) * up + ph;
      const w = Math.abs(x) >= m ? 0 : 0.42 + 0.5 * Math.cos((Math.PI * x) / m) + 0.08 * Math.cos((2 * Math.PI * x) / m);
      out[ph]![k] = (x === 0 ? 1 : Math.sin(2 * Math.PI * fc * x) / (2 * Math.PI * fc * x)) * w;
      sum += out[ph]![k]!;
    }
    for (let k = 0; k < 2 * side; k++) out[ph]![k]! /= sum;
  }
  filters.set(key, out);
  return out;
}

/** The middle one of the 100 ms blocks' powers (a burst, or the part that never came, doesn't set the level). */
function power(iq: Float32Array, rate: number): number {
  const n = Math.max(1, Math.round(rate / 10)) * 2;
  const p: number[] = [];
  for (let i = 0; i + n <= iq.length; i += n) {
    let s = 0;
    for (let k = i; k < i + n; k++) s += iq[k]! * iq[k]!;
    if (s > 0) p.push(s / (n / 2));
  }
  p.sort((a, b) => a - b);
  return p[p.length >> 1] ?? 0;
}

/** The audio's level: 26 dB under full scale, so a strong station (or a burst) has room. */
export const LEVEL = 0.05;

/** `iq` (a whole period, at `rate`, its zero `offset` Hz above the dial, ±`half`) as 12 kHz audio. */
export function toAudio(iq: Float32Array, rate: number, offset: number, half: number): Float32Array {
  const up = 12000 / rate;
  const n = iq.length / 2;
  const out = new Float32Array(n * up);
  const p = power(iq, rate);
  if (!(p > 0)) return out;
  // (the real part of a signal has half its power)
  const g = LEVEL / Math.sqrt(p / 2);
  const ph = phases(up, rate, half);
  const taps = ph[0]!.length;
  const side = taps / 2;
  // (the mixer: a whole number of Hz, so it repeats every second)
  const cos = new Float32Array(12000);
  const sin = new Float32Array(12000);
  for (let i = 0; i < 12000; i++) {
    cos[i] = Math.cos((2 * Math.PI * i) / 12000) * g;
    sin[i] = Math.sin((2 * Math.PI * i) / 12000) * g;
  }
  let a = 0;
  for (let i = 0; i < n; i++) {
    const at = i - side + 1;
    const k0 = Math.max(0, -at);
    const k1 = Math.min(taps, n - at);
    for (let f = 0; f < up; f++) {
      const h = ph[f]!;
      let re = 0;
      let im = 0;
      for (let k = k0; k < k1; k++) {
        const c = h[k]!;
        const j = 2 * (at + k);
        re += c * iq[j]!;
        im += c * iq[j + 1]!;
      }
      const v = re * cos[a]! - im * sin[a]!;
      out[i * up + f] = v > 1 ? 1 : v < -1 ? -1 : v;
      a += offset;
      if (a >= 12000) a -= 12000;
    }
  }
  return out;
}
