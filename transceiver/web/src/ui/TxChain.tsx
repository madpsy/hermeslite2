// The Transmit audio window's views of the chain at work: the strip (every stage in the order the audio meets it,
// its switch and a bar of what it's doing now: a level, a cut or a lift), and the analyser (the mic going in
// against what the modulator gets, with the output's peaks held).

import { winOf } from './winof';
import { useEffect, useRef } from 'react';
import type { TxAudio, TxStatus } from '../wire/gen/control_pb';

type Kind = 'level' | 'cut' | 'lift';

export interface StageDef {
  id: string;
  label: string;
  kind: Kind;
  /** The bar's full scale: the level's floor (dBFS), or the largest cut or lift (dB, positive). */
  scale: number;
  value: (st: TxStatus) => number;
  /** On (null: always in the chain). */
  on: (a: TxAudio) => boolean | null;
  /** What to send to switch it. */
  toggle?: (a: TxAudio, v: boolean) => Partial<TxAudio>;
  /** A word for the bar instead of the number (the gate: open). */
  word?: (st: TxStatus) => string | null;
  title: string;
}

export const STAGES: StageDef[] = [
  { id: 'mic', label: 'Mic', kind: 'level', scale: -40, value: (s) => s.micDbfs, on: () => null, title: 'The mic after the mic gain, peak dBFS: near −10 is right' },
  {
    id: 'nr',
    label: 'NR',
    kind: 'cut',
    scale: 30,
    value: (s) => s.inputNrDb,
    on: (a) => a.inputNrOn ?? true,
    toggle: (_, v) => ({ inputNrOn: v }),
    title: 'Input NR: the room’s noise taken out of the mic (fans, computers, keyboards). The bar: what it removes, deep between words and small while you talk',
  },
  {
    id: 'gate',
    label: 'Gate',
    kind: 'cut',
    scale: 40,
    value: (s) => s.gateDb,
    word: (s) => (s.gateOpen ? 'open' : null),
    on: (a) => a.gateOn ?? false,
    toggle: (_, v) => ({ gateOn: v }),
    title: 'The noise gate: open while you talk, the audio turned down between words',
  },
  { id: 'expander', label: 'Expand', kind: 'cut', scale: 20, value: (s) => s.expanderDb, on: (a) => a.expanderOn ?? false, toggle: (_, v) => ({ expanderOn: v }), title: 'The downward expander: the quiet parts (room noise, breaths) turned down' },
  { id: 'eq', label: 'EQ', kind: 'level', scale: -40, value: (s) => s.eqDbfs, on: (a) => a.eqOn ?? false, toggle: (_, v) => ({ eqOn: v }), title: 'The level after the EQ, peak dBFS' },
  { id: 'deesser', label: 'De-ess', kind: 'cut', scale: 12, value: (s) => s.deesserDb, on: (a) => a.deesserOn ?? false, toggle: (_, v) => ({ deesserOn: v }), title: 'The de-esser: how far it turns the top down on an "s"' },
  { id: 'bass', label: 'Bass', kind: 'lift', scale: 12, value: (s) => s.bassDb, on: (a) => a.bassOn ?? false, toggle: (_, v) => ({ bassOn: v }), title: 'The bass enhancer: how much it lifts the bass band now (more on quiet lows)' },
  { id: 'exciter', label: 'Excite', kind: 'level', scale: -60, value: (s) => s.exciterDbfs, on: (a) => a.exciterOn ?? false, toggle: (_, v) => ({ exciterOn: v }), title: 'The exciter: the harmonics it adds, peak dBFS' },
  { id: 'leveller', label: 'Level', kind: 'lift', scale: 20, value: (s) => s.levellerDb, on: (a) => a.levellerOn ?? false, toggle: (_, v) => ({ levellerOn: v }), title: 'The leveller (the audio AGC): its gain now' },
  { id: 'compressor', label: 'Comp', kind: 'cut', scale: 20, value: (s) => s.compressorDb, on: (a) => a.compressorOn ?? false, toggle: (_, v) => ({ compressorOn: v }), title: 'The compressor: its gain reduction (5–10 dB is typical for SSB)' },
  {
    id: 'cfc',
    label: 'CFC',
    kind: 'lift',
    scale: 16,
    value: (s) => s.cfcDb,
    on: (a) => a.cfc?.on ?? false,
    toggle: (a, v) => ({ cfc: { ...(a.cfc ?? {}), on: v } as never }),
    title: 'The multiband compressor: how far it raises the voice’s loud parts',
  },
  { id: 'clipper', label: 'Clip', kind: 'lift', scale: 15, value: (s) => s.clipDb, on: (a) => a.clipperOn ?? false, toggle: (_, v) => ({ clipperOn: v }), title: 'The clipper: how far the envelope’s peaks went over the clip level' },
  { id: 'alc', label: 'ALC', kind: 'cut', scale: 10, value: (s) => s.alcDb, on: () => null, title: 'The ALC: the last limiter, a safety net (usually 0)' },
  { id: 'out', label: 'Out', kind: 'level', scale: -40, value: (s) => s.outDbfs, on: () => null, title: 'What the modulator gets, peak dBFS' },
];

