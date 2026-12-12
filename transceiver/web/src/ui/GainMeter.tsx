// What a stage does to the level, in its card (the gate, the compressor, the leveller…): a bar of its gain now with the
// furthest it went held, and the last 8 seconds of it: cuts hang down from 0 dB, lifts stand up from it.

import { useEffect, useRef } from 'react';
import { GainHistory, STEPS } from '../engine/gainhist';
import { winOf } from './winof';

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();
const BAR = 12;
const GAP = 5;
const NUM = 58;
const signed = (v: number, d: number) => (Math.abs(v) < 0.5 * 10 ** -d ? (0).toFixed(d) : `${v < 0 ? '−' : '+'}${Math.abs(v).toFixed(d)}`);

export function GainMeter({
  db,
  lo,
  hi,
  step,
  limit,
  idle,
  label,
  title,
}: {
  /** The gain now, dB; null while it isn't running. */
  db: number | null;
  /** The scale, dB: from its deepest cut to its highest lift (either may be 0), and the grid's spacing. */
  lo: number;
  hi: number;
  step: number;
  /** The furthest it may go (a dashed line), dB. */
  limit?: number;
  /** What to say when there's nothing to show yet. */
  idle: string;
  label: string;
  title: string;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const live = useRef({ db, lo, hi, step, limit, idle });
  live.current = { db, lo, hi, step, limit, idle };
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const win = winOf(c);
    const hist = new GainHistory();
    let raf = 0;
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const l = live.current;
      const within = (v: number) => Math.max(l.lo, Math.min(l.hi, v));
      // (a cutter's lift, or a lifter's cut, is none)
      hist.tick(l.db === null ? null : l.hi === 0 ? Math.min(0, l.db) : l.lo === 0 ? Math.max(0, l.db) : l.db, performance.now());
      const dpr = win.devicePixelRatio;
      const w = c.clientWidth;
      const h = c.clientHeight;
      if (c.width !== Math.round(w * dpr)) c.width = Math.round(w * dpr);
      if (c.height !== Math.round(h * dpr)) c.height = Math.round(h * dpr);
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, w, h);
      const on = l.db !== null;
      const color = (v: number) => css(v < 0 ? '--warn' : '--seg-phone');
      const mono = css('--mono') || 'monospace';

      // The bar (from the left; one that goes both ways, from its 0), the furthest held, and the number.
      const bw = w - NUM;
      const x = (v: number) => (l.hi === 0 ? (within(v) / l.lo) * bw : ((within(v) - l.lo) / (l.hi - l.lo)) * bw);
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, bw, BAR);
      g.fillStyle = color(hist.now);
      g.fillRect(Math.min(x(0), x(hist.now)), 0, Math.abs(x(hist.now) - x(0)), BAR);
      if (Math.abs(hist.peak) > 0.05) {
        g.fillStyle = css('--text-1');
        g.fillRect(Math.max(0, Math.min(bw - 2, x(hist.peak))), 0, 2, BAR);
      }
      if (l.lo < 0 && l.hi > 0) {
        g.fillStyle = css('--text-3');
        g.fillRect(Math.round(x(0)), 0, 1, BAR);
      }
      g.font = `500 11px ${mono}`;
      g.textBaseline = 'middle';
      g.textAlign = 'right';
      g.fillStyle = css(on ? '--text-1' : '--text-3');
      g.fillText(on ? `${signed(hist.now, 1)} dB` : '—', w, BAR / 2 + 1);

      // The history, from 0.
      const top = BAR + GAP;
      const hh = h - top;
      const y = (v: number) => top + ((l.hi - within(v)) / (l.hi - l.lo)) * hh;
      g.fillStyle = css('--bg-0');
      g.fillRect(0, top, w, hh);
      const lines: number[] = [];
      for (let v = Math.ceil(l.lo / l.step) * l.step; v <= l.hi; v += l.step) if (v > l.lo && v < l.hi) lines.push(v);
      g.lineWidth = 1;
      for (const v of lines) {
        g.strokeStyle = css(v === 0 ? '--text-3' : '--line-1');
        g.beginPath();
        g.moveTo(0, Math.round(y(v)) + 0.5);
        g.lineTo(w, Math.round(y(v)) + 0.5);
        g.stroke();
      }
      const sw = w / STEPS;
      let any = false;
      g.globalAlpha = on ? 0.75 : 0.35;
      for (const cuts of [true, false]) {
        g.beginPath(); // (one shape: the steps meet without seams)
        for (let i = 0; i < STEPS; i++) {
          const v = hist.past[i]!;
          if (Number.isNaN(v) || (v < 0 || (v === 0 && l.hi === 0)) !== cuts) continue;
          any = true;
          // (a hairline at 0: it's running, and doing nothing)
          const [a, b] = [Math.min(y(0), y(v)), Math.max(y(0), y(v))];
          const hgt = Math.max(1, b - a);
          g.rect(i * sw, v > 0 || (v === 0 && !cuts) ? b - hgt : a, sw + 0.3, hgt);
        }
        g.fillStyle = color(cuts ? -1 : 1);
        g.fill();
      }
      g.globalAlpha = 1;
      if (l.limit !== undefined && l.limit > l.lo && l.limit < l.hi) {
        g.strokeStyle = css('--text-2');
        g.setLineDash([3, 3]);
        g.beginPath();
        g.moveTo(0, Math.round(y(l.limit)) + 0.5);
        g.lineTo(w, Math.round(y(l.limit)) + 0.5);
        g.stroke();
        g.setLineDash([]);
      }
      g.font = `400 9px ${mono}`;
      g.textAlign = 'left';
      // (readable over the bars)
      g.fillStyle = css('--text-1');
      g.strokeStyle = css('--bg-0');
      g.lineWidth = 3;
      g.lineJoin = 'round';
      for (const v of lines) {
        const ty = Math.max(top + 5, y(v) - 6);
        g.strokeText(signed(v, 0), 3, ty);
        g.fillText(signed(v, 0), 3, ty);
      }
      g.lineWidth = 1;
      if (!any) {
        g.font = `400 11px ${css('--sans') || 'sans-serif'}`;
        g.textAlign = 'center';
        g.fillStyle = css('--text-3');
        g.fillText(l.idle, w / 2, top + hh / 2);
      }
    };
    raf = win.requestAnimationFrame(draw);
    return () => win.cancelAnimationFrame(raf);
  }, []);
  return (
    <canvas
      ref={ref}
      className="gainmeter"
      role="meter"
      aria-label={label}
      aria-valuemin={lo}
      aria-valuemax={hi}
      aria-valuenow={db === null ? 0 : Math.min(hi, Math.max(lo, Math.round(db * 10) / 10))}
      aria-valuetext={db === null ? 'not running' : `${signed(db, 1)} dB`}
      title={title}
    />
  );
}
