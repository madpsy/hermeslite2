// The TX audio spectrum panel: the chain's output (filled, its peaks held) and the I/Q as sent (a line), as the TX
// status carries them (the server's FFTs: no audio stream). Not transmitting: the last trace stays, dimmed.

import { useEffect, useRef } from 'react';
import type { TxStatus } from '../wire/gen/control_pb';
import { decode, type SpecPoints } from '../engine/txspec';
import { SENT_COLOR } from './TxChain';
import { winOf } from './winof';

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

const F0 = 30;
const DB_LO = -100;

export function TxSpectrum({ st, lo, hi, maxHz }: { st: TxStatus | null | undefined; lo: number; hi: number; maxHz: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const out = st?.audioSpectrum;
  const sent = st?.audioSentSpectrum;
  const live = useRef({ out, sent, loHz: st?.audioSpectrumLoHz ?? 0, hiHz: st?.audioSpectrumHiHz ?? 0, lo, hi, maxHz });
  live.current = { out, sent, loHz: st?.audioSpectrumLoHz ?? 0, hiHz: st?.audioSpectrumHiHz ?? 0, lo, hi, maxHz };

  useEffect(() => {
    const win = winOf(ref.current);
    let raf = 0;
    // What's drawn: smoothed toward each status's points; the output's peaks held, falling 15 dB/s.
    let outS: SpecPoints | null = null;
    let sentS: SpecPoints | null = null;
    let peak: Float32Array | null = null;
    let seen: { out?: Uint8Array; sent?: Uint8Array } = {};
    let tOut: SpecPoints | null = null;
    let tSent: SpecPoints | null = null;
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
      const key = `${w}x${h}@${dpr}:${L.lo}:${L.hi}:${L.maxHz}`;
      const fresh = L.out !== seen.out || L.sent !== seen.sent;
      const nowFlowing = !!L.out?.length || !!L.sent?.length;
      // (nothing moving and nothing new: not drawn again)
      if (!fresh && key === size && nowFlowing === flowing && settle <= 0) return;
      if (fresh) {
        tOut = decode(L.out, L.loHz, L.hiHz);
        tSent = decode(L.sent, L.loHz, L.hiHz);
      }
      seen = { out: L.out, sent: L.sent };
      flowing = nowFlowing;
      size = key;
      if (flowing) {
        outS = follow(outS, tOut);
        // (the as-sent line only while on the air: gone when it stops, the output's kept)
        sentS = tSent ? follow(sentS, tSent) : null;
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
      const f1 = L.maxHz;
      const xf = (f: number) => (Math.log(f / F0) / Math.log(f1 / F0)) * w;
      const yd = (db: number) => h * (1 - (Math.max(DB_LO, Math.min(0, db)) - DB_LO) / -DB_LO);
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, w, h);
      g.fillStyle = 'rgba(80, 160, 255, 0.10)';
      const a = xf(Math.max(F0, L.lo));
      g.fillRect(a, 0, xf(Math.min(f1, L.hi)) - a, h);
      g.strokeStyle = 'rgba(255, 255, 255, 0.08)';
      g.fillStyle = css('--text-3') || '#888';
      g.font = '10px ' + (css('--mono') || 'monospace');
      g.lineWidth = 1;
      for (const f of [100, 200, 500, 1000, 2000, 3000, 5000, 10000]) {
        if (f >= f1) continue;
        const x = Math.round(xf(f)) + 0.5;
        g.beginPath();
        g.moveTo(x, 0);
        g.lineTo(x, h);
        g.stroke();
        g.fillText(f >= 1000 ? `${f / 1000}k` : String(f), x + 2, h - 3);
      }
      for (let d = -20; d > DB_LO; d -= 20) {
        const y = Math.round(yd(d)) + 0.5;
        g.beginPath();
        g.moveTo(0, y);
        g.lineTo(w, y);
        g.stroke();
        g.fillText(String(d), 2, y - 2);
      }
      const trace = (p: SpecPoints, db: Float32Array, color: string, fill: boolean) => {
        g.beginPath();
        let first = -1;
        let lastX = 0;
        for (let i = 0; i < db.length; i++) {
          const f = p.hz[i]!;
          if (f < F0 || f > f1) continue;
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
      g.fillStyle = oc;
      g.fillText('Out', w - 80, 12);
      g.fillStyle = SENT_COLOR;
      g.fillText('As sent', w - 50, 12);
      if (!flowing) {
        g.fillStyle = css('--text-3') || '#888';
        g.fillText(outS ? 'Idle: the last transmission' : 'Transmit or rehearse to see it', 30, 12);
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
        aria-label="The transmitted audio's spectrum: what the modulator gets, and the I/Q as sent"
        title="The transmitted audio's spectrum (the server's): what the modulator gets (green, its peaks held) and the I/Q as sent to the radio (blue, while on the air); dimmed while not transmitting"
      />
    </section>
  );
}