/** Where the bar is (0..1) and what it reads. */
export function barOf(d: StageDef, v: number): { pos: number; text: string } {
  if (!Number.isFinite(v)) return { pos: 0, text: '—' };
  if (d.kind === 'level') return { pos: Math.max(0, Math.min(1, (v - d.scale) / -d.scale)), text: v > -100 ? v.toFixed(0) : '—' };
  // (the leveller turning a loud voice down: no lift, and the number says so)
  if (d.kind === 'lift' && v < -0.05) return { pos: 0, text: `−${(-v).toFixed(v > -10 ? 1 : 0)}` };
  const m = Math.abs(v);
  return { pos: Math.max(0, Math.min(1, m / d.scale)), text: m < 0.05 ? '0' : `${d.kind === 'cut' ? '−' : '+'}${m.toFixed(m < 10 ? 1 : 0)}` };
}

/** The stages that work in RADE: its encoder's front, and the chain's last two. */
export const RADE_LIVE = ['mic', 'nr', 'eq', 'leveller', 'alc', 'out'];

export function ChainStrip({
  st,
  audio,
  running,
  data,
  rade = false,
  send,
  pick,
  rehearse,
}: {
  st: TxStatus | undefined;
  audio: TxAudio;
  running: boolean;
  data: boolean;
  /** RADE: the mic, Input NR and the EQ are its encoder's front (live), the voice stages bypassed. */
  rade?: boolean;
  send: (a: Partial<TxAudio>) => void;
  /** A stage's bar clicked (`from`: the bar, in whichever window it is). */
  pick: (id: string, from: Element) => void;
  rehearse: { on: boolean; set: (v: boolean) => void; blocked?: string };
}) {
  return (
    <div className="txchain" role="group" aria-label="The transmit chain">
      <div className="txchain-head">
        <span className="st-l">Signal chain</span>
        <span className="txchain-note">
          {running ? (rade ? 'RADE: the mic, Input NR, EQ and leveller go to its encoder, the other voice stages are bypassed' : data ? 'Data mode: the voice stages are bypassed' : 'Live') : 'Transmit or rehearse to see each stage work'}
        </span>
        <button
          className={`btn ${rehearse.on ? 'on' : ''}`}
          aria-pressed={rehearse.on}
          title={rehearse.blocked ?? 'Run the mic (or the test tone) through the chain without keying the radio'}
          disabled={!!rehearse.blocked && !rehearse.on}
          onClick={() => rehearse.set(!rehearse.on)}
        >
          Rehearse
        </button>
      </div>
      <div className="txchain-stages">
        {STAGES.map((d, i) => {
          const on = d.on(audio);
          const live = running && on !== false && (rade ? RADE_LIVE.includes(d.id) : !(data && i > 0 && i < STAGES.length - 2));
          const b = st && live ? barOf(d, d.value(st)) : { pos: 0, text: on === false ? 'off' : '—' };
          const word = st && live ? d.word?.(st) : null;
          return (
            <div key={d.id} className={`txst ${d.kind} ${on === false ? 'off' : ''} ${live ? 'live' : ''}`} title={d.title}>
              {d.toggle ? (
                <button className={`txst-name btn ${on ? 'on' : ''}`} aria-pressed={!!on} title={`${d.title}. Click to switch it ${on ? 'off' : 'on'}`} onClick={() => send(d.toggle!(audio, !on))}>
                  {d.label}
                </button>
              ) : (
                <span className="txst-name">{d.label}</span>
              )}
              <button className="txst-bar" aria-label={`${d.label}: ${word ?? b.text}; show its settings`} onClick={(e) => pick(d.id, e.currentTarget)}>
                <span style={{ height: `${b.pos * 100}%` }} />
              </button>
              <span className="txst-v">{word ?? b.text}</span>
              {i < STAGES.length - 1 && <span className="txst-arrow" aria-hidden />}
            </div>
          );
        })}
      </div>
    </div>
  );
}

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

/** The analyser: the mic in against the chain's output, log frequency, the passband shaded, the output's peaks held. */
/** The I/Q as sent's trace (the monitor scope's too): a validated pair with the output's green. */
export const SENT_COLOR = '#338ced';

