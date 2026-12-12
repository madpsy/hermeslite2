// One figure as a bar with its peak held and its number (the mic's level, the harmonics added, the modulation, the talk
// power): where it should be shaded, where it's too much in red.

import { useEffect, useRef } from 'react';
import { winOf } from './winof';

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();
const HOLD_MS = 1500;

export interface ValueBarProps {
  name: string;
  /** Read every frame; null: nothing to show. */
  value: () => number | null;
  lo: number;
  hi: number;
  /** Where it should be (shaded). */
  zone?: [number, number];
  /** Past this it's too much (the bar red), and a line there. */
  most?: number;
  text: (v: number) => string;
  /** The figure is steady already: no fall of the bar's own, no peak. */
  plain?: boolean;
  title: string;
}

export function ValueBar({ name, value, lo, hi, zone, most, text, plain, title }: ValueBarProps) {
  const ref = useRef<HTMLCanvasElement>(null);
  const num = useRef<HTMLSpanElement>(null);
  const live = useRef({ value, lo, hi, zone, most, text, plain });
  live.current = { value, lo, hi, zone, most, text, plain };
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const win = winOf(c);
    let raf = 0;
    let shown = -Infinity;
    let peak = -Infinity;
    let peakAt = 0;
    let last = 0;
    const draw = (t: number) => {
      raf = win.requestAnimationFrame(draw);
      const l = live.current;
      const dpr = win.devicePixelRatio;
      const w = c.clientWidth;
      const h = c.clientHeight;
      if (c.width !== Math.round(w * dpr)) c.width = Math.round(w * dpr);
      if (c.height !== Math.round(h * dpr)) c.height = Math.round(h * dpr);
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      const x = (v: number) => ((Math.max(l.lo, Math.min(l.hi, v)) - l.lo) / (l.hi - l.lo)) * w;
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, w, h);
      const v = l.value();
      const dt = last ? t - last : 0;
      last = t;
      if (v === null || !Number.isFinite(v)) {
        shown = peak = -Infinity;
      } else {
        const fall = ((l.hi - l.lo) * dt) / 1500;
        shown = l.plain ? v : Math.max(v, shown - fall);
        if (v >= peak) [peak, peakAt] = [v, t];
        else if (t - peakAt > HOLD_MS) peak = Math.max(v, peak - fall / 2);
        g.fillStyle = css(l.most !== undefined && shown > l.most ? '--tx' : '--accent');
        g.globalAlpha = 0.85;
        g.fillRect(0, 2, x(shown), h - 4);
        g.globalAlpha = 1;
        if (!l.plain && peak > l.lo) {
          g.fillStyle = css('--text-1');
          g.fillRect(Math.max(0, Math.min(w - 2, x(peak))), 0, 2, h);
        }
      }
      if (l.zone) {
        // (over the bar: where it should reach)
        const [a, b] = [x(l.zone[0]), x(l.zone[1])];
        g.fillStyle = css('--seg-phone');
        g.globalAlpha = 0.3;
        g.fillRect(a, 0, b - a, h);
        g.globalAlpha = 1;
        g.fillRect(a, 0, 1, h);
        g.fillRect(b, 0, 1, h);
        g.fillRect(a, h - 2, b - a, 2);
      }
      if (l.most !== undefined && l.most < l.hi) {
        g.fillStyle = css('--warn');
        g.fillRect(Math.round(x(l.most)), 0, 1, h);
      }
      const s = v === null || !Number.isFinite(v) ? '—' : l.text(l.plain ? v : peak);
      if (num.current && num.current.textContent !== s) num.current.textContent = s;
    };
    raf = win.requestAnimationFrame(draw);
    return () => win.cancelAnimationFrame(raf);
  }, []);
  return (
    <div className="valbar" title={title}>
      <span className="st-l">{name}</span>
      <canvas ref={ref} role="img" aria-label={name} />
      <span className="st-v" ref={num}>
        —
      </span>
    </div>
  );
}
