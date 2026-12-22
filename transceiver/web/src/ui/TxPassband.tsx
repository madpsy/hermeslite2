import { winOf } from './winof';
import { useEffect, useRef, useState } from 'react';
import * as PB from '../engine/txpass';
import { NumberBox } from './controls';
import { spectra, type SpecSource } from './spectra';
import { themeNow } from '../engine/theme';

type Line = 'lo' | 'hi' | 'hp' | 'lp';

/** The element's width, followed. */
function useWidth<T extends HTMLElement>(): [React.RefObject<T | null>, number] {
  const ref = useRef<T>(null);
  const [w, setW] = useState(560);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new (winOf(el).ResizeObserver)(() => setW(Math.max(280, el.clientWidth)));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, w];
}

const H = 210;
const PAD = { l: 34, r: 10, t: 10, b: 22 };

/** The live audio behind the graph, on its frequency axis: the mic as it comes in, and what's left after the filters
 * (and the rest of the chain). */
function LiveAudio({ sources, width, top }: { sources: SpecSource[]; width: number; top: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const live = useRef({ sources, width, top });
  live.current = { sources, width, top };
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const win = winOf(c);
    const spec = spectra();
    let raf = 0;
    // (drawn only when something changes (a font loading too): its size, the scale, or live audio)
    let was = '';
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const l = live.current;
      const dpr = win.devicePixelRatio;
      const w = l.width - PAD.l - PAD.r;
      const h = H - PAD.t - PAD.b;
      const key = `${w}|${h}|${dpr}|${c.ownerDocument.fonts?.status}|${themeNow()}|${l.top}|${JSON.stringify(l.sources)}`;
      if (!spec.poll(l.sources) && key === was) return;
      was = key;
      if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
        c.width = Math.round(w * dpr);
        c.height = Math.round(h * dpr);
      }
      const g = c.getContext('2d')!;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, w, h);
      spec(g, l.sources, w, h, (x) => PB.xf(x / w, l.top));
    };
    raf = win.requestAnimationFrame(draw);
    return () => win.cancelAnimationFrame(raf);
  }, []);
  return <canvas ref={ref} className="pbg-live" style={{ left: PAD.l, top: PAD.t, width: width - PAD.l - PAD.r, height: H - PAD.t - PAD.b }} aria-hidden="true" />;
}

const TICKS = [50, 100, 200, 500, 1000, 2000, 5000, 10000];

/** What audio goes on air: the curve (the chain's own filters, from the server), the passband's edges and the
 *  shaping filters' corners as lines to drag, the filters' kind and slopes. */
