// The PureSignal panel: the transmitted signal as the radio's ADC sees it during key-down, its spectrum around the
// carrier, the feedback level and, with a two-tone test, the IMD; and the correction (adaptive predistortion): its
// state and the amplifier's curves it has learnt.

import { winOf } from './winof';
import { useEffect, useRef, useState } from 'react';
import { PsCorrection, type PsState } from '../wire/gen/control_pb';

const CORRECTION_NAMES: Record<PsCorrection, string> = {
  [PsCorrection.PS_OFF]: 'Off',
  [PsCorrection.PS_COLLECTING]: 'Learning',
  [PsCorrection.PS_CORRECTING]: 'Correcting',
  [PsCorrection.PS_FROZEN]: 'Held',
};

const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

/** The amplifier's AM/AM (output against input amplitude, with the straight line it should be) and AM/PM, and the
 * correction's gain, over input amplitude 0..1 of full scale. */
function Curves({ ps }: { ps: PsState }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const dpr = winOf(c).devicePixelRatio;
    c.width = Math.round(c.clientWidth * dpr);
    c.height = Math.round(c.clientHeight * dpr);
    const g = c.getContext('2d')!;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    const w = c.clientWidth;
    const h = c.clientHeight;
    g.clearRect(0, 0, w, h);
    const half = (w - 12) / 2;
    g.font = `500 10px "IBM Plex Mono", ui-monospace, monospace`;
    // Left: AM/AM (and the ideal line), the correction's gain beneath. Right: AM/PM and the correction's phase.
    const panel = (x0: number, title: string, draw: (px: (a: number) => number, py: (v: number) => number) => void, lo: number, hi: number, unit: string) => {
      const px = (a: number) => x0 + 28 + a * (half - 34);
      const py = (v: number) => 14 + (1 - (v - lo) / (hi - lo)) * (h - 30);
      g.strokeStyle = css('--line-1');
      g.lineWidth = 1;
      for (let i = 0; i <= 4; i++) {
        const v = lo + ((hi - lo) * i) / 4;
        g.beginPath();
        g.moveTo(px(0), Math.round(py(v)) + 0.5);
        g.lineTo(px(1), Math.round(py(v)) + 0.5);
        g.stroke();
        g.fillStyle = css('--text-3');
        g.textAlign = 'right';
        g.fillText(`${+v.toFixed(2)}`, px(0) - 4, py(v) + 3);
      }
      g.textAlign = 'left';
      g.fillStyle = css('--text-2');
      g.fillText(`${title} ${unit}`, px(0), 10);
      g.fillStyle = css('--text-3');
      g.fillText('input →', px(1) - 44, h - 3);
      draw(px, py);
    };
    const line = (pts: [number, number][], color: string, dash: number[] = []) => {
      g.strokeStyle = color;
      g.lineWidth = 1.5;
      g.setLineDash(dash);
      g.beginPath();
      pts.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)));
      g.stroke();
      g.setLineDash([]);
    };
    const n = ps.amAm.length;
    const at = (i: number) => i / Math.max(1, n - 1);
    panel(0, 'AM/AM', (px, py) => {
      line([[px(0), py(0)], [px(1), py(1)]], css('--text-3'), [4, 4]);
      line(ps.amAm.flatMap((v, i) => (v >= 0 ? [[px(at(i)), py(v)] as [number, number]] : [])), css('--accent'));
      // The correction's gain applied to the input: where the corrected drive goes.
      line(ps.correctionDb.map((d, i) => [px(at(i)), py(Math.min(1.2, at(i) * 10 ** (d / 20)))] as [number, number]), css('--seg-phone'), [2, 3]);
    }, 0, 1.2, '');
    const pm = ps.amPmDeg.map((v, i) => (ps.amAm[i]! >= 0 ? v : NaN));
    const m = Math.max(5, ...pm.filter((v) => !Number.isNaN(v)).map(Math.abs), ...ps.correctionDeg.map(Math.abs));
    const lim = Math.ceil(m / 5) * 5;
    panel(half + 12, 'AM/PM', (px, py) => {
      line([[px(0), py(0)], [px(1), py(0)]], css('--text-3'), [4, 4]);
      line(pm.flatMap((v, i) => (Number.isNaN(v) ? [] : [[px(at(i)), py(v)] as [number, number]])), css('--accent'));
      line(ps.correctionDeg.map((d, i) => [px(at(i)), py(d)] as [number, number]), css('--seg-phone'), [2, 3]);
    }, -lim, lim, '°');
  }, [ps]);
  return <canvas ref={ref} className="pscurves" aria-label="The amplifier's AM/AM and AM/PM, and the correction" />;
}

