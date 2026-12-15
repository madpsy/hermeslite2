// The receive filters' response, 1.5–40 MHz on a log scale, 0 to −60 dB: what's switched in (solid), what a
// button would switch in while the pointer is on it (dashed), the bands, and the receivers (amber where cut). Or one band of it, its
// frequencies marked, and the curves and their scale only where they cut into it (else a flat line along the top). Behind
// it, what comes through them now, on its own scale: the whole band's spectrum, its mean filled and the strongest in
// each column a line; under the pointer, the frequency, the strongest there and what the filters take off.

import { useEffect, useMemo, useRef } from 'react';
import { gainDb, gainOver, WHOLE_DB } from '../engine/n2adr';
import { tipHz, tipLevel, tipPlace } from '../engine/pantip';
import * as wide from '../engine/wide';
import { useStore } from '../store';

const W = 300;
const H = 104;
const TOP = 6;
const BOT = 86;
const F0 = 1.5e6;
const F1 = 40e6;
const DB = 60;

/** The frequencies across the graph, on a log scale (over one band, all but a linear one). */
interface Axis {
  f0: number;
  f1: number;
}
const WIDE: Axis = { f0: F0, f1: F1 };
const x = (hz: number, a: Axis) => (Math.log(hz / a.f0) / Math.log(a.f1 / a.f0)) * W;
const y = (db: number) => TOP + (Math.min(DB, Math.max(0, -db)) / DB) * (BOT - TOP);

const BANDS: [string, number][] = [
  ['160', 1.9e6],
  ['80', 3.6e6],
  ['40', 7.1e6],
  ['30', 10.12e6],
  ['20', 14.2e6],
  ['17', 18.1e6],
  ['15', 21.2e6],
  ['12', 24.9e6],
  ['10', 28.5e6],
];

function path(code: number, a: Axis): string {
  const pts: string[] = [];
  for (let i = 0; i <= 200; i++) {
    const hz = a.f0 * Math.pow(a.f1 / a.f0, i / 200);
    pts.push(`${x(hz, a).toFixed(1)},${y(gainDb(code, hz)).toFixed(1)}`);
  }
  return `M${pts.join('L')}`;
}

/** A column's centre on the graph, Hz. */
const hzOf = (i: number, a: Axis) => a.f0 * Math.pow(a.f1 / a.f0, (i + 0.5) / W);

/** The spectrum's columns as an SVG path, levels `r` over the graph's height; filled down to its foot or a line. */
function trace(v: Float32Array, r: wide.Range, fill: boolean): string {
  const pts: string[] = [];
  let first = 0;
  let last = 0;
  for (let i = 0; i < v.length; i++) {
    if (!Number.isFinite(v[i]!)) continue;
    if (!pts.length) first = i + 0.5;
    const k = Math.min(1, Math.max(0, (v[i]! - r.lo) / (r.hi - r.lo)));
    pts.push(`${i + 0.5},${(BOT - k * (BOT - TOP)).toFixed(1)}`);
    last = i + 0.5;
  }
  if (!pts.length) return '';
  return fill ? `M${first},${BOT}L${pts.join('L')}L${last},${BOT}Z` : `M${pts.join('L')}`;
}

/** After an over the receivers still hear the transmitter for a moment (lines on their way). */
const AFTER_TX_MS = 800;