export function Passband({
  mode,
  lo,
  hi,
  pre,
  sources,
  onPass,
  onPre,
}: {
  /** usb lsb digu digl am fm */
  mode: string;
  lo: number;
  hi: number;
  pre: PB.Pre;
  /** The live audio to draw behind it. */
  sources: SpecSource[];
  onPass: (lo: number, hi: number) => void;
  onPre: (p: PB.Pre) => void;
}) {
  const am = mode === 'am' || mode === 'fm';
  const [box, full] = useWidth<HTMLDivElement>();
  const width = full - 2; // (its border)
  // While dragging: the values shown (committed on release).
  const [live, setLive] = useState<{ lo: number; hi: number; pre: PB.Pre } | null>(null);
  const [drag, setDrag] = useState<Line | null>(null);
  const [curve, setCurve] = useState<PB.Curve | null>(null);
  const last = useRef({ hp: 0, lp: 0 });
  const v = live ?? { lo, hi, pre };
  if (pre.hp > 0) last.current.hp = pre.hp;
  if (pre.lp > 0) last.current.lp = pre.lp;
  const top = Math.min(12000, Math.max(4000, Math.ceil((Math.max(v.hi, v.pre.lp) * 1.3) / 500) * 500));

  // The curve, fetched as the values change (a drag's too, at most every 60 ms).
  const key = `${mode}|${v.lo}|${v.hi}|${v.pre.hp}|${v.pre.hpo}|${v.pre.lp}|${v.pre.lpo}|${top}`;
  useEffect(() => {
    let live = true;
    const t = window.setTimeout(() => {
      PB.response(mode, am ? 0 : v.lo, v.hi, v.pre, top)
        .then((c) => live && setCurve(c))
        .catch(() => undefined);
    }, 60);
    return () => {
      live = false;
      window.clearTimeout(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  const pw = width - PAD.l - PAD.r;
  const ph = H - PAD.t - PAD.b;
  const X = (f: number) => PAD.l + PB.fx(f, top) * pw;
  const Y = (d: number) => PAD.t + PB.dy(d) * ph;

  const set = (which: Line, f: number) => {
    const n = PB.dragValue(which, f, v.lo, v.hi, am);
    const next = { lo: v.lo, hi: v.hi, pre: { ...v.pre } };
    if (which === 'lo' || which === 'hi') next[which] = n;
    else next.pre[which] = n;
    return next;
  };
  const commit = (next: { lo: number; hi: number; pre: PB.Pre }) => {
    if (next.lo !== lo || next.hi !== hi) onPass(next.lo, next.hi);
    if (next.pre.hp !== pre.hp || next.pre.lp !== pre.lp || next.pre.hpo !== pre.hpo || next.pre.lpo !== pre.lpo) onPre(next.pre);
  };
  const svgX = (e: React.PointerEvent) => e.clientX - (e.currentTarget as SVGElement).closest('svg')!.getBoundingClientRect().left;

  const down = (which: Line) => (e: React.PointerEvent) => {
    e.preventDefault();
    (e.currentTarget as Element).setPointerCapture(e.pointerId);
    setDrag(which);
    setLive(v);
  };
  const move = (e: React.PointerEvent) => {
    if (!drag) return;
    setLive(set(drag, PB.xf((svgX(e) - PAD.l) / pw, top)));
  };
  const up = () => {
    if (!drag) return;
    if (live) commit(live);
    setDrag(null);
    setLive(null);
  };
  const key1 = (which: Line) => (e: React.KeyboardEvent) => {
    const now = which === 'lo' || which === 'hi' ? v[which] : v.pre[which];
    const step = (e.shiftKey ? 10 : 1) * (now >= 1000 ? 50 : 10);
    const d = e.key === 'ArrowRight' || e.key === 'ArrowUp' ? step : e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -step : 0;
    if (!d) return;
    e.preventDefault();
    commit(set(which, now + d));
  };

  // The curve, and what passes at −6 dB.
  const pts = curve?.hz.map((f, i) => [X(f), Y(curve.db[i]!)] as const) ?? [];
  const path = pts.map(([x, y], i) => `${i ? 'L' : 'M'}${x.toFixed(1)},${y.toFixed(1)}`).join('');
  const fill = pts.length ? `${path}L${pts[pts.length - 1]![0].toFixed(1)},${Y(PB.DB_MIN)}L${pts[0]![0].toFixed(1)},${Y(PB.DB_MIN)}Z` : '';
  const passes = curve ? PB.passesAt(curve) : null;

  const lines: { which: Line; f: number; label: string; kind: 'edge' | 'shape' }[] = [];
  if (!am) lines.push({ which: 'lo', f: v.lo, label: `Low ${PB.hzText(v.lo)}`, kind: 'edge' });
  lines.push({ which: 'hi', f: v.hi, label: `High ${PB.hzText(v.hi)}`, kind: 'edge' });
  if (v.pre.hp > 0) lines.push({ which: 'hp', f: v.pre.hp, label: `HPF ${PB.hzText(v.pre.hp)} · ${PB.slopeText(v.pre.hpo)}`, kind: 'shape' });
  if (v.pre.lp > 0) lines.push({ which: 'lp', f: v.pre.lp, label: `LPF ${PB.hzText(v.pre.lp)} · ${PB.slopeText(v.pre.lpo)}`, kind: 'shape' });

  const shape = PB.shapeOf(pre);
  const choose = (k: PB.ShapeKind) => onPre(PB.withShape(k, pre, last.current, [lo, hi]));
  const titles: Record<PB.ShapeKind, string> = {
    band: 'Shape both ends: a high-pass and a low-pass, each with its slope',
    high: 'Shape the bottom only: a high-pass (the top ends at the passband’s sharp edge)',
    low: 'Shape the top only: a low-pass (the bottom ends at the passband’s sharp edge)',
    off: 'No shaping: only the passband’s sharp edges',
  };

  return (
    <div className="pbg" ref={box}>
      <div className="pbg-head">
        <span className="seg" role="radiogroup" aria-label="Shaping filters">
          {(
            [
              ['band', 'Band-pass'],
              ['high', 'High-pass'],
              ['low', 'Low-pass'],
              ['off', 'Edges only'],
            ] as const
          ).map(([k, name]) => (
            <button key={k} className={shape === k ? 'on' : ''} role="radio" aria-checked={shape === k} title={titles[k]} onClick={() => choose(k)}>
              {name}
            </button>
          ))}
        </span>
        <span className="pbg-read" title="Where the curve is 6 dB down: the audio that passes">
          {passes ? `Passes ${PB.hzText(passes[0])} – ${PB.hzText(passes[1])} at −6 dB (${PB.hzText(passes[1] - passes[0])} wide)` : '…'}
        </span>
        <span className="pbg-key" title="The live audio behind the graph (0 to −100 dBFS over its height): the microphone while it’s on, and what comes out of these filters and the rest of the processing while transmitting or rehearsing">
          {sources.map((s) => (
            <span key={s.label} style={{ color: `var(${s.color})` }}>
              {s.label}
            </span>
          ))}
        </span>
      </div>
      <div className="pbg-box">
      <LiveAudio sources={sources} width={width} top={top} />
      <svg className={`pbg-plot ${drag ? 'dragging' : ''}`} width={width} height={H} onPointerMove={move} onPointerUp={up} onPointerCancel={up} role="img" aria-label="The TX audio passband">
        {[0, -10, -20, -30, -40, -50, -60].map((d) => (
          <g key={d}>
            <line className="pbg-grid" x1={PAD.l} x2={width - PAD.r} y1={Y(d)} y2={Y(d)} />
            <text className="pbg-ax" x={PAD.l - 4} y={Y(d) + 3} textAnchor="end">
              {d}
            </text>
          </g>
        ))}
        {TICKS.filter((f) => f < top).map((f) => (
          <g key={f}>
            <line className="pbg-grid" x1={X(f)} x2={X(f)} y1={PAD.t} y2={H - PAD.b} />
            <text className="pbg-ax" x={X(f)} y={H - 6} textAnchor="middle">
              {f >= 1000 ? `${f / 1000}k` : f}
            </text>
          </g>
        ))}
        {/* outside the passband's edges: cut steeply */}
        {!am && <rect className="pbg-stop" x={PAD.l} y={PAD.t} width={Math.max(0, X(v.lo) - PAD.l)} height={ph} />}
        <rect className="pbg-stop" x={X(v.hi)} y={PAD.t} width={Math.max(0, width - PAD.r - X(v.hi))} height={ph} />
        {fill && <path className="pbg-fill" d={fill} />}
        {path && <path className="pbg-curve" d={path} />}
        {lines.map((l, i) => {
          const x = X(l.f);
          const right = x > PAD.l + pw * 0.6;
          return (
            <g
              key={l.which}
              className={`pbg-line ${l.kind} ${drag === l.which ? 'on' : ''}`}
              tabIndex={0}
              role="slider"
              aria-label={l.label}
              aria-valuenow={Math.round(l.f)}
              onPointerDown={down(l.which)}
              onKeyDown={key1(l.which)}
            >
              <line x1={x} x2={x} y1={PAD.t} y2={H - PAD.b} />
              <rect className="pbg-hit" x={x - 7} y={PAD.t} width={14} height={ph} />
              <text x={right ? x - 5 : x + 5} y={PAD.t + 12 + (l.kind === 'shape' ? 14 : 0) + (i % 2) * 0} textAnchor={right ? 'end' : 'start'}>
                {l.label}
              </text>
              <circle cx={x} cy={l.kind === 'edge' ? H - PAD.b - 8 : PAD.t + ph * 0.5} r={5} />
            </g>
          );
        })}
      </svg>
      </div>
      <div className="pbg-ctl">
        {!am && (
          <label>
            Low <NumberBox className="numin" value={lo} min={30} max={Math.min(1000, hi - 200)} onChange={(n) => onPass(n, hi)} label="Passband low edge, Hz" /> Hz
          </label>
        )}
        <label>
          High <NumberBox className="numin" value={hi} min={am ? 1000 : Math.max(1500, lo + 200)} max={am ? 10000 : 6000} onChange={(n) => onPass(lo, n)} label="Passband high edge, Hz" /> Hz
        </label>
        {pre.hp > 0 && (
          <label>
            HPF <NumberBox className="numin" value={pre.hp} min={20} max={1000} onChange={(n) => onPre({ ...pre, hp: n })} label="High-pass corner, Hz" /> Hz
            <select value={pre.hpo} onChange={(e) => onPre({ ...pre, hpo: Number(e.target.value) })} aria-label="High-pass slope">
              {PB.ORDERS.map((o) => (
                <option key={o} value={o}>
                  {PB.slopeText(o)}
                </option>
              ))}
            </select>
          </label>
        )}
        {pre.lp > 0 && (
          <label>
            LPF <NumberBox className="numin" value={pre.lp} min={1000} max={12000} onChange={(n) => onPre({ ...pre, lp: n })} label="Low-pass corner, Hz" /> Hz
            <select value={pre.lpo} onChange={(e) => onPre({ ...pre, lpo: Number(e.target.value) })} aria-label="Low-pass slope">
              {PB.ORDERS.map((o) => (
                <option key={o} value={o}>
                  {PB.slopeText(o)}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      <span className="txa-hint">
        Drag the lines (or use the arrow keys). The solid lines are the passband’s edges: beyond them the audio is cut steeply, and the curve shows exactly how far. The dashed ones shape the audio
        inside, with the slope you choose.
      </span>
    </div>
  );
}
