// Frequency and time scales shared by the spectrum panes (panadapter.ts) and the spectrogram, so both read the same:
// ticks at 1, 2 or 5 × 10^k Hz with the major ones labelled in MHz, the band plan's segments in colour along the
// scale's foot (dimmed where this radio may not transmit), band names where they fit, and UTC ticks for time.

import { darkVar } from './theme';
import type { Band, Segment } from './bandplan';

/** (the scales go with the spectrum and the spectrogram: dark in the light theme too) */
const css = darkVar;

/** 1, 2 or 5 × 10^k: the smallest such step at least `min`. */
export function niceStep(min: number): number {
  const p = 10 ** Math.floor(Math.log10(min));
  for (const m of [1, 2, 5, 10]) if (m * p >= min) return m * p;
  return 10 * p;
}

export function formatHz(hz: number, step: number): string {
  const mhz = hz / 1e6;
  const decimals = Math.max(0, Math.min(6, Math.ceil(-Math.log10(step / 1e6) - 1e-9)));
  return mhz.toFixed(decimals);
}

export interface Tick {
  /** Its pixel (a line's centre: x + 0.5 drawn crisp). */
  x: number;
  hz: number;
  major: boolean;
}

/** The scale's ticks across `w` pixels from `first` Hz (the first pixel's left edge), `hzpp` a pixel: majors about
 * 90 px apart (labelled), minors between; and the major step. */
export function freqTicks(first: number, hzpp: number, w: number): { ticks: Tick[]; step: number } {
  const step = niceStep(hzpp * 90);
  const minor = step / (String(step).startsWith('2') ? 4 : 5);
  const last = first + w * hzpp;
  const ticks: Tick[] = [];
  for (let f = Math.ceil(first / minor) * minor; f <= last; f += minor) {
    ticks.push({ x: Math.round((f - first) / hzpp), hz: f, major: Math.abs(f / step - Math.round(f / step)) < 1e-6 });
  }
  return { ticks, step };
}

/** Draw the ticks down from `y0` (majors 6 px, minors 3, labels under the majors); `offsetAt` what a transverter adds
 * to the label; `inside`: a label at either end moved in to show whole (else centred on its tick, part cut off). */
export function drawFreqTicks(ctx: CanvasRenderingContext2D, first: number, hzpp: number, w: number, grid: string, offsetAt: (hz: number) => number = () => 0, y0 = 0, inside = false): void {
  const { ticks, step } = freqTicks(first, hzpp, w);
  ctx.strokeStyle = grid;
  ctx.fillStyle = css('--text-2');
  ctx.font = `500 11px "IBM Plex Mono", ui-monospace, monospace`;
  ctx.textAlign = 'center';
  ctx.textBaseline = 'top';
  for (const t of ticks) {
    const x = t.x + 0.5;
    ctx.beginPath();
    ctx.moveTo(x, y0);
    ctx.lineTo(x, y0 + (t.major ? 6 : 3));
    ctx.stroke();
    if (!t.major) continue;
    const text = formatHz(t.hz + offsetAt(t.hz), step);
    const half = inside ? ctx.measureText(text).width / 2 + 2 : 0;
    ctx.fillText(text, inside ? Math.max(half, Math.min(w - half, x)) : x, y0 + 8);
  }
  ctx.textBaseline = 'alphabetic';
}

/** A stretch of the strip: a segment's kind from pixel a to b, or a part of it no TX band covers (dim). */
export interface Strip {
  a: number;
  b: number;
  kind: Segment['kind'] | 'dim';
}

/** The band plan's strip across `w` pixels from `first` Hz: each segment in view, then the parts of them outside
 * every TX band (none given: nothing dimmed). */
export function segmentStrip(segments: Segment[], txBands: [number, number][], first: number, hzpp: number, w: number): Strip[] {
  const last = first + w * hzpp;
  const sx = (f: number) => (f - first) / hzpp;
  const out: Strip[] = [];
  const dim = (lo: number, hi: number) => {
    const a = Math.max(0, sx(lo));
    const b = Math.min(w, sx(hi));
    if (b > a) out.push({ a, b, kind: 'dim' });
  };
  for (const s of segments) {
    if (s.hi < first || s.lo > last) continue;
    const a = Math.max(0, sx(s.lo));
    const b = Math.min(w, sx(s.hi));
    out.push({ a, b: Math.max(a + 1, b), kind: s.kind });
    if (txBands.length) {
      let x = s.lo;
      for (const [lo, hi] of txBands) {
        if (hi <= x || lo >= s.hi) continue;
        if (lo > x) dim(x, lo);
        x = Math.max(x, hi);
      }
      if (x < s.hi) dim(x, s.hi);
    }
  }
  return out;
}