export function TxScope({
  readIn,
  readOut,
  readSent,
  lo,
  hi,
  maxHz,
}: {
  readIn: (out: Float32Array) => boolean;
  readOut: (out: Float32Array) => boolean;
  /** The I/Q as sent, demodulated (while on the air). */
  readSent?: (out: Float32Array) => boolean;
  lo: number;
  hi: number;
  maxHz: number;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const live = useRef({ readIn, readOut, readSent, lo, hi, maxHz });
  live.current = { readIn, readOut, readSent, lo, hi, maxHz };
  useEffect(() => {
    const win = winOf(ref.current);
    let raf = 0;
    const bins = new Float32Array(2048);
    let inS: Float32Array | null = null;
    let outS: Float32Array | null = null;
    let sentS: Float32Array | null = null;
    let peak: Float32Array | null = null;
    let last = performance.now();
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const c = ref.current;
      if (!c) return;
      const dpr = win.devicePixelRatio;
      const w = c.clientWidth;
      const h = c.clientHeight;
      if (c.width !== Math.round(w * dpr)) c.width = Math.round(w * dpr);
      if (c.height !== Math.round(h * dpr)) c.height = Math.round(h * dpr);
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, w, h);
      const L = live.current;
      const f0 = 30;
      const f1 = L.maxHz;
      const xf = (f: number) => (Math.log(f / f0) / Math.log(f1 / f0)) * w;
      const yd = (db: number) => h * (1 - (Math.max(-100, Math.min(0, db)) + 100) / 100);
      g.fillStyle = css('--bg-0');
      g.fillRect(0, 0, w, h);
      g.fillStyle = 'rgba(80, 160, 255, 0.10)';
      g.fillRect(xf(Math.max(f0, L.lo)), 0, xf(L.hi) - xf(Math.max(f0, L.lo)), h);
      g.strokeStyle = 'rgba(255, 255, 255, 0.08)';
      g.fillStyle = css('--text-3') || '#888';
      g.font = '10px ' + (css('--mono') || 'monospace');
      g.lineWidth = 1;
      for (const f of [50, 100, 200, 500, 1000, 2000, 3000, 5000, 10000]) {
        if (f >= f1) continue;
        const x = Math.round(xf(f)) + 0.5;
        g.beginPath();
        g.moveTo(x, 0);
        g.lineTo(x, h);
        g.stroke();
        g.fillText(f >= 1000 ? `${f / 1000}k` : String(f), x + 2, h - 3);
      }
      for (let d = -20; d > -100; d -= 20) {
        const y = Math.round(yd(d)) + 0.5;
        g.beginPath();
        g.moveTo(0, y);
        g.lineTo(w, y);
        g.stroke();
        g.fillText(String(d), 2, y - 2);
      }
      // Pixel columns: the loudest bin in each, smoothed in time; the output's peak held, falling 15 dB/s.
      const now = performance.now();
      const dt = Math.min(0.2, (now - last) / 1000);
      last = now;
      const cols = Math.max(2, Math.floor(w));
      const col = (into: Float32Array | null): Float32Array => {
        const o = into && into.length === cols ? into : new Float32Array(cols).fill(-120);
        const hz = 48000 / 4096;
        for (let x = 0; x < cols; x++) {
          const fa = f0 * Math.pow(f1 / f0, x / cols);
          const fb = f0 * Math.pow(f1 / f0, (x + 1) / cols);
          let m = -140;
          for (let k = Math.floor(fa / hz); k <= Math.min(bins.length - 1, Math.ceil(fb / hz)); k++) m = Math.max(m, bins[k]!);
          o[x] = o[x]! + 0.4 * (m - o[x]!);
        }
        return o;
      };
      const trace = (s: Float32Array, color: string, fill: boolean) => {
        g.beginPath();
        for (let x = 0; x < s.length; x++) {
          const y = yd(s[x]!);
          if (x === 0) g.moveTo(x, y);
          else g.lineTo(x, y);
        }
        if (fill) {
          g.lineTo(s.length, h);
          g.lineTo(0, h);
          g.closePath();
          g.globalAlpha = 0.25;
          g.fillStyle = color;
          g.fill();
          g.globalAlpha = 1;
        } else {
          g.strokeStyle = color;
          g.stroke();
        }
      };
      if (L.readIn(bins)) {
        inS = col(inS);
        trace(inS, css('--text-2') || '#aaa', false);
      } else inS = null;
      if (L.readOut(bins)) {
        outS = col(outS);
        if (!peak || peak.length !== outS.length) peak = Float32Array.from(outS);
        for (let x = 0; x < outS.length; x++) peak[x] = Math.max(outS[x]!, peak[x]! - 15 * dt);
        const oc = css('--seg-phone') || '#5c5';
        trace(outS, oc, true);
        g.globalAlpha = 0.7;
        trace(peak, oc, false);
        g.globalAlpha = 1;
      } else {
        outS = null;
        peak = null;
      }
      if (L.readSent?.(bins)) {
        sentS = col(sentS);
        g.lineWidth = 1.5;
        trace(sentS, SENT_COLOR, false);
        g.lineWidth = 1;
      } else sentS = null;
      g.fillStyle = css('--text-2') || '#aaa';
      g.fillText('In (mic)', w - 190, 12);
      g.fillStyle = css('--seg-phone') || '#5c5';
      g.fillText('Out', w - 120, 12);
      g.fillStyle = SENT_COLOR;
      g.fillText('As sent', w - 70, 12);
    };
    raf = win.requestAnimationFrame(draw);
    return () => win.cancelAnimationFrame(raf);
  }, []);
  return <canvas ref={ref} className="txscope" aria-label="Transmit audio spectrum: the mic in, the chain's output" />;
}
