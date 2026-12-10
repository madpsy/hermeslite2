// The PureSignal panel: the transmitted signal as the radio's ADC sees it during key-down, its spectrum around the
// carrier, the feedback level and, with a two-tone test, the IMD; and the correction (adaptive predistortion): its
// state and the amplifier's curves it has learnt.

import { useEffect, useRef } from 'react';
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
    const dpr = devicePixelRatio;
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
    const w = c.clientWidth * devicePixelRatio;
    const h = c.clientHeight * devicePixelRatio;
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
    g.font = `${10 * devicePixelRatio}px sans-serif`;
    for (let d = -20; d > floor; d -= 20) g.fillText(`${d}`, 3, y(d) - 2);
    for (let f = -span + 2000; f < span; f += 2000) g.fillText(f === 0 ? 'carrier' : `${f > 0 ? '+' : ''}${f / 1000}k`, x(f) + 3, h - 4);
    // the carrier and, with a two-tone test, the products' places
    g.strokeStyle = 'rgba(255, 255, 255, 0.25)';
    g.setLineDash([3 * devicePixelRatio, 3 * devicePixelRatio]);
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
      g.lineWidth = 1.2 * devicePixelRatio;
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
        {on && ps?.kept && <span className="st-v dim" title="The correction is kept per band and comes back when this band is measured again">{ps.kept}</span>}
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
        {!tones && on && <span className="st-v">A two-tone test (Audio…) gives the IMD</span>}
        {ps?.note && <span className="txreason">{ps.note}</span>}
      </div>
      {on && <Spectrum ps={ps} tones={tones} />}
      {on && ps && ps.amAm.length > 0 && <Curves ps={ps} />}
    </div>
  );
}
