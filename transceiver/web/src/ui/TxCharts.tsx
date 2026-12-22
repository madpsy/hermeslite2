// The TX log's charts: an over's steps as small multiples on one time axis (power, VSWR, audio, ALC, the PA), with
// one crosshair across them all; and a spectrum (the I/Q as sent, about the carrier) with its occupied bandwidth.
// Canvas, drawn at the screen's pixel ratio; colours from the page's (the series' are a validated set, three at most
// a chart: blue, orange, aqua).

import { useStore } from '../store';
import { winOf } from './winof';
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { TxOver } from '../wire/gen/control_pb';
import { occupied, type SeriesKey } from '../engine/txlog';

export const SERIES_COLORS = ['#338ced', '#e76624', '#00a888'];

function cssVar(name: string, fallback: string): string {
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return v || fallback;
}

/** A canvas sized to its box (CSS px), redrawn as it resizes. */
function useCanvas(draw: (g: CanvasRenderingContext2D, w: number, h: number) => void, deps: unknown[]) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState<[number, number]>([0, 0]);
  useLayoutEffect(() => {
    const c = ref.current;
    if (!c) return;
    const ro = new (winOf(c).ResizeObserver)(() => setSize([c.clientWidth, c.clientHeight]));
    ro.observe(c);
    setSize([c.clientWidth, c.clientHeight]);
    return () => ro.disconnect();
  }, []);
  const theme = useStore((s) => s.theme);
  useEffect(() => {
    const c = ref.current;
    const [w, h] = size;
    if (!c || !w || !h) return;
    const r = winOf(c).devicePixelRatio || 1;
    if (c.width !== Math.round(w * r) || c.height !== Math.round(h * r)) {
      c.width = Math.round(w * r);
      c.height = Math.round(h * r);
    }
    const g = c.getContext('2d');
    if (!g) return;
    g.setTransform(r, 0, 0, r, 0, 0);
    g.clearRect(0, 0, w, h);
    draw(g, w, h);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [size, theme, ...deps]);
  return ref;
}

/** Round axis ticks across [lo, hi], about `n` of them. */
export function ticks(lo: number, hi: number, n: number): number[] {
  if (!(hi > lo)) return [lo];
  const raw = (hi - lo) / Math.max(1, n);
  const p = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * p).find((s) => s >= raw) ?? 10 * p;
  const out: number[] = [];
  for (let v = Math.ceil(lo / step) * step; v <= hi + step * 1e-6; v += step) out.push(Math.abs(v) < step * 1e-9 ? 0 : v);
  return out;
}

function fmt(v: number, step: number): string {
  const d = step >= 1 ? 0 : step >= 0.1 ? 1 : 2;
  return v.toFixed(d);
}

// ---------------------------------------------------------------------------------------------------------------
// An over's steps

interface Row {
  title: string;
  unit: string;
  series: { key: SeriesKey; label: string }[];
  /** The scale: fixed bounds, or from the data with a floor/ceiling. */
  min?: number;
  max?: number;
  /** The most the scale goes to: above it, drawn along the top (an open's VSWR). */
  cap?: number;
  /** A reference line (VSWR 2: where the back-off starts). */
  ref?: { v: number; label: string };
  digits: number;
}

const ROWS: Row[] = [
  {
    title: 'Power',
    unit: 'W',
    series: [
      { key: 'sFwdW', label: 'Forward, peak' },
      { key: 'sFwdAvgW', label: 'Forward, average' },
      { key: 'sRevW', label: 'Reflected' },
    ],
    min: 0,
    digits: 2,
  },
  { title: 'VSWR', unit: '', series: [{ key: 'sSwr', label: 'VSWR' }], min: 1, cap: 20, ref: { v: 2, label: 'back-off' }, digits: 2 },
  {
    title: 'Audio',
    unit: 'dBFS',
    series: [
      { key: 'sMicDbfs', label: 'Mic / waveform, peak' },
      { key: 'sOutDbfs', label: 'Output, peak' },
    ],
    max: 0,
    digits: 1,
  },
  { title: 'ALC', unit: 'dB', series: [{ key: 'sAlcDb', label: 'ALC' }], max: 0, digits: 1 },
  { title: 'Back-off', unit: 'dB', series: [{ key: 'sBackoffDb', label: 'Back-off' }], max: 0, digits: 1 },
  { title: 'PA temperature', unit: '°C', series: [{ key: 'sTempC', label: 'PA temperature' }], digits: 0 },
  { title: 'Amplifier temperature', unit: '°C', series: [{ key: 'sAmpTempC', label: 'Amplifier temperature' }], digits: 0 },
  { title: 'PA current', unit: 'A', series: [{ key: 'sCurrentA', label: 'PA current' }], min: 0, digits: 2 },
];

