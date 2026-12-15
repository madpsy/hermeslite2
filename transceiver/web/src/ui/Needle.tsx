// A meter's needle: a line from its pivot at an angle, drawn at that angle each frame (its ends worked out, so the
// browser draws a fresh antialiased line) as it moves to a new reading, linearly over `ms`. Not a CSS rotation: a
// rotated SVG group is drawn once into a layer and that turned, and a thin line turned so shows its steps.
import { useEffect, useLayoutEffect, useRef } from 'react';

/** The ends of a needle at `deg` (degrees from +x, anticlockwise on the screen) from `r0` to `r1` off the pivot. */
export function ends(cx: number, cy: number, deg: number, r0: number, r1: number): { x1: number; y1: number; x2: number; y2: number } {
  const a = (deg * Math.PI) / 180;
  const c = Math.cos(a);
  const s = -Math.sin(a);
  return { x1: cx + r0 * c, y1: cy + r0 * s, x2: cx + r1 * c, y2: cy + r1 * s };
}

export function Needle({ className, cx, cy, deg, r0, r1, ms }: { className: string; cx: number; cy: number; deg: number; r0: number; r1: number; ms: number }) {
  const line = useRef<SVGLineElement>(null);
  const k = useRef({ shown: deg, from: deg, to: deg, t0: 0, raf: 0 });
  const geo = useRef({ cx, cy, r0, r1 });
  geo.current = { cx, cy, r0, r1 };
  const put = (d: number) => {
    const el = line.current;
    if (!el) return;
    const g = geo.current;
    const e = ends(g.cx, g.cy, d, g.r0, g.r1);
    el.setAttribute('x1', e.x1.toFixed(2));
    el.setAttribute('y1', e.y1.toFixed(2));
    el.setAttribute('x2', e.x2.toFixed(2));
    el.setAttribute('y2', e.y2.toFixed(2));
  };
  useLayoutEffect(() => {
    const s = k.current;
    if (deg === s.to) {
      put(s.shown);
      return;
    }
    cancelAnimationFrame(s.raf);
    s.from = s.shown;
    s.to = deg;
    s.t0 = performance.now();
    if (ms <= 0) {
      s.shown = deg;
      put(deg);
      return;
    }
    const step = (now: number) => {
      const p = Math.min(1, Math.max(0, (now - s.t0) / ms));
      s.shown = s.from + (s.to - s.from) * p;
      put(s.shown);
      s.raf = p < 1 ? requestAnimationFrame(step) : 0;
    };
    s.raf = requestAnimationFrame(step);
  });
  useEffect(() => () => cancelAnimationFrame(k.current.raf), []);
  const e = ends(cx, cy, k.current.shown, r0, r1);
  return (
    <g className={className}>
      <line ref={line} x1={e.x1.toFixed(2)} y1={e.y1.toFixed(2)} x2={e.x2.toFixed(2)} y2={e.y2.toFixed(2)} />
    </g>
  );
}
