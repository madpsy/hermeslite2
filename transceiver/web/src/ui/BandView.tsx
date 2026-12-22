// The band a stage works on, shaded on the live audio's spectrum (the de-esser's crossover, the bass enhancer's and the
// exciter's tuning): dragged to set it.

import { useEffect, useRef } from 'react';
import { spectra, type SpecSource } from './spectra';
import { winOf } from './winof';
import { forget, sizeOf } from '../engine/elsize';
import { themeNow } from '../engine/theme';

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();
const F0 = 50;
const F1 = 10_000;
const fAt = (x: number) => F0 * (F1 / F0) ** Math.min(1, Math.max(0, x));
const xAt = (f: number) => Math.log(Math.max(F0, f) / F0) / Math.log(F1 / F0);

export function BandView({
  sources,
  hz,
  side,
  min,
  max,
  step,
  set,
  on,
  label,
  title,
}: {
  sources: SpecSource[];
  /** The band's edge, and which side of it is worked on. */
  hz: number;
  side: 'below' | 'above';
  min: number;
  max: number;
  step: number;
  set: (hz: number) => void;
  on: boolean;
  label: string;
  title: string;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const live = useRef({ sources, hz, side, on });
  live.current = { sources, hz, side, on };
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const win = winOf(c);
    const spec = spectra();
    let raf = 0;
    // (drawn only when something changes (a font loading too): the setting, its size, or live audio)
    let was = '';
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const l = live.current;
      const dpr = win.devicePixelRatio;
      const { w, h } = sizeOf(c);
      const key = `${w}|${h}|${dpr}|${c.ownerDocument.fonts?.status}|${themeNow()}|${JSON.stringify([l.hz, l.side, l.on, l.sources])}`;
      if (!spec.poll(l.sources) && key === was) return;
      was = key;
      if (c.width !== Math.round(w * dpr)) c.width = Math.round(w * dpr);
      if (c.height !== Math.round(h * dpr)) c.height = Math.round(h * dpr);
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, w, h);
      const x = Math.round(xAt(l.hz) * w);
      g.fillStyle = css('--accent');
      g.globalAlpha = l.on ? 0.2 : 0.08;
      if (l.side === 'below') g.fillRect(0, 0, x, h);
      else g.fillRect(x, 0, w - x, h);
      g.globalAlpha = 1;
      spec(g, l.sources, w, h, (px) => fAt(px / w));
      g.fillStyle = css('--text-1');
      g.fillRect(x - 1, 0, 2, h);
      g.font = `400 9px ${css('--mono') || 'monospace'}`;
      g.textBaseline = 'alphabetic';
      g.fillStyle = css('--text-3');
      for (const [f, t] of [[100, '100'], [300, '300'], [1000, '1k'], [3000, '3k']] as const) g.fillText(t, xAt(f) * w + 2, h - 3);
    };
    raf = win.requestAnimationFrame(draw);
    return () => {
      win.cancelAnimationFrame(raf);
      forget(c);
    };
  }, []);
  const pick = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    const f = Math.max(min, Math.min(max, Math.round(fAt((e.clientX - r.left) / r.width) / step) * step));
    if (f !== hz) set(f);
  };
  return (
    <canvas
      ref={ref}
      className="bandview"
      role="slider"
      aria-label={label}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={hz}
      aria-valuetext={`${hz} Hz`}
      title={title}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        pick(e);
      }}
      onPointerMove={(e) => e.buttons && pick(e)}
    />
  );
}