export function FilterGraph({ code, preview, band, rx }: { code: number; preview: number | null; band: wide.Band | null; rx: { label: string; hz: number }[] }) {
  const lo = band?.lo ?? null;
  const hi = band?.hi ?? null;
  const axis: Axis = lo !== null && hi !== null ? { f0: lo, f1: hi } : WIDE;
  const axisRef = useRef(axis);
  axisRef.current = axis;
  const avgRef = useRef<SVGPathElement>(null);
  const peakRef = useRef<SVGPathElement>(null);
  const svgRef = useRef<SVGSVGElement>(null);
  const tipRef = useRef<HTMLDivElement>(null);
  const codeRef = useRef(code);
  codeRef.current = code;
  // (drawn as lines come and the pointer moves, not through React)
  const cols = useRef<wide.Columns | null>(null);
  const over = useRef<{ x: number; y: number; touch: boolean } | null>(null);
  const showTip = () => {
    const tip = tipRef.current;
    const svg = svgRef.current;
    if (!tip || !svg) return;
    const p = over.current;
    tip.hidden = !p;
    if (!p) return;
    const i = Math.min(W - 1, Math.max(0, Math.floor((p.x / svg.clientWidth) * W)));
    const a = axisRef.current;
    const hz = hzOf(i, a);
    const c = cols.current;
    const cut = gainDb(codeRef.current, hz);
    // (small, as the graph is: the filters only where they take something off)
    tip.textContent = `${tipHz(hz, a === WIDE ? 1e3 : 100)}${c ? `\n${tipLevel(c.peak[i] ?? null)}` : ''}${cut < -0.5 ? `\nfilters ${cut.toFixed(cut > -10 ? 1 : 0)} dB` : ''}`;
    const [x0, y0] = tipPlace(p.x, p.y, tip.offsetWidth, tip.offsetHeight, svg.clientWidth, svg.clientHeight, p.touch);
    tip.style.transform = `translate(${x0}px, ${y0}px)`;
  };
  useEffect(() => {
    let range: wide.Range | null = null;
    let holdUntil = 0;
    let last = 0;
    const clear = () => {
      range = cols.current = null;
      avgRef.current?.removeAttribute('d');
      peakRef.current?.removeAttribute('d');
      if (over.current) showTip();
    };
    // (another range: nothing of the one before)
    clear();
    const { f0, f1 } = axisRef.current;
    wide.setBand(lo !== null && hi !== null ? { lo, hi } : null);
    return wide.subscribe((l) => {
      if (!l) return clear();
      // (transmitting, it would be our own signal: what was received before stays up)
      const now = performance.now();
      if (useStore.getState().tx?.keyed) holdUntil = now + AFTER_TX_MS;
      if (now < holdUntil) return;
      const dt = (now - last) / 1000;
      last = now;
      const c = wide.ease(cols.current, wide.columns(l, W, f0, f1), dt);
      range = wide.rangeFor(c, range, dt);
      cols.current = c;
      avgRef.current?.setAttribute('d', trace(c.avg, range, true));
      peakRef.current?.setAttribute('d', trace(c.peak, range, false));
      if (over.current) showTip();
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lo, hi]);
  const move = (e: React.PointerEvent) => {
    const r = svgRef.current!.getBoundingClientRect();
    over.current = { x: e.clientX - r.left, y: e.clientY - r.top, touch: e.pointerType === 'touch' };
    showTip();
  };
  const leave = () => {
    over.current = null;
    showTip();
  };
  // (the curves worked out when the filters or the band change, not each time the graph is drawn again)
  const wideAxis = axis === WIDE;
  const cuts = (c: number) => wideAxis || gainOver(c, axis.f0, axis.f1).min <= -WHOLE_DB;
  const curve = useMemo(() => cuts(code), [code, wideAxis, axis.f0, axis.f1]); // eslint-disable-line react-hooks/exhaustive-deps
  const dashed = useMemo(() => preview !== null && preview !== code && (curve || cuts(preview)), [preview, code, curve, wideAxis, axis.f0, axis.f1]); // eslint-disable-line react-hooks/exhaustive-deps
  const codePath = useMemo(() => (curve || dashed ? path(code, axis) : ''), [code, curve, dashed, axis.f0, axis.f1]); // eslint-disable-line react-hooks/exhaustive-deps
  const previewPath = useMemo(() => (dashed && preview !== null ? path(preview, axis) : ''), [preview, dashed, axis.f0, axis.f1]); // eslint-disable-line react-hooks/exhaustive-deps
  const t = axis === WIDE ? null : wide.ticks(axis.f0, axis.f1);
  const marks: [string, number][] = t ? t.hz.map((hz) => [(hz / 1e6).toFixed(t.digits), hz]) : BANDS;
  return (
    <div className="fgraph-box">
      <svg
        ref={svgRef}
        className="fgraph"
        viewBox={`0 0 ${W} ${H}`}
        role="img"
        aria-label="The receive filters’ response, over the spectrum they let through"
        onPointerMove={move}
        onPointerDown={move}
        onPointerLeave={leave}
        onPointerCancel={leave}
      >
        <path ref={avgRef} className="fgraph-avg" />
        <path ref={peakRef} className="fgraph-peak" />
        {(curve || dashed ? [0, -20, -40, -60] : []).map((db) => (
          <g key={db}>
            <line className="fgraph-grid" x1={0} x2={W} y1={y(db)} y2={y(db)} />
            {db < 0 && (
              <text className="fgraph-db" x={2} y={y(db) - 2}>
                {db}
              </text>
            )}
          </g>
        ))}
        {marks.map(([name, hz]) => {
          const at = x(hz, axis);
          return (
            <g key={name}>
              <line className="fgraph-band" x1={at} x2={at} y1={BOT} y2={BOT + 4} />
              <text className="fgraph-bl" x={at} y={H - 2} textAnchor={at < 10 ? 'start' : at > W - 10 ? 'end' : 'middle'}>
                {name}
              </text>
            </g>
          );
        })}
        {rx.filter((r) => r.hz >= axis.f0 && r.hz <= axis.f1).map((r) => {
          const cut = gainDb(code, r.hz) < -3;
          return (
            <g key={r.label} className={cut ? 'fgraph-rx cut' : 'fgraph-rx'}>
              <line x1={x(r.hz, axis)} x2={x(r.hz, axis)} y1={TOP} y2={BOT} />
              <text x={x(r.hz, axis) + 2} y={TOP + 8}>
                {r.label}
              </text>
            </g>
          );
        })}
        {dashed && <path className="fgraph-preview" d={previewPath} />}
        {(curve || dashed) && <path className="fgraph-curve" d={codePath} />}
      </svg>
      <div ref={tipRef} className="pan-tip" aria-hidden hidden />
    </div>
  );
}