/** One moment of the history: when (ms), the splatter and two-tone IMD3 (dB), the correction's updates so far, and
 * whether it was correcting. */
type Mark = { t: number; sp?: number; imd3?: number; upd: number; corr: boolean };

/** How far back the history goes (ms). */
const HISTORY_MS = 60_000;

/** The last minute of transmitting: the splatter (any signal) and, with a two-tone test, IMD3, as they were measured,
 * with a tick at each of the correction's updates: what the learning does, as it does it. */
function History({ marks }: { marks: Mark[] }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const dpr = winOf(c).devicePixelRatio;
    c.width = Math.round(c.clientWidth * dpr);
    c.height = Math.round(c.clientHeight * dpr);
    const g = c.getContext('2d')!;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    const w = c.clientWidth;
    const h = c.clientHeight;
    g.clearRect(0, 0, w, h);
    const now = performance.now();
    const [lo, hi] = [-80, -20];
    const L = 30;
    const px = (t: number) => L + (1 - (now - t) / HISTORY_MS) * (w - L - 6);
    const py = (v: number) => 12 + (1 - (Math.max(lo, Math.min(hi, v)) - lo) / (hi - lo)) * (h - 28);
    g.font = `500 10px "IBM Plex Mono", ui-monospace, monospace`;
    g.strokeStyle = css('--line-1');
    g.lineWidth = 1;
    for (let v = lo; v <= hi; v += 20) {
      g.beginPath();
      g.moveTo(L, Math.round(py(v)) + 0.5);
      g.lineTo(w - 6, Math.round(py(v)) + 0.5);
      g.stroke();
      g.fillStyle = css('--text-3');
      g.textAlign = 'right';
      g.fillText(`${v}`, L - 4, py(v) + 3);
    }
    g.textAlign = 'left';
    g.fillStyle = css('--text-2');
    g.fillText('dB', 4, 10);
    g.fillStyle = css('--text-3');
    g.fillText('−60 s', L, h - 3);
    g.textAlign = 'right';
    g.fillText('now', w - 6, h - 3);
    g.textAlign = 'left';
    const seen = marks.filter((m) => now - m.t < HISTORY_MS);
    // Shaded while correcting.
    g.fillStyle = 'rgba(76, 184, 96, 0.08)';
    for (let i = 0; i < seen.length; i++) {
      const m = seen[i]!;
      const n = seen[i + 1];
      if (m.corr && n && n.t - m.t < 1_500) g.fillRect(px(m.t), 12, px(n.t) - px(m.t), h - 28);
    }
    // The lines, broken between overs.
    const line = (get: (m: Mark) => number | undefined, color: string) => {
      g.strokeStyle = color;
      g.lineWidth = 1.5;
      g.beginPath();
      let prev: Mark | null = null;
      for (const m of seen) {
        const v = get(m);
        if (v === undefined) {
          prev = null;
          continue;
        }
        if (prev && m.t - prev.t < 1_500) g.lineTo(px(m.t), py(v));
        else g.moveTo(px(m.t), py(v));
        prev = m;
      }
      g.stroke();
    };
    line((m) => m.sp, css('--accent'));
    line((m) => m.imd3, css('--warn'));
    // A tick at each update.
    g.strokeStyle = css('--ok');
    g.beginPath();
    for (let i = 1; i < seen.length; i++) {
      if (seen[i]!.upd > seen[i - 1]!.upd) {
        const x = Math.round(px(seen[i]!.t)) + 0.5;
        g.moveTo(x, h - 16);
        g.lineTo(x, h - 11);
      }
    }
    g.stroke();
    // The key.
    let kx = L + 6;
    for (const [label, color] of [
      ['Splatter', css('--accent')],
      ['IMD3', css('--warn')],
      ['update', css('--ok')],
    ] as const) {
      g.fillStyle = color;
      g.fillRect(kx, 4, 10, 3);
      g.fillStyle = css('--text-2');
      g.fillText(label, kx + 14, 10);
      kx += 24 + g.measureText(label).width;
    }
  });
  return <canvas ref={ref} className="pshistory" aria-label="Splatter and IMD over the last minute, with the correction's updates" />;
}

/** The feedback level's good range at the ADC (dBFS): strong enough to measure −60 dBc, short of clipping. */
export const FEEDBACK_GOOD: [number, number] = [-30, -3];