/** Draw the strip 3 px high with its bottom at `bottom` (the scale's foot: its height less 1). */
export function drawStrip(ctx: CanvasRenderingContext2D, strip: Strip[], bottom: number): void {
  for (const s of strip) {
    if (s.kind === 'dim') {
      ctx.fillStyle = css('--bg-1');
      ctx.globalAlpha = 0.65;
      ctx.fillRect(s.a, bottom - 3, s.b - s.a, 3);
      ctx.globalAlpha = 1;
    } else {
      ctx.fillStyle = css(`--seg-${s.kind}`);
      ctx.fillRect(s.a, bottom - 3, Math.max(1, s.b - s.a), 3);
    }
  }
}

export interface BandLabel {
  /** Its left edge and width, px; the band's own span in px. */
  x: number;
  w: number;
  a: number;
  b: number;
  text: string;
}

/** Each band in view named ("40 m") over its middle, where it fits: inside the band's span when that's wide enough,
 * else centred on it as long as it overlaps no label already placed (the wider bands placed first); `measure` a
 * text's width. */
export function bandLabels(bands: Band[], first: number, hzpp: number, w: number, measure: (s: string) => number): BandLabel[] {
  const last = first + w * hzpp;
  const sx = (f: number) => (f - first) / hzpp;
  const cands = bands
    .filter((b) => b.hi > first && b.lo < last)
    .map((b) => ({ a: sx(b.lo), b: sx(b.hi), text: `${b.name} m` }))
    .sort((p, q) => q.b - q.a - (p.b - p.a));
  const placed: BandLabel[] = [];
  for (const c of cands) {
    const tw = measure(c.text) + 6;
    const mid = (Math.max(0, c.a) + Math.min(w, c.b)) / 2;
    const x = Math.max(0, Math.min(w - tw, mid - tw / 2));
    if (placed.some((p) => x < p.x + p.w + 4 && p.x < x + tw + 4)) continue;
    placed.push({ x, w: tw, a: c.a, b: c.b, text: c.text });
  }
  return placed.sort((p, q) => p.x - q.x);
}

/** Steps for the time scale, seconds. */
const TIME_STEPS = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];

export interface TimeTick {
  /** UTC seconds. */
  t: number;
  major: boolean;
  label: string;
}

/** A UTC second as HH:MM, or HH:MM:SS when the step is under a minute. */
export function utcLabel(t: number, step: number): string {
  const d = new Date(t * 1000);
  const p = (n: number) => String(n).padStart(2, '0');
  const hm = `${p(d.getUTCHours())}:${p(d.getUTCMinutes())}`;
  return step < 60 ? `${hm}:${p(d.getUTCSeconds())}` : hm;
}

/** Ticks for seconds `t0..t1` at `pxPerS`: labelled majors at the smallest step at least `minPx` apart, minors at the
 * next step down (when they'd be 6 px apart at least). */
export function timeTicks(t0: number, t1: number, pxPerS: number, minPx = 48): { ticks: TimeTick[]; step: number } {
  const i = Math.max(0, TIME_STEPS.findIndex((s) => s * pxPerS >= minPx));
  const step = TIME_STEPS[TIME_STEPS.findIndex((s) => s * pxPerS >= minPx) < 0 ? TIME_STEPS.length - 1 : i]!;
  const minor = TIME_STEPS.slice(0, TIME_STEPS.indexOf(step)).reverse().find((s) => step % s === 0 && s * pxPerS >= 6);
  const ticks: TimeTick[] = [];
  const every = minor ?? step;
  for (let t = Math.ceil(t0 / every) * every; t <= t1; t += every) {
    const major = t % step === 0;
    ticks.push({ t, major, label: major ? utcLabel(t, step) : '' });
  }
  return { ticks, step };
}
