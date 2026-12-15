// The live audio spectra behind a graph of filters (the EQs', the TX passband's): each source smoothed and filled,
// on the graph's own frequency axis, 0 to −100 dBFS over its height.

/** A live audio spectrum to draw: n/2 bins of 48000/n Hz, dBFS. */
export interface SpecSource {
  label: string;
  /** A CSS colour variable, e.g. --text-2. */
  color: string;
  /** Fill `out`; false when there is nothing to show (no audio). */
  read: (out: Float32Array) => boolean;
}

const BINS = 2048; // 4096-point analysers
const BIN_HZ = 48000 / 4096;
const TOP = 0;
const BOTTOM = -100;
const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

/** The loudest bin (dBFS) between two frequencies: what one step across the graph shows. */
export function loudest(db: Float32Array, f0: number, f1: number): number {
  let v = -200;
  for (let i = Math.max(1, Math.floor(f0 / BIN_HZ)); i <= Math.min(db.length - 1, Math.ceil(f1 / BIN_HZ)); i++) v = Math.max(v, db[i]!);
  return v;
}

/** One step of a bin's smoothing: up fast, down slower. */
export const settle = (was: number, now: number): number => (now > was ? 0.6 * now + 0.4 * was : 0.15 * now + 0.85 * was);

/** Draws `sources` into `ctx` (CSS px, `w` × `h`); `f` gives the frequency at x. Make one for each graph: it keeps the
 * smoothing. `poll` first, once a frame, reads the sources and says whether there's anything new to draw: one with
 * audio, or one whose audio has just stopped (its trace to take away); with nothing new, the graph needn't redraw. */
export interface Spectra {
  (ctx: CanvasRenderingContext2D, sources: SpecSource[], w: number, h: number, f: (x: number) => number): void;
  poll(sources: SpecSource[]): boolean;
}

export function spectra(): Spectra {
  const buf = new Float32Array(BINS);
  const smooth: Float32Array[] = [];
  /** Each source with audio at the last poll; null: not polled since the last draw (the draw reads them itself). */
  let had: boolean[] = [];
  let polled: boolean[] | null = null;
  const read = (sources: SpecSource[]): boolean[] =>
    sources.map((src, k) => {
      if (!src.read(buf)) return false;
      const sm = (smooth[k] ??= new Float32Array(BINS).fill(-120));
      for (let i = 0; i < BINS; i++) sm[i] = settle(sm[i]!, buf[i]!);
      return true;
    });
  const draw = (ctx: CanvasRenderingContext2D, sources: SpecSource[], w: number, h: number, f: (x: number) => number) => {
    const on = polled ?? read(sources);
    polled = null;
    ctx.lineWidth = 1;
    sources.forEach((src, k) => {
      if (!on[k]) return;
      const sm = smooth[k]!;
      ctx.beginPath();
      ctx.moveTo(0, h);
      for (let px = 0; px <= w; px += 2) ctx.lineTo(px, Math.min(h, ((TOP - loudest(sm, f(px - 1), f(px + 1))) / (TOP - BOTTOM)) * h));
      ctx.lineTo(w, h);
      ctx.closePath();
      const col = css(src.color) || '#888';
      ctx.fillStyle = col;
      ctx.globalAlpha = 0.18;
      ctx.fill();
      ctx.globalAlpha = 0.7;
      ctx.strokeStyle = col;
      ctx.stroke();
      ctx.globalAlpha = 1;
    });
  };
  draw.poll = (sources: SpecSource[]): boolean => {
    const on = read(sources);
    const news = on.some(Boolean) || had.some(Boolean);
    had = on;
    polled = on;
    return news;
  };
  return draw;
}