function fmt(v: number | undefined): string {
  return v === undefined ? '---' : v.toFixed(1);
}

function Spectrum({ ps, tones }: { ps: PsState | null; tones: [number, number] | null }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const dpr = winOf(c).devicePixelRatio;
    const w = c.clientWidth * dpr;
    const h = c.clientHeight * dpr;
    c.width = w;
    c.height = h;
    const g = c.getContext('2d')!;
    g.clearRect(0, 0, w, h);
    const span = ps?.spanHz || 6000;
    const floor = -100;
    const x = (hz: number) => ((hz + span) / (2 * span)) * w;
    const y = (db: number) => h * (Math.max(floor, Math.min(0, db)) / floor);
    g.strokeStyle = 'rgba(255, 255, 255, 0.08)';
    g.lineWidth = 1;
    g.beginPath();
    for (let f = -span + 1000; f < span; f += 1000) {
      g.moveTo(x(f), 0);
      g.lineTo(x(f), h);
    }
    for (let d = -20; d > floor; d -= 20) {
      g.moveTo(0, y(d));
      g.lineTo(w, y(d));
    }
    g.stroke();
    g.fillStyle = 'rgba(255, 255, 255, 0.45)';
    g.font = `${10 * dpr}px sans-serif`;
    for (let d = -20; d > floor; d -= 20) g.fillText(`${d}`, 3, y(d) - 2);
    for (let f = -span + 2000; f < span; f += 2000) g.fillText(f === 0 ? 'carrier' : `${f > 0 ? '+' : ''}${f / 1000}k`, x(f) + 3, h - 4);
    // the carrier and, with a two-tone test, the products' places
    g.strokeStyle = 'rgba(255, 255, 255, 0.25)';
    g.setLineDash([3 * dpr, 3 * dpr]);
    g.beginPath();
    g.moveTo(x(0), 0);
    g.lineTo(x(0), h);
    g.stroke();
    if (tones) {
      const [f1, f2] = tones;
      const d = f2 - f1;
      g.strokeStyle = 'rgba(255, 190, 80, 0.35)';
      g.beginPath();
      for (const n of [1, 2, 3]) {
        for (const f of [f1 - n * d, f2 + n * d]) {
          if (Math.abs(f) < span) {
            g.moveTo(x(f), 0);
            g.lineTo(x(f), h);
          }
        }
      }
      g.stroke();
    }
    g.setLineDash([]);
    const s = ps?.spectrumDb ?? [];
    if (s.length > 1) {
      g.strokeStyle = '#7fd4ff';
      g.lineWidth = 1.2 * dpr;
      g.beginPath();
      s.forEach((v, i) => {
        const px = (i / (s.length - 1)) * w;
        if (i === 0) g.moveTo(px, y(v));
        else g.lineTo(px, y(v));
      });
      g.stroke();
    }
  }, [ps, tones]);
  return <canvas ref={ref} className="psscope" aria-label="Transmitted spectrum as received" />;
}

