// The tuning drum's movement: dragged under a thumb, a step for each notch that passes, and thrown, it runs on and
// slows to a stop on a notch. Pixels and seconds; drawn by ui/Drum.tsx.

/** The fastest a throw starts, px/s: a hard flick goes some way, not across the band. */
export const MAX_SPEED = 4000;
/** Slower than this it has stopped, px/s. */
const STOP_SPEED = 25;
/** How quickly it slows: a throw runs on for speed / DRAG pixels. */
const DRAG = 2.8;
/** How quickly it comes to rest on its notch. */
const REST = 20;
/** The end of a drag that says how fast it was thrown, ms. */
const THROW_MS = 90;
/** The longest a frame counts for, s (a page that was in the background). */
const FRAME_MAX = 0.1;

export interface Point {
  x: number;
  /** ms */
  t: number;
}

/** How fast it was going as the finger lifted (at `now`), px/s: 0 if the finger had stopped first. */
export function throwSpeed(pts: Point[], now: number): number {
  const last = pts[pts.length - 1];
  if (!last || now - last.t > THROW_MS) return 0;
  const first = pts.find((p) => last.t - p.t <= THROW_MS)!;
  const dt = (last.t - first.t) / 1000;
  if (dt <= 0) return 0;
  return Math.max(-MAX_SPEED, Math.min(MAX_SPEED, (last.x - first.x) / dt));
}

/** How far past a notch the next one takes over, of the way between: a little over half, so a still finger midway
 * doesn't step to and fro. */
const TAKE = 0.6;

/** The notches passed by `off` pixels, and what's left over: it's drawn that far off its notch, the one by the line.
 * (Dragged left, the scale's higher end comes under the line: steps up.) */
export function notches(off: number, notch: number): { steps: number; off: number } {
  const n = Math.sign(off) * Math.floor(Math.abs(off) / notch + 1 - TAKE);
  // (never −0)
  return { steps: -n || 0, off: off - n * notch };
}

/** A frame of it running on: how far it goes, and its speed after. */
export function run(speed: number, dt: number): { dx: number; speed: number } {
  const t = Math.max(0, Math.min(FRAME_MAX, dt));
  const next = speed * Math.exp(-DRAG * t);
  return { dx: speed * t, speed: Math.abs(next) < STOP_SPEED ? 0 : next };
}

/** A frame of it coming to rest on its notch. */
export function rest(off: number, dt: number): number {
  const next = off * Math.exp(-REST * Math.max(0, Math.min(FRAME_MAX, dt)));
  return Math.abs(next) < 0.5 ? 0 : next;
}