/** Whether a step has a reading (VSWR 0: none measured; NaN: no audio). */
function has(key: SeriesKey, v: number): boolean {
  return Number.isFinite(v) && !((key === 'sSwr' || key === 'sAmpTempC') && v <= 0);
}

/** The rows an over has something in (the back-off only if it acted; audio and ALC only with a chain). */
export function rowsFor(o: TxOver): Row[] {
  return ROWS.filter((r) => {
    const vals = r.series.flatMap((s) => (o[s.key] as number[]).filter((v) => has(s.key, v)));
    if (!vals.length) return false;
    if (r.title === 'Back-off') return vals.some((v) => v < -0.05);
    if (r.title === 'ALC') return vals.length > 0;
    return true;
  });
}

const ROW_H = 74;
const PAD_L = 46;
const PAD_R = 12;
const GAP = 22;

export function StepCharts({ over, rowH = ROW_H, only }: { over: TxOver; rowH?: number; only?: string[] }) {
  const rows = useMemo(() => rowsFor(over).filter((r) => !only || only.includes(r.title)), [over, only]);
  const n = over.sFwdW.length;
  const step = (over.stepMs || 100) / 1000;
  const dur = Math.max(step, over.durationS || n * step);
  const [hover, setHover] = useState<number | null>(null);
  const h = rows.length * (rowH + GAP) + 22;
  const scales = useMemo(
    () =>
      rows.map((r) => {
        const vals = r.series.flatMap((s) => (over[s.key] as number[]).filter((v) => has(s.key, v)));
        let lo = Math.min(...vals);
        let hi = Math.max(...vals);
        if (r.ref) hi = Math.max(hi, r.ref.v * 1.05);
        if (r.cap) hi = Math.min(hi, r.cap);
        if (!(hi - lo > 1e-6)) {
          const d = Math.max(Math.abs(hi) * 0.1, r.digits ? 0.5 : 1);
          lo -= d;
          hi += d;
        }
        const pad = (hi - lo) * 0.08;
        // (a fixed end: power from 0, VSWR from 1; dBFS and dB cuts up to 0, at least 3 dB shown)
        lo = r.min !== undefined ? Math.min(r.min, lo) : r.max !== undefined ? Math.min(lo - pad, r.max - 3) : lo - pad;
        hi = r.max !== undefined ? r.max : hi + pad;
        if (r.min !== undefined && lo < r.min) lo = r.min;
        return { lo, hi: Math.max(hi, lo + 1e-3) };
      }),
    [rows, over],
  );
  const ref = useCanvas(
    (g, w) => {
      const grid = cssVar('--line-1', '#2a3036');
      const axis = cssVar('--text-3', '#7d868f');
      const text = cssVar('--text-2', '#a7afb7');
      const pw = w - PAD_L - PAD_R;
      const x = (t: number) => PAD_L + (t / dur) * pw;
      g.font = '10px ' + cssVar('--mono', 'monospace');
      rows.forEach((r, ri) => {
        const top = ri * (rowH + GAP) + 16;
        const { lo, hi } = scales[ri]!;
        const y = (v: number) => top + rowH - ((v - lo) / (hi - lo)) * rowH;
        g.fillStyle = text;
        g.textAlign = 'left';
        g.font = '600 11px ' + cssVar('--sans', 'sans-serif');
        g.fillText(r.title + (r.unit ? ` (${r.unit})` : ''), PAD_L, top - 5);
        g.font = '10px ' + cssVar('--mono', 'monospace');
        const yt = ticks(lo, hi, 3);
        const ys = yt.length > 1 ? yt[1]! - yt[0]! : 1;
        g.strokeStyle = grid;
        g.lineWidth = 1;
        for (const v of yt) {
          const yy = Math.round(y(v)) + 0.5;
          g.beginPath();
          g.moveTo(PAD_L, yy);
          g.lineTo(w - PAD_R, yy);
          g.stroke();
          g.fillStyle = axis;
          g.textAlign = 'right';
          g.fillText(fmt(v, ys), PAD_L - 6, yy + 3);
        }
        if (r.ref && r.ref.v < hi) {
          const yy = Math.round(y(r.ref.v)) + 0.5;
          g.save();
          g.setLineDash([4, 3]);
          g.strokeStyle = cssVar('--warn', '#e8a317');
          g.beginPath();
          g.moveTo(PAD_L, yy);
          g.lineTo(w - PAD_R, yy);
          g.stroke();
          g.restore();
          g.fillStyle = axis;
          g.textAlign = 'right';
          g.fillText(r.ref.label, w - PAD_R - 2, yy - 3);
        }
        r.series.forEach((s, si) => {
          const v = over[s.key] as number[];
          g.strokeStyle = SERIES_COLORS[si]!;
          g.lineWidth = 2;
          g.lineJoin = 'round';
          g.beginPath();
          let on = false;
          for (let i = 0; i < v.length; i++) {
            const val = v[i]!;
            if (!has(s.key, val)) {
              on = false;
              continue;
            }
            const xx = x((i + 0.5) * step);
            const yy = y(Math.max(lo, Math.min(hi, val)));
            if (on) g.lineTo(xx, yy);
            else g.moveTo(xx, yy);
            on = true;
          }
          g.stroke();
        });
      });
      // the time axis, under the last row
      const bottom = rows.length * (rowH + GAP) + 16 - GAP + 4;
      const xt = ticks(0, dur, Math.max(2, Math.floor(pw / 70)));
      const xs = xt.length > 1 ? xt[1]! - xt[0]! : 1;
      g.fillStyle = axis;
      g.textAlign = 'center';
      for (const t of xt) g.fillText(`${fmt(t, xs)} s`, x(t), bottom + 12);
      if (hover !== null) {
        const xx = Math.round(x((hover + 0.5) * step)) + 0.5;
        g.strokeStyle = text;
        g.lineWidth = 1;
        g.beginPath();
        g.moveTo(xx, 10);
        g.lineTo(xx, bottom);
        g.stroke();
        rows.forEach((r, ri) => {
          const top = ri * (rowH + GAP) + 16;
          const { lo, hi } = scales[ri]!;
          r.series.forEach((s, si) => {
            const val = (over[s.key] as number[])[hover];
            if (val === undefined || !has(s.key, val)) return;
            const yy = top + rowH - ((Math.max(lo, Math.min(hi, val)) - lo) / (hi - lo)) * rowH;
            g.fillStyle = cssVar('--bg-1', '#121518');
            g.beginPath();
            g.arc(xx, yy, 5, 0, Math.PI * 2);
            g.fill();
            g.fillStyle = SERIES_COLORS[si]!;
            g.beginPath();
            g.arc(xx, yy, 4, 0, Math.PI * 2);
            g.fill();
          });
        });
      }
    },
    [over, rows, scales, hover, dur, step, rowH],
  );
  if (!n || !rows.length) return <div className="txl-empty">No readings were kept for this over</div>;
  const onMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    const t = ((e.clientX - r.left - PAD_L) / (r.width - PAD_L - PAD_R)) * dur;
    const i = Math.floor(t / step);
    setHover(i >= 0 && i < n ? i : null);
  };
  const tipLeft = hover === null ? 0 : ((hover + 0.5) * step) / dur;
  return (
    <div className="txl-steps">
      <div className="txl-legend">
        {[...new Map(rows.flatMap((r) => r.series.map((s, si) => [`${r.title}:${s.label}`, { r, s, si }] as const))).values()]
          .filter(({ r }) => r.series.length > 1)
          .map(({ r, s, si }) => (
            <span key={`${r.title}${s.key}`}>
              <i style={{ background: SERIES_COLORS[si] }} />
              {s.label}
            </span>
          ))}
      </div>
      <div className="txl-plot">
        <canvas ref={ref} style={{ height: h }} onPointerMove={onMove} onPointerLeave={() => setHover(null)} role="img" aria-label="The over's readings over time" />
        {hover !== null && (
          <div className={`txl-tip ${tipLeft > 0.6 ? 'left' : ''}`} style={{ left: `calc(${PAD_L}px + (100% - ${PAD_L + PAD_R}px) * ${tipLeft})` }}>
            <b>{((hover + 0.5) * step).toFixed(1)} s</b>
            {rows.flatMap((r) =>
              r.series.map((s, si) => {
                const v = (over[s.key] as number[])[hover];
                return (
                  <span key={s.key}>
                    {r.series.length > 1 && <i style={{ background: SERIES_COLORS[si] }} />}
                    {s.label}
                    <em>{v !== undefined && has(s.key, v) ? `${v.toFixed(r.digits)}${r.unit ? ' ' + r.unit : ''}` : '—'}</em>
                  </span>
                );
              }),
            )}
          </div>
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The spectrum as sent

export function SpectrumChart({
  db,
  hz,
  height = 150,
  floor = -100,
  live = false,
}: {
  db: ArrayLike<number>;
  hz: number;
  height?: number;
  floor?: number;
  live?: boolean;
}) {
  const [hover, setHover] = useState<number | null>(null);
  const obw = useMemo(() => occupied(db, hz), [db, hz]);
  const n = db.length;
  const top = 0;
  const L = 40;
  const R = 10;
  const T = 8;
  const B = 18;
  const ref = useCanvas(
    (g, w, h) => {
      const grid = cssVar('--line-1', '#2a3036');
      const axis = cssVar('--text-3', '#7d868f');
      const pw = w - L - R;
      const ph = h - T - B;
      const x = (f: number) => L + ((f + hz) / (2 * hz)) * pw;
      const y = (d: number) => T + ((top - Math.max(floor, Math.min(top, d))) / (top - floor)) * ph;
      g.font = '10px ' + cssVar('--mono', 'monospace');
      g.lineWidth = 1;
      for (const d of ticks(floor, top, 4)) {
        const yy = Math.round(y(d)) + 0.5;
        g.strokeStyle = grid;
        g.beginPath();
        g.moveTo(L, yy);
        g.lineTo(w - R, yy);
        g.stroke();
        g.fillStyle = axis;
        g.textAlign = 'right';
        g.fillText(String(d), L - 5, yy + 3);
      }
      const kt = ticks(-hz / 1000, hz / 1000, Math.max(2, Math.floor(pw / 60)));
      g.textAlign = 'center';
      for (const k of kt) {
        const xx = Math.round(x(k * 1000)) + 0.5;
        g.strokeStyle = grid;
        g.beginPath();
        g.moveTo(xx, T);
        g.lineTo(xx, T + ph);
        g.stroke();
        g.fillStyle = axis;
        g.fillText(k === 0 ? 'carrier' : `${k > 0 ? '+' : ''}${k}k`, xx, h - 5);
      }
      if (!n) return;
      if (obw && !live) {
        g.fillStyle = 'rgba(51, 140, 237, 0.10)';
        g.fillRect(x(obw.lo), T, x(obw.hi) - x(obw.lo), ph);
      }
      const c = SERIES_COLORS[0]!;
      g.beginPath();
      for (let i = 0; i < n; i++) {
        const xx = L + ((i + 0.5) / n) * pw;
        const yy = y(db[i]!);
        if (i) g.lineTo(xx, yy);
        else g.moveTo(xx, yy);
      }
      g.strokeStyle = c;
      g.lineWidth = 1.5;
      g.stroke();
      g.lineTo(L + pw, T + ph);
      g.lineTo(L, T + ph);
      g.closePath();
      const grad = g.createLinearGradient(0, T, 0, T + ph);
      grad.addColorStop(0, 'rgba(51, 140, 237, 0.35)');
      grad.addColorStop(1, 'rgba(51, 140, 237, 0.02)');
      g.fillStyle = grad;
      g.fill();
      if (hover !== null) {
        const xx = Math.round(L + ((hover + 0.5) / n) * pw) + 0.5;
        g.strokeStyle = cssVar('--text-2', '#a7afb7');
        g.beginPath();
        g.moveTo(xx, T);
        g.lineTo(xx, T + ph);
        g.stroke();
      }
    },
    [db, hz, hover, obw, floor, live],
  );
  const onMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    const i = Math.floor(((e.clientX - r.left - L) / (r.width - L - R)) * n);
    setHover(i >= 0 && i < n ? i : null);
  };
  const f = hover === null ? 0 : -hz + ((hover + 0.5) / n) * 2 * hz;
  return (
    <div className="txl-spec">
      <div className="txl-plot">
        <canvas ref={ref} style={{ height }} onPointerMove={onMove} onPointerLeave={() => setHover(null)} role="img" aria-label="The spectrum as sent, about the carrier" />
        {hover !== null && n > 0 && (
          <div className={`txl-tip ${hover / n > 0.6 ? 'left' : ''}`} style={{ left: `calc(${L}px + (100% - ${L + R}px) * ${(hover + 0.5) / n})` }}>
            <b>
              {f >= 0 ? '+' : ''}
              {(f / 1000).toFixed(2)} kHz
            </b>
            <span>
              Level<em>{Number(db[hover]).toFixed(1)} dB</em>
            </span>
          </div>
        )}
      </div>
      {!live && obw && (
        <div className="txl-spec-note">
          Shaded: the occupied bandwidth (99% of the power), <b>{obw.bw >= 1000 ? `${(obw.bw / 1000).toFixed(2)} kHz` : `${Math.round(obw.bw)} Hz`}</b>, from{' '}
          {Math.round(obw.lo)} to {obw.hi >= 0 ? '+' : ''}
          {Math.round(obw.hi)} Hz. 0 dB is a full-scale tone.
        </div>
      )}
    </div>
  );
}
