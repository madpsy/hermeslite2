// The TX audio spectrum panel: what goes into the chain (after the mic gain: before the processing, a line), its
// output (filled, its peaks held), and the I/Q as sent (a line, only while it isn't the output's: Level turned down,
// the SWR back-off, PureSignal's correction), as the TX status carries them (the server's FFTs: no audio stream).
// Not transmitting: the last traces stay, dimmed.

import { themeNow } from '../engine/theme';
import { useEffect, useRef } from 'react';
import type { TxStatus } from '../wire/gen/control_pb';
import { axisFor, decode, GRID_HZ, hzLabel, type SpecPoints } from '../engine/txspec';
import { SENT_COLOR } from './TxChain';
import { winOf } from './winof';

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

/** The scale's floor, dBFS: 60 dB under full scale (the chain's output peaks near the top; the noise floor below it
 * is left out). */
const DB_LO = -60;

export function TxSpectrum({ st, lo, hi }: { st: TxStatus | null | undefined; lo: number; hi: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const out = st?.audioSpectrum;
  const sent = st?.audioSentSpectrum;
  const inp = st?.audioInSpectrum;
  const live = useRef({ out, sent, inp, loHz: st?.audioSpectrumLoHz ?? 0, hiHz: st?.audioSpectrumHiHz ?? 0, lo, hi });
  live.current = { out, sent, inp, loHz: st?.audioSpectrumLoHz ?? 0, hiHz: st?.audioSpectrumHiHz ?? 0, lo, hi };

  useEffect(() => {
    const win = winOf(ref.current);
    let raf = 0;
    // What's drawn: smoothed toward each status's points; the output's peaks held, falling 15 dB/s.
    let outS: SpecPoints | null = null;
    let sentS: SpecPoints | null = null;
    let inS: SpecPoints | null = null;
    let peak: Float32Array | null = null;
    let seen: { out?: Uint8Array; sent?: Uint8Array; inp?: Uint8Array } = {};
    let tOut: SpecPoints | null = null;
    let tSent: SpecPoints | null = null;
    let tIn: SpecPoints | null = null;
    let flowing = false;
    let size = '';
    let last = performance.now();
    let settle = 0;
    const follow = (into: SpecPoints | null, to: SpecPoints | null): SpecPoints | null => {
      if (!to) return into;
      if (!into || into.db.length !== to.db.length) return { hz: to.hz, db: Float32Array.from(to.db) };
      for (let i = 0; i < to.db.length; i++) into.db[i] = into.db[i]! + 0.5 * (to.db[i]! - into.db[i]!);
      into.hz = to.hz;
      return into;
    };
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const c = ref.current;
      if (!c) return;
      const L = live.current;
      const now = performance.now();
      const dt = Math.min(0.2, (now - last) / 1000);
      last = now;
      const w = c.clientWidth;
      const h = c.clientHeight;
      const dpr = win.devicePixelRatio;
      const key = `${w}x${h}@${dpr}:${L.lo}:${L.hi}:${themeNow()}`;
      const fresh = L.out !== seen.out || L.sent !== seen.sent || L.inp !== seen.inp;
      const nowFlowing = !!L.out?.length || !!L.sent?.length || !!L.inp?.length;
      // (nothing moving and nothing new: not drawn again)
      if (!fresh && key === size && nowFlowing === flowing && settle <= 0) return;
      if (fresh) {
        tOut = decode(L.out, L.loHz, L.hiHz);
        tSent = decode(L.sent, L.loHz, L.hiHz);
        tIn = decode(L.inp, L.loHz, L.hiHz);
      }
      seen = { out: L.out, sent: L.sent, inp: L.inp };
      flowing = nowFlowing;
      size = key;
      if (flowing) {
        outS = follow(outS, tOut);
        // (the as-sent line only while on the air: gone when it stops, the output's kept)
        sentS = tSent ? follow(sentS, tSent) : null;
        inS = follow(inS, tIn);
        if (outS && tOut) {
          if (!peak || peak.length !== outS.db.length) peak = Float32Array.from(outS.db);
          for (let i = 0; i < outS.db.length; i++) peak[i] = Math.max(outS.db[i]!, peak[i]! - 15 * dt);
        }
        settle = 0.5;
      } else settle -= dt;

      if (c.width !== Math.round(w * dpr)) c.width = Math.round(w * dpr);
      if (c.height !== Math.round(h * dpr)) c.height = Math.round(h * dpr);
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      // (the passband's span, a little either side)
      const [f0, f1] = axisFor(L.lo, L.hi);
      const xf = (f: number) => (Math.log(f / f0) / Math.log(f1 / f0)) * w;
      const yd = (db: number) => h * (1 - (Math.max(DB_LO, Math.min(0, db)) - DB_LO) / -DB_LO);
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, w, h);
      g.fillStyle = 'rgba(80, 160, 255, 0.10)';
      const a = xf(Math.max(f0, L.lo));
      g.fillRect(a, 0, xf(Math.min(f1, L.hi)) - a, h);
      g.strokeStyle = css('--grid-1');
      g.fillStyle = css('--text-3') || '#888';
      g.font = '10px ' + (css('--mono') || 'monospace');
      g.lineWidth = 1;
      for (const f of GRID_HZ) {
        if (f <= f0 || f >= f1) continue;
        const x = Math.round(xf(f)) + 0.5;
        g.beginPath();
        g.moveTo(x, 0);
        g.lineTo(x, h);
        g.stroke();
      }
      // Labels: the passband's edges first (the low one right of its line, the high one left of it), then the grid's
      // where they fit, each clear of the others and inside the graph.
      const taken: [number, number][] = [];
      const label = (f: number, side: 'right' | 'left', color: string) => {
        const t = hzLabel(f);
        const tw = g.measureText(t).width;
        const x = xf(f);
        let a = side === 'right' ? x + 2 : x - 2 - tw;
        if (a + tw > w - 2) a = x - 2 - tw;
        if (a < 2) a = x + 2;
        if (a < 2 || a + tw > w - 2 || taken.some(([p, q]) => a < q + 5 && a + tw > p - 5)) return;
        taken.push([a, a + tw]);
        g.fillStyle = color;
        g.fillText(t, a, h - 3);
      };
      const edge = 'rgba(120, 180, 255, 0.85)';
      if (L.lo > f0) label(L.lo, 'right', edge);
      if (L.hi < f1) label(L.hi, 'left', edge);
      for (const f of GRID_HZ) if (f > f0 && f < f1 && f !== L.lo && f !== L.hi) label(f, 'right', css('--text-3') || '#888');
      g.fillStyle = css('--text-3') || '#888';
      for (let d = -10; d > DB_LO; d -= 10) {
        const y = Math.round(yd(d)) + 0.5;
        g.beginPath();
        g.moveTo(0, y);
        g.lineTo(w, y);
        g.stroke();
        if (d % 20 === 0) g.fillText(String(d), 2, y - 2);
      }
      const trace = (p: SpecPoints, db: Float32Array, color: string, fill: boolean) => {
        g.beginPath();
        let first = -1;
        let lastX = 0;
        for (let i = 0; i < db.length; i++) {
          const f = p.hz[i]!;
          if (f < f0 || f > f1) continue;
          const x = xf(f);
          const y = yd(db[i]!);
          if (first < 0) {
            first = x;
            g.moveTo(x, y);
          } else g.lineTo(x, y);
          lastX = x;
        }
        if (first < 0) return;
        if (fill) {
          g.lineTo(lastX, h);
          g.lineTo(first, h);
          g.closePath();
          g.globalAlpha *= 0.25;
          g.fillStyle = color;
          g.fill();
          g.globalAlpha /= 0.25;
        } else {
          g.strokeStyle = color;
          g.stroke();
        }
      };
      // (not transmitting: the last trace, dimmed)
      g.globalAlpha = flowing ? 1 : 0.35;
      const oc = css('--seg-phone') || '#5c5';
      const ic = css('--text-2') || '#aaa';
      if (inS) trace(inS, inS.db, ic, false);
      if (outS) {
        trace(outS, outS.db, oc, true);
        if (peak) {
          g.globalAlpha *= 0.7;
          trace(outS, peak, oc, false);
          g.globalAlpha /= 0.7;
        }
      }
      if (sentS) {
        g.lineWidth = 1.5;
        trace(sentS, sentS.db, SENT_COLOR, false);
        g.lineWidth = 1;
      }
      g.globalAlpha = 1;
      // (the key, right-aligned: As sent only while it's drawn)
      let kx = w - 6;
      for (const [t, col] of [...(sentS ? [['As sent', SENT_COLOR]] : []), ['Out', oc], ['In', ic]] as [string, string][]) {
        kx -= g.measureText(t).width;
        g.fillStyle = col;
        g.fillText(t, kx, 12);
        kx -= 8;
      }
      if (!flowing) {
        g.fillStyle = css('--text-3') || '#888';
        g.fillText('Idle', 30, 12);
      }
    };
    raf = win.requestAnimationFrame(draw);
    return () => win.cancelAnimationFrame(raf);
  }, []);

  return (
    <section className="txpanel txp" aria-label="TX audio spectrum">
      <canvas
        ref={ref}
        className="txspec"
        aria-label="The transmitted audio's spectrum: before the processing, after it, and the I/Q as sent"
        title="The transmitted audio's spectrum (the server's): In, what goes into the processing (after the mic gain; grey); Out, what the modulator gets (green, its peaks held); As sent, the I/Q sent to the radio (blue, on the air, only while it differs from Out: Level turned down, the SWR back-off or PureSignal's correction); dimmed while not transmitting"
      />
    </section>
  );
}
