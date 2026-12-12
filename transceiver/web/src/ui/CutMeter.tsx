// How far a stage turns the audio down, in its card (the de-esser, the compressor): a bar of the cut now with its peak
// held, and the last 8 seconds of it, hanging from 0 dB.

import { useEffect, useRef } from 'react';
import { CutHistory, STEPS } from '../engine/cuthist';
import { winOf } from './winof';

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();
const BAR = 12;
const GAP = 5;
const NUM = 58;

export function CutMeter({
  db,
  scale,
  step,
  limit,
  idle,
  label,
  title,
}: {
  /** The cut now, dB (≤ 0); null while it isn't running. */
  db: number | null;
  /** The deepest cut shown, dB, and the grid's spacing. */
  scale: number;
  step: number;
  /** The deepest it may cut (a dashed line), dB. */
  limit?: number;
  /** What to say when there's nothing to show yet. */
  idle: string;
  label: string;
  title: string;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const live = useRef({ db, scale, step, limit, idle });
  live.current = { db, scale, step, limit, idle };
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const win = winOf(c);
    const hist = new CutHistory();
    let raf = 0;
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const l = live.current;
      hist.tick(l.db, performance.now());
      const dpr = win.devicePixelRatio;
      const w = c.clientWidth;
      const h = c.clientHeight;
      if (c.width !== Math.round(w * dpr)) c.width = Math.round(w * dpr);
      if (c.height !== Math.round(h * dpr)) c.height = Math.round(h * dpr);
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, w, h);
      const on = l.db !== null;
      const part = (v: number) => Math.min(1, v / l.scale);
      const cut = css('--warn');
      const mono = css('--mono') || 'monospace';

      // The bar, its peak and the number.
      const bw = w - NUM;
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, bw, BAR);
      g.fillStyle = cut;
      g.fillRect(0, 0, part(hist.now) * bw, BAR);
      if (hist.peak > 0.05) {
        g.fillStyle = css('--text-1');
        g.fillRect(Math.min(bw - 2, part(hist.peak) * bw), 0, 2, BAR);
      }
      g.font = `500 11px ${mono}`;
      g.textBaseline = 'middle';
      g.textAlign = 'right';
      g.fillStyle = css(on ? '--text-1' : '--text-3');
      g.fillText(on ? `${hist.now < 0.05 ? '0.0' : `−${hist.now.toFixed(1)}`} dB` : '—', w, BAR / 2 + 1);

      // The history, down from 0.
      const top = BAR + GAP;
      const hh = h - top;
      const y = (v: number) => top + part(v) * hh;
      g.fillStyle = css('--bg-0');
      g.fillRect(0, top, w, hh);
      g.strokeStyle = css('--line-1');
      for (let v = l.step; v < l.scale; v += l.step) {
        g.beginPath();
        g.moveTo(0, Math.round(y(v)) + 0.5);
        g.lineTo(w, Math.round(y(v)) + 0.5);
        g.stroke();
      }
      const sw = w / STEPS;
      let any = false;
      g.fillStyle = cut;
      g.globalAlpha = on ? 0.75 : 0.35;
      g.beginPath(); // (one shape: the steps meet without seams)
      for (let i = 0; i < STEPS; i++) {
        const v = hist.past[i]!;
        if (Number.isNaN(v)) continue;
        any = true;
        // (a hairline at 0: it's running, and not cutting)
        g.rect(i * sw, top, sw + 0.3, Math.max(1, part(v) * hh));
      }
      g.fill();
      g.globalAlpha = 1;
      if (l.limit !== undefined && l.limit < l.scale) {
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
      for (let v = l.step; v < l.scale; v += l.step) {
        g.strokeText(`−${v}`, 3, y(v) - 6);
        g.fillText(`−${v}`, 3, y(v) - 6);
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
      className="cutmeter"
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={scale}
      aria-valuenow={db === null ? 0 : Math.min(scale, Math.max(0, Math.round(-db * 10) / 10))}
      aria-valuetext={db === null ? 'not running' : `${Math.max(0, -db).toFixed(1)} dB down`}
      title={title}
    />
  );
}