export function PureSignalPanel({
  ps,
  on,
  setOn,
  correct,
  setCorrect,
  onReset,
  auto,
  setAuto,
  tones,
}: {
  ps: PsState | null;
  on: boolean;
  setOn: (v: boolean) => void;
  correct: boolean;
  setCorrect: (v: boolean) => void;
  onReset: () => void;
  auto: boolean;
  setAuto: (v: boolean) => void;
  tones: [number, number] | null;
}) {
  // The history, from each state that came while measuring.
  const marks = useRef<Mark[]>([]);
  const [, redraw] = useState(0);
  useEffect(() => {
    if (!ps?.measuring) return;
    const now = performance.now();
    const m = marks.current.filter((x) => now - x.t < HISTORY_MS);
    m.push({ t: now, sp: ps.splatterDb, imd3: ps.imd3Dbc, upd: ps.updates, corr: ps.correction === PsCorrection.PS_CORRECTING });
    marks.current = m;
  }, [ps]);
  // (it scrolls while on: once a second)
  useEffect(() => {
    if (!on) return;
    const t = setInterval(() => redraw((n) => n + 1), 1_000);
    return () => clearInterval(t);
  }, [on]);
  const fb = ps?.feedbackDbfs;
  const fbOk = fb !== undefined && ps!.blocks > 0 && fb >= FEEDBACK_GOOD[0] && fb <= FEEDBACK_GOOD[1];
  const fbWarn = fb !== undefined && ps!.blocks > 0 && !fbOk;
  return (
    <div className="pspanel">
      <div className="txrow">
        <button className={`btn ${on ? 'on' : ''}`} aria-pressed={on} onClick={() => setOn(!on)} title="Measure what leaves the radio while transmitting (from the ADC, at the TX frequency)">
          Measure
        </button>
        <span className="pslabel">PureSignal</span>
        <span className="st-v">{!on ? 'Off' : ps?.measuring ? 'Measuring' : ps?.blocks ? 'Held (last over)' : 'Waiting for transmit'}</span>
        <button
          className={`btn ${correct ? 'on' : ''}`}
          aria-pressed={correct}
          onClick={() => setCorrect(!correct)}
          title="Correct: learn the amplifier from what it sends and predistort the I/Q to straighten it (needs a strong, unclipped feedback)"
        >
          Correct
        </button>
        <span className={`st-v ${ps?.correction === PsCorrection.PS_FROZEN ? 'warn-text' : ''}`}>
          {CORRECTION_NAMES[ps?.correction ?? PsCorrection.PS_OFF]}
          {ps && ps.correction !== PsCorrection.PS_OFF && ` · ${ps.updates} update${ps.updates === 1 ? '' : 's'}`}
        </span>
        {correct && (
          <button className="btn" onClick={onReset} disabled={!ps?.updates} title="Forget the correction learnt so far (and the one kept for this band)">
            Reset
          </button>
        )}
        <div className={`st ${fbWarn ? 'warn' : ''}`} title={`Feedback at the ADC, peak; good ${FEEDBACK_GOOD[0]} to ${FEEDBACK_GOOD[1]} dBFS`}>
          <span className="st-l">Feedback</span>
          <span className="st-v">{ps?.blocks ? `${fmt(fb)} dBFS` : '---'}</span>
        </div>
        <div className="st" title="Splatter: the power density in the kilohertz just outside the transmit passband (the worse side) against the passband's own. Any signal: voice, data, CW">
          <span className="st-l">Splatter</span>
          <span className="st-v">{ps?.splatterDb === undefined ? '---' : `${ps.splatterDb.toFixed(1)} dB`}</span>
        </div>
        {correct && !!ps?.updates && (
          <div className="st" title="The level's scale that puts the corrected peak at the amplifier's full output">
            <span className="st-l">Level</span>
            <span className="st-v">{`${ps.levelAdjustDb >= 0 ? '+' : '−'}${Math.abs(ps.levelAdjustDb).toFixed(1)} dB`}</span>
          </div>
        )}
        {on && (
          <button
            className={`btn ${auto ? 'on' : ''}`}
            aria-pressed={auto}
            onClick={() => setAuto(!auto)}
            title="Keep the feedback in range: the TX-time LNA gain steps 6 dB down when the feedback nears clipping, up when it's weak (while transmitting)"
          >
            Auto level
          </button>
        )}
        {on && ps && (
          <div className="st" title="The TX-time LNA gain: how loud the feedback is at the ADC">
            <span className="st-l">TX LNA</span>
            <span className="st-v">{ps.txLnaDb >= 0 ? '+' : ''}{ps.txLnaDb} dB</span>
          </div>
        )}
        {on && ps?.kept && <span className="st-v dim" title="The correction is kept for each band and drive, always the latest, and comes back when you transmit there again">{ps.kept}</span>}
        {tones && (
          <>
            <div className="st" title="Third-order products, the worse side, relative to one tone">
              <span className="st-l">IMD3</span>
              <span className="st-v">{fmt(ps?.imd3Dbc)} dBc</span>
            </div>
            <div className="st">
              <span className="st-l">IMD5</span>
              <span className="st-v">{fmt(ps?.imd5Dbc)} dBc</span>
            </div>
            <div className="st">
              <span className="st-l">IMD7</span>
              <span className="st-v">{fmt(ps?.imd7Dbc)} dBc</span>
            </div>
            <div className="st" title="The second tone against the first">
              <span className="st-l">Balance</span>
              <span className="st-v">{fmt(ps?.toneBalanceDb)} dB</span>
            </div>
          </>
        )}
        {!tones && on && <span className="st-v">A two-tone test (Drive panel) gives the IMD</span>}
        {ps?.note && <span className="txreason">{ps.note}</span>}
      </div>
      {on && <Spectrum ps={ps} tones={tones} />}
      {on && <History marks={marks.current} />}
      {on && ps && ps.amAm.length > 0 && <Curves ps={ps} />}
    </div>
  );
}
