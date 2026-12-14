/** The TX status panel's short charts: power, SWR and the PA's temperature over the last 10 s of an over, cleared as
 * the next one starts (the last over's stay until then). A key-up shorter than `GAP_MS` (VOX between words) doesn't
 * end the over here: the charts go on. */

/** The span a chart shows, s. */
export const SPAN_S = 10;
/** Unkeyed this long or more: the next key-down starts afresh. */
export const GAP_MS = 2_000;

export interface TrendSample {
  /** Seconds since the over began. */
  t: number;
  pwr: number;
  /** NaN: no SWR to read (too little power). */
  swr: number;
  /** NaN: no reading. */
  temp: number;
  /** An amplifier's temperature (NaN: none). */
  amp: number;
}

export class Trend {
  samples: TrendSample[] = [];
  private t0 = 0;
  private keyed = false;
  /** When it was last keyed (ms); NaN: never. */
  private last = NaN;

  /** A status: `now` ms; samples only while keyed, and a key-down after a key-up of `GAP_MS` or more starts afresh. */
  push(now: number, keyed: boolean, pwr: number, swr: number, temp: number, amp = NaN): void {
    if (keyed && !this.keyed && !(now - this.last < GAP_MS)) {
      this.samples = [];
      this.t0 = now;
    }
    this.keyed = keyed;
    if (!keyed) return;
    this.last = now;

    const t = (now - this.t0) / 1000;
    this.samples.push({ t, pwr: Number.isFinite(pwr) ? Math.max(0, pwr) : 0, swr: Number.isFinite(swr) ? swr : NaN, temp: Number.isFinite(temp) && temp > 0 ? temp : NaN, amp: Number.isFinite(amp) && amp > 0 ? amp : NaN });
    // (one before the span stays, so the line reaches its left edge)
    const from = t - SPAN_S;
    let k = 0;
    while (k + 1 < this.samples.length && this.samples[k + 1]!.t <= from) k++;
    if (k > 0) this.samples.splice(0, k);
  }

  /** The over is still going at `now` ms: keyed, or unkeyed for less than `GAP_MS`. */
  live(now: number): boolean {
    return this.keyed || now - this.last < GAP_MS;
  }
}

/** The span on show: [0, 10] s until 10 s have passed, then the last 10 s. */
export function span(samples: TrendSample[]): [number, number] {
  const end = Math.max(SPAN_S, samples.length ? samples[samples.length - 1]!.t : 0);
  return [end - SPAN_S, end];
}

/** A chart's value range: from `lo` (or below, for values under it) to at least `hiMin`, padded a little at the top. */
export function range(values: number[], lo: number, hiMin: number): [number, number] {
  const v = values.filter(Number.isFinite);
  if (!v.length) return [lo, hiMin];
  const top = Math.max(hiMin, ...v);
  const bottom = Math.min(lo, ...v);
  return [bottom, top + (top - bottom) * 0.08];
}

/** The temperature's range: it moves slowly, so the readings' own span, at least 2 °C. */
export function tempRange(values: number[]): [number, number] {
  const v = values.filter(Number.isFinite);
  if (!v.length) return [20, 40];
  const lo = Math.min(...v);
  const hi = Math.max(...v);
  const mid = (lo + hi) / 2;
  const half = Math.max(1, (hi - lo) / 2 + 0.3);
  return [mid - half, mid + half];
}

/** An SVG polyline's points for `key` in a `w`×`h` box; a gap (NaN) splits it into runs. */
export function lines(samples: TrendSample[], key: 'pwr' | 'swr' | 'temp' | 'amp', w: number, h: number, y: [number, number]): string[] {
  const [a, b] = span(samples);
  const out: string[] = [];
  let run: string[] = [];
  for (const s of samples) {
    const v = s[key];
    if (!Number.isFinite(v)) {
      if (run.length) out.push(run.join(' '));
      run = [];
      continue;
    }
    const x = Math.max(0, ((s.t - a) / (b - a)) * w);
    const yy = h - ((v - y[0]) / (y[1] - y[0] || 1)) * h;
    run.push(`${x.toFixed(1)},${Math.max(0, Math.min(h, yy)).toFixed(1)}`);
  }
  if (run.length) out.push(run.join(' '));
  return out;
}
