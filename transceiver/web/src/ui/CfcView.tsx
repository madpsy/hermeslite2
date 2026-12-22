// The CFC at work: at each frequency, the gain it applies now (filled), under the most its settings allow (the line):
// where the fill falls short the voice is loud there, and held; the post-EQ's curve dashed; the mic's spectrum behind.

import { useEffect, useRef } from 'react';
import * as G from '../engine/cfcgain';
import { spectra, type SpecSource } from './spectra';
import { winOf } from './winof';
import { forget, sizeOf } from '../engine/elsize';
import { themeNow } from '../engine/theme';

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

export function CfcView({
  points,
  preDb,
  eqDb,
  on,
  now,
  sources,
  idle,
}: {
  points: G.CfcPoint[];
  preDb: number;
  /** The post-EQ's overall gain, or null while it's off. */
  eqDb: number | null;
  on: boolean;
  /** TxStatus.cfc_gains while the chain runs, else null. */
  now: Uint8Array | null;
  sources: SpecSource[];
  idle: string;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const live = useRef({ points, preDb, eqDb, on, now, sources, idle });
  live.current = { points, preDb, eqDb, on, now, sources, idle };
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const win = winOf(c);
    const spec = spectra();
    let shown: Float32Array | null = null;
    let raf = 0;
    // (drawn only when something changes (a font loading too): the settings, its size, live audio, or the gains while the chain runs)
    let was = '';
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const l = live.current;
      const dpr = win.devicePixelRatio;
      const { w, h } = sizeOf(c);
      const key = `${w}|${h}|${dpr}|${c.ownerDocument.fonts?.status}|${themeNow()}|${JSON.stringify([l.points, l.preDb, l.eqDb, l.on, l.idle, l.sources])}`;
      if (!spec.poll(l.sources) && !l.now?.length && !shown && key === was) return;
      was = key;
      if (c.width !== Math.round(w * dpr)) c.width = Math.round(w * dpr);
      if (c.height !== Math.round(h * dpr)) c.height = Math.round(h * dpr);
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, w, h);
      const [lo, hi] = G.scale(l.points, l.preDb, l.eqDb);
      const y = (db: number) => ((hi - Math.max(lo, Math.min(hi, db))) / (hi - lo)) * h;
      spec(g, l.sources, w, h, (x) => G.fAt(x / w));
      g.font = `400 9px ${css('--mono') || 'monospace'}`;
      g.lineWidth = 1;
      for (let v = lo + 6; v < hi; v += 6) {
        g.strokeStyle = css(v === 0 ? '--text-3' : '--line-1');
        g.beginPath();
        g.moveTo(0, Math.round(y(v)) + 0.5);
        g.lineTo(w, Math.round(y(v)) + 0.5);
        g.stroke();
      }

      const n = l.now?.length ? G.gains(l.now) : null;
      if (!n) shown = null;
      else if (!shown || shown.length !== n.length) shown = n;
      else for (let i = 0; i < n.length; i++) shown[i] = 0.75 * shown[i]! + 0.25 * n[i]!;
      if (shown) {
        g.beginPath();
        g.moveTo(0, y(0));
        for (let i = 0; i < shown.length; i++) g.lineTo((i / (shown.length - 1)) * w, y(shown[i]!));
        g.lineTo(w, y(0));
        g.closePath();
        g.fillStyle = css('--seg-phone');
        g.globalAlpha = 0.5;
        g.fill();
        g.globalAlpha = 1;
      }
      const line = (f: (hz: number) => number) => {
        g.beginPath();
        for (let x = 0; x <= w; x += 2) g.lineTo(x, y(f(G.fAt(x / w))));
        g.stroke();
      };
      g.globalAlpha = l.on ? 1 : 0.45;
      if (l.eqDb !== null) {
        const eq = l.eqDb;
        g.strokeStyle = css('--warn');
        g.lineWidth = 1.5;
        g.setLineDash([5, 4]);
        line((hz) => eq + G.curve(l.points, hz, (p) => p.postEqDb));
        g.setLineDash([]);
      }
      g.strokeStyle = g.fillStyle = css('--accent');
      g.lineWidth = 2;
      line((hz) => l.preDb + G.curve(l.points, hz, (p) => p.compressDb));
      for (const p of l.points) {
        if (p.hz > G.F_HI) continue;
        g.beginPath();
        g.arc(G.xAt(p.hz) * w, y(l.preDb + p.compressDb), 3.5, 0, 7);
        g.fill();
      }
      g.globalAlpha = 1;
      // (the scales over it all, readable on the fill)
      g.strokeStyle = css('--bg-0');
      g.lineWidth = 3;
      g.lineJoin = 'round';
      g.fillStyle = css('--text-2');
      const put = (s: string, x: number, yy: number) => {
        g.strokeText(s, x, yy);
        g.fillText(s, x, yy);
      };
      for (let v = lo + 6; v < hi; v += 6) put(v > 0 ? `+${v}` : v < 0 ? `−${-v}` : '0 dB', 3, y(v) - 3);
      for (const [f, t] of [[100, '100'], [300, '300'], [1000, '1k'], [3000, '3k']] as const) put(t, G.xAt(f) * w + 2, h - 3);
      g.lineWidth = 1;
      if (!shown) {
        g.font = `400 11px ${css('--sans') || 'sans-serif'}`;
        g.textAlign = 'center';
        g.fillStyle = css('--text-3');
        g.fillText(l.idle, w / 2, 14);
        g.textAlign = 'left';
      }
    };
    raf = win.requestAnimationFrame(draw);
    return () => {
      win.cancelAnimationFrame(raf);
      forget(c);
    };
  }, []);
  return (
    <canvas
      ref={ref}
      className="cfcview"
      role="img"
      aria-label="CFC gain at each frequency"
      title="The gain the CFC applies at each frequency now (green), under the most you’ve set (the blue line: Pre-comp plus each point’s compression). Where the green falls short of the line, your voice is loud there and is being held: that’s the compression. Green up to the line everywhere: it’s only adding gain, so raise Pre-comp until it’s held in places. Dashed: the post-EQ. Behind: the mic"
    />
  );
}
