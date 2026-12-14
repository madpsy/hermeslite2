// The VSWR sweep's window: the bands to sweep, one chart each as they're measured (engine/swr.ts works out what it
// says), the readings as a table and a file, and the sweeps kept on the server, any of them shown again or laid under
// the one shown.

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useStore } from '../store';
import * as bandplan from '../engine/bandplan';
import * as P from '../engine/prefs';
import * as S from '../engine/swr';
import { useSwr } from '../engine/swr';
import { downloadText } from './Transcripts';
import { SERIES_COLORS } from './TxCharts';
import * as pic from './swrimage';
import * as tune from './tunectl';
import { winOf } from './winof';

const POINTS = { normal: 31, fine: 101 };
const when = (ms: number) => `${new Date(ms).toISOString().slice(0, 16).replace('T', ' ')} UTC`;
const label = (i: S.Info) => i.name || `${when(i.at_ms)}${i.antenna ? ` · ${i.antenna}` : ''}`;
const num = (b: string) => b.replace(/m$/, '');

const H = 210;
const L = 36;
const R = 12;
const T = 20;
const B = 32;
/** The readout beside the pointer, its width. */
const TIP = 176;

const avg = (v: S.Point[], f: (p: S.Point) => number) => v.reduce((s, p) => s + f(p), 0) / Math.max(1, v.length);

/** A band's chart: SWR across it, where it's usable shaded, its lowest (1) and highest (2) marked. */
function Chart({ b, under, max, top, height, big, onTune }: { b: S.Band; under: S.Band | null; max: number; top: number; height?: number; big?: boolean; onTune: (hz: number) => void }) {
  const box = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  const [at, setAt] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new (winOf(el).ResizeObserver)(() => setW(el.clientWidth));
    ro.observe(el);
    setW(el.clientWidth);
    return () => ro.disconnect();
  }, []);
  const h = height ?? (big ? Math.round(Math.min(420, Math.max(H, w * 0.36))) : H);
  const iw = Math.max(10, w - L - R);
  const ih = h - T - B;
  const x = (hz: number) => L + ((hz - b.lo) / Math.max(1, b.hi - b.lo)) * iw;
  // (by ratio, not by difference: 1 to 2 has the room it deserves with 20 on the same scale)
  const y = (v: number) => T + ih * (1 - Math.log(Math.min(top, Math.max(1, v))) / Math.log(top));
  const path = (band: S.Band) => S.runs(band).map((r) => r.map((p, i) => `${i ? 'L' : 'M'}${x(p.hz).toFixed(1)} ${y(p.swr).toFixed(1)}`).join('') + (r.length === 1 ? 'h0.1' : '')).join('');
  const use = S.usable(b, max);
  const e = S.extremes(b.points);
  const yt = [1, 1.5, 2, 3, 5, 10, 20].filter((v) => v <= top);
  const span = b.hi - b.lo;
  const step = [1e3, 2e3, 5e3, 10e3, 20e3, 25e3, 50e3, 100e3, 200e3, 250e3, 500e3, 1e6].find((s) => span / s <= Math.max(2, iw / 70)) ?? 1e6;
  const xt: number[] = [];
  for (let f = Math.ceil(b.lo / step) * step; f <= b.hi + 1; f += step) xt.push(f);
  const digits = step % 1e5 === 0 ? 1 : step % 1e4 === 0 ? 2 : 3;
  const p = at === null ? null : (b.points[at] ?? null);
  const near = (cx: number) => {
    const r = box.current!.getBoundingClientRect();
    const hz = b.lo + ((cx - r.left - L) / iw) * span;
    let best = -1;
    b.points.forEach((q, i) => {
      if (best < 0 || Math.abs(q.hz - hz) < Math.abs(b.points[best]!.hz - hz)) best = i;
    });
    return best < 0 ? null : best;
  };
  const u = p && under ? under.points.reduce<S.Point | null>((a, q) => (!a || Math.abs(q.hz - p.hz) < Math.abs(a.hz - p.hz) ? q : a), null) : null;
  // (the band plan's segments, along the axis as the waterfall has them)
  const segs = useStore((s) => s.bandPlan).bands.flatMap((q) => q.segments).filter((s) => s.hi > b.lo && s.lo < b.hi);
  const kind = p && segs.find((s) => p.hz >= s.lo && p.hz < s.hi)?.kind;
  const gaps: [number, number][] = b.parts.slice(1).map(([lo], i) => [b.parts[i]![1], lo]);
  const mark = (q: S.Point & { swr: number }, n: string, up: boolean) => {
    const cx = x(q.hz);
    const cy = y(q.swr);
    const ty = up ? Math.max(11, cy - 10) : cy + 19 > h - B ? cy - 10 : cy + 19;
    return (
      <g>
        <circle cx={cx} cy={cy} r={5} className="swr-dot" />
        <text x={Math.min(w - R - 4, Math.max(L + 4, cx))} y={ty} className="swr-mark" textAnchor="middle">
          {n}
        </text>
      </g>
    );
  };
  return (
    <div
      className="swr-chart"
      ref={box}
      style={{ height: h }}
      tabIndex={0}
      aria-label={`SWR across ${num(b.band)} m: arrow keys read each frequency, Enter tunes to it`}
      onPointerMove={(ev) => setAt(near(ev.clientX))}
      onPointerLeave={() => setAt(null)}
      onBlur={() => setAt(null)}
      onKeyDown={(ev) => {
        if (!b.points.length) return;
        if (ev.key === 'ArrowLeft' || ev.key === 'ArrowRight') {
          ev.preventDefault();
          ev.stopPropagation();
          const n = b.points.length;
          setAt((a) => (a === null ? (e ? b.points.indexOf(e.low) : 0) : Math.min(n - 1, Math.max(0, a + (ev.key === 'ArrowLeft' ? -1 : 1)))));
        } else if (ev.key === 'Enter' && p) onTune(p.hz);
      }}
      onClick={(ev) => {
        const i = near(ev.clientX);
        if (i !== null) onTune(b.points[i]!.hz);
      }}
    >
      {w > 0 && (
        <svg width={w} height={h} role="presentation">
          {use.map(([a, z]) => (
            <rect key={a} x={x(a)} y={T} width={Math.max(1, x(z) - x(a))} height={ih} className="swr-use" />
          ))}
          {gaps.map(([a, z]) => (
            <rect key={a} x={x(a)} y={T} width={x(z) - x(a)} height={ih} className="swr-gap">
              <title>Transmitting isn’t allowed here</title>
            </rect>
          ))}
          {segs.map((s) => (
            <rect key={`${s.kind}${s.lo}`} x={x(Math.max(s.lo, b.lo))} y={T + ih + 4} width={Math.max(1, x(Math.min(s.hi, b.hi)) - x(Math.max(s.lo, b.lo)) - 1)} height={5} rx={1} style={{ fill: `var(--seg-${s.kind})` }} />
          ))}
          {yt.map((v) => (
            <g key={v}>
              <line x1={L} x2={w - R} y1={y(v)} y2={y(v)} className="swr-grid" />
              <text x={L - 6} y={y(v) + 3} className="swr-tick" textAnchor="end">
                {v === S.TOP ? `≥${v}` : v}
              </text>
            </g>
          ))}
          {xt.map((f, i) => (
            <text key={f} x={x(f)} y={h - 8} className="swr-tick" textAnchor={x(f) < L + 14 ? 'start' : i === xt.length - 1 && x(f) > w - R - 14 ? 'end' : 'middle'}>
              {(f / 1e6).toFixed(digits)}
            </text>
          ))}
          {max < top && (
            <g>
              <line x1={L} x2={w - R} y1={y(max)} y2={y(max)} className="swr-limit" />
              <text x={w - R - 2} y={y(max) - 4} className="swr-tick" textAnchor="end">
                limit {+max.toFixed(1)}
              </text>
            </g>
          )}
          {under && <path d={path(under)} className="swr-line" style={{ stroke: SERIES_COLORS[1] }} strokeDasharray="5 3" />}
          <path d={path(b)} className="swr-line" style={{ stroke: SERIES_COLORS[0] }} />
          {p && <line x1={x(p.hz)} x2={x(p.hz)} y1={T} y2={T + ih} className="swr-cross" />}
          {e && !S.flat(e) && mark(e.high, '2', true)}
          {e && !S.flat(e) && mark(e.low, '1', false)}
          {p?.swr != null && <circle cx={x(p.hz)} cy={y(p.swr)} r={4} className="swr-at" />}
        </svg>
      )}
      {p && (
        <div className="swr-tip" style={{ left: Math.max(0, Math.min(w - TIP, x(p.hz) > w / 2 ? x(p.hz) - 10 - TIP : x(p.hz) + 10)), width: TIP }}>
          <b>
            {S.mhz(p.hz)} MHz{kind ? ` · ${bandplan.SEG_NAMES[kind]}` : ''}
          </b>
          <span>SWR</span>
          <i>{p.swr === null ? 'no reading' : `${S.swrText(p.swr)}:1`}</i>
          <span>Forward</span>
          <i>{S.mw(p.fwdW)}</i>
          <span>Reflected</span>
          <i>{S.mw(p.revW)}</i>
          {p.swr !== null && (
            <>
              <span>Return loss</span>
              <i>{p.swr < 1.003 ? '> 50' : S.returnLoss(p.swr).toFixed(1)} dB</i>
            </>
          )}
          {u?.swr != null && (
            <>
              <span>Compared</span>
              <i>{S.swrText(u.swr)}:1</i>
            </>
          )}
        </div>
      )}
      {!b.points.length && <p className="swr-none">{b.note || 'Waiting…'}</p>}
    </div>
  );
}

function BandCard({ b, under, max, top, active, big, onBig, onTune, onImage }: { b: S.Band; under: S.Band | null; max: number; top: number; active: boolean; big: boolean; onBig: (() => void) | null; onTune: (hz: number) => void; onImage: (() => void) | null }) {
  const [table, setTable] = useState(false);
  const e = S.extremes(b.points);
  const use = S.usable(b, max);
  const v = S.verdict(b, max);
  const hint = S.hint(b);
  return (
    <section data-band={b.band} className={`swr-card ${active ? 'active' : ''} ${big ? 'big' : ''}`} aria-label={`${num(b.band)} metres`}>
      <header>
        <h3>{num(b.band)} m</h3>
        {active ? (
          <span className="swr-busy">
            {b.points.length ? `${b.points.length} of ${b.planned}` : 'Listening first…'}
          </span>
        ) : (
          <span className={`swr-verdict ${v.tone}`}>
            {v.tone && <i aria-hidden="true">{v.tone === 'ok' ? '✓' : v.tone === 'part' ? '◐' : '✕'}</i>}
            {v.text}
          </span>
        )}
        {b.points.length > 0 && (
          <button className={`btn ${table ? 'on' : ''}`} aria-pressed={table} onClick={() => setTable(!table)} title="Every frequency’s readings">
            Table
          </button>
        )}
        {onImage && b.points.length > 0 && (
          <button className="btn" onClick={onImage} title="This chart as a picture (PNG)">
            Image
          </button>
        )}
        {onBig && (
          <button className="btn" onClick={onBig} title={big ? 'Back to every band' : 'This band on its own, larger'}>
            {big ? 'All bands' : 'Enlarge'}
          </button>
        )}
      </header>
      <Chart b={b} under={under} max={max} top={top} big={big} onTune={onTune} />
      {e && (
        <dl className="swr-read">
          {S.flat(e) ? (
            <>
              <dt>SWR</dt>
              <dd>
                <b>{S.swrText(e.low.swr)}:1</b> {b.done ? 'across the band' : 'so far'}
              </dd>
            </>
          ) : (
            <>
              <dt>
                <b className="swr-n">1</b> Lowest
              </dt>
              <dd>
                <b>{S.swrText(e.low.swr)}:1</b> at {S.mhz(e.low.hz)} MHz
              </dd>
              <dt>
                <b className="swr-n">2</b> Highest
              </dt>
              <dd>
                <b>{S.swrText(e.high.swr)}:1</b> at {S.mhz(e.high.hz)} MHz
              </dd>
            </>
          )}
          <dt>
            <i className="swr-swatch" /> Usable
          </dt>
          <dd>
            {use.length
              ? S.rangesText(use).map((s) => <span key={s}>{s}</span>)
              : `nowhere at ${+max.toFixed(1)}:1`}
          </dd>
          <dt>Power</dt>
          <dd>
            {S.mw(avg(b.points, (p) => p.fwdW))} forward, {S.mw(avg(b.points, (p) => p.revW))} reflected <em>(average)</em>
          </dd>
        </dl>
      )}
      {(hint || (b.note && b.points.length > 0)) && <p className="swr-hint">{b.note ? `Not all of it was measured${b.note === 'stopped' ? '' : `: ${b.note}`}` : hint}</p>}
      {table && (
        <div className="swr-table">
          <table>
            <thead>
              <tr>
                <th>MHz</th>
                <th>SWR</th>
                <th>Forward</th>
                <th>Reflected</th>
                <th>Return loss</th>
                <th title="The meter’s own counts, forward / reflected (its zero taken off the reflected)">Counts</th>
              </tr>
            </thead>
            <tbody>
              {b.points.map((p) => (
                <tr key={p.hz} className={p === e?.low || p === e?.high ? 'on' : ''}>
                  <td>{S.mhz(p.hz)}</td>
                  <td>{S.swrText(p.swr)}</td>
                  <td>{S.mw(p.fwdW)}</td>
                  <td>{S.mw(p.revW)}</td>
                  <td>{p.swr === null ? '—' : p.swr < 1.003 ? '> 50 dB' : `${S.returnLoss(p.swr).toFixed(1)} dB`}</td>
                  <td>
                    {p.fwdRaw.toFixed(0)} / {p.revRaw.toFixed(1)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

/** The limit: what counts as usable. */
function Limit({ max, onChange }: { max: number; onChange: (v: number) => void }) {
  const [text, setText] = useState<string | null>(null);
  const done = () => {
    const v = Number((text ?? '').replace(',', '.').replace(/:1$/, ''));
    if (text !== null && Number.isFinite(v) && v > 0) onChange(Math.min(10, Math.max(1.1, Math.round(v * 10) / 10)));
    setText(null);
  };
  return (
    <label className="swr-limitbox" title="Where the SWR is this or less is shown as usable (1.1 to 10). It can be changed at any time: the charts follow">
      Usable up to
      <input
        inputMode="decimal"
        aria-label="The highest SWR that counts as usable"
        value={text ?? String(+max.toFixed(1))}
        onChange={(e) => setText(e.target.value)}
        onBlur={done}
        onKeyDown={(e) => {
          if (e.key === 'Enter') done();
          else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
            e.preventDefault();
            setText(null);
            onChange(Math.min(10, Math.max(1.1, Math.round((max + (e.key === 'ArrowUp' ? 0.1 : -0.1)) * 10) / 10)));
          }
        }}
      />
      :1
      <span className="seg">
        {[1.5, 2, 3].map((v) => (
          <button key={v} className={v === max ? 'on' : ''} aria-pressed={v === max} onClick={() => onChange(v)}>
            {v}
          </button>
        ))}
      </span>
    </label>
  );
}

function SavedList({ list, shown, under, onShow, onUnder, onName, onDelete }: { list: S.Info[]; shown: number; under: number; onShow: (i: S.Info) => void; onUnder: (i: S.Info) => void; onName: (i: S.Info, name: string) => void; onDelete: (i: S.Info) => void }) {
  const [sure, setSure] = useState(0);
  const [naming, setNaming] = useState<{ id: number; text: string } | null>(null);
  const radios = new Set(list.map((i) => i.mac)).size > 1;
  if (!list.length) return <p className="picker-empty">None yet: each sweep is kept here as it ends.</p>;
  return (
    <ul className="swr-saved">
      {list.map((i) => (
        <li key={i.id} className={i.id === shown ? 'on' : ''}>
          {naming?.id === i.id ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                onName(i, naming.text);
                setNaming(null);
              }}
            >
              <input autoFocus maxLength={80} placeholder="A name, such as “before the new balun”" value={naming.text} onChange={(e) => setNaming({ id: i.id, text: e.target.value })} aria-label="Name" />
              <button className="btn">Keep</button>
              <button type="button" className="btn" onClick={() => setNaming(null)}>
                Cancel
              </button>
            </form>
          ) : (
            <>
              <button className="swr-open" onClick={() => onShow(i)} title="Show it">
                <b>{i.name || i.antenna || 'SWR sweep'}</b>
                <span>
                  {when(i.at_ms)}
                  {i.name && i.antenna ? ` · ${i.antenna}` : ''}
                  {radios ? ` · ${i.radio}` : ''}
                </span>
                <span className="mono">{i.best.map((b) => `${num(b.band)} m ${S.swrText(b.swr)}`).join('  ·  ')}</span>
              </button>
              {i.id !== shown && (
                <button className={`btn ${i.id === under ? 'on' : ''}`} aria-pressed={i.id === under} onClick={() => onUnder(i)} title="Draw it dashed under the sweep shown">
                  Compare
                </button>
              )}
              <button className="btn" onClick={() => setNaming({ id: i.id, text: i.name })}>
                Name
              </button>
              <button
                className={`btn ${sure === i.id ? 'danger' : ''}`}
                onBlur={() => setSure(0)}
                onClick={() => {
                  if (sure !== i.id) return setSure(i.id);
                  setSure(0);
                  onDelete(i);
                }}
              >
                {sure === i.id ? 'Delete it?' : 'Delete'}
              </button>
            </>
          )}
        </li>
      ))}
    </ul>
  );
}

export function SwrSweepWindow() {
  const open = useSwr((s) => s.open);
  return open ? <Sweep /> : null;
}

function Sweep() {
  const st = useSwr();
  const ref = useRef<HTMLElement>(null);
  const [fine, setFine] = useState(() => P.get('swrFine'));
  const [max, setMax] = useState(() => P.get('swrMax'));
  /** The bands chosen (null: the one the transmitter is on). */
  const [chosen, setChosen] = useState<string[] | null>(null);
  const [list, setList] = useState<S.Info[]>([]);
  const [browse, setBrowse] = useState(false);
  const [past, setPast] = useState<S.Saved | null>(null);
  const [under, setUnder] = useState<S.Saved | null>(null);
  const [big, setBig] = useState<string | null>(null);
  const [err, setErr] = useState('');
  /** The charts a picture is being made of. */
  const [shoot, setShoot] = useState<S.Band[] | null>(null);
  useEffect(() => P.put('swrFine', fine), [fine]);
  useEffect(() => P.put('swrMax', max), [max]);

  const points = fine ? POINTS.fine : POINTS.normal;
  // (asked again for another radio, once the transmitter's connection has it)
  const radio = useStore((s) => (s.bound === null ? '' : String(s.bound)));
  useEffect(() => {
    if (!S.running(useSwr.getState().phase)) S.forget(radio);
    if (!st.connected) return;
    const t = setTimeout(() => S.askPlan(points), 100);
    return () => clearTimeout(t);
  }, [st.connected, points, st.phase, radio]);
  const refresh = useCallback(() => void S.list().then(setList, (e: Error) => setErr(e.message)), []);
  useEffect(refresh, [refresh, st.saved]);

  const busy = S.running(st.phase);
  const close = () => useSwr.setState({ open: false });
  useEffect(() => {
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (S.running(useSwr.getState().phase)) S.stop();
      else close();
    };
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('keydown', esc);
      // (closed: nothing stays on the air that can't be seen)
      if (S.running(useSwr.getState().phase)) S.stop();
    };
  }, []);

  const plans = st.plan?.bands ?? [];
  const here = S.bandAt(plans, st.hz);
  const can = (b: string) => plans.some((x) => x.band === b && !x.refused);
  const pick = (chosen ?? (here ? [here] : [])).filter(can);
  const toggle = (b: string) => setChosen(pick.includes(b) ? pick.filter((x) => x !== b) : [...pick, b]);
  const amateur = plans.filter((b) => b.band !== '11m' && !b.refused).map((b) => b.band);
  const secs = plans.filter((b) => pick.includes(b.band)).reduce((s, b) => s + b.seconds, 0);
  const why = !st.connected ? 'The transmitter isn’t connected' : st.plan?.refused || (!plans.length ? 'Asking the radio…' : '');

  const shown: S.Band[] = past?.bands ?? st.bands;
  const order = (b: string) => plans.findIndex((p) => p.band === b);
  const bands = [...shown].sort((a, b) => order(a.band) - order(b.band));
  const waiting = past ? [] : busy ? st.asked.filter((b) => !shown.some((x) => x.band === b)) : [];
  const beneath = (b: string) => under?.bands.find((x) => x.band === b) ?? null;
  const visible = big && bands.some((b) => b.band === big) ? bands.filter((b) => b.band === big) : bands;
  // (one scale for every chart shown, so that they compare; held at the widest while a sweep fills them)
  const top = useMemo(() => S.scaleTop([...bands, ...(under?.bands.filter((u) => bands.some((b) => b.band === u.band)) ?? [])], max), [bands, under, max]);
  const shownId = past?.id ?? st.saved;
  const info = past ?? list.find((i) => i.id === st.saved) ?? null;

  const go = () => {
    setPast(null);
    setBig(null);
    setBrowse(false);
    setErr('');
    S.start(pick, points);
  };
  const rx = useStore((s) => s.selectedRx);
  const onTune = (hz: number) => {
    if (!busy && rx !== null) tune.jump(rx, Math.round(hz / 100) * 100);
  };
  const fail = (e: Error) => setErr(e.message);
  const what = () => ({ at: info?.at_ms ?? Date.now(), radio: info?.radio ?? '', antenna: info?.antenna ?? '', name: info?.name ?? '' });
  const file = (at: number, of: S.Band[], ext: string) => `swr-${new Date(at).toISOString().slice(0, 16).replace(/[T:]/g, '-')}${of.length === 1 ? `-${of[0]!.band}` : ''}.${ext}`;
  /** These bands' charts as one picture: drawn for it out of sight, at a size of their own (a panel's are narrow). */
  const picture = (of: S.Band[]) => {
    const root = ref.current?.querySelector('.swr-shoot');
    if (!root) return;
    const css = winOf(root).getComputedStyle(root);
    const v = (n: string) => css.getPropertyValue(n).trim();
    const cells = of.flatMap((b): pic.Cell[] => {
      const svg = root.querySelector<SVGSVGElement>(`[data-shoot="${b.band}"] svg`);
      const e = S.extremes(b.points);
      if (!svg || !e) return [];
      const u = S.rangesText(S.usable(b, max));
      return [
        {
          title: `${num(b.band)} m`,
          verdict: S.verdict(b, max).text,
          marks: pic.marksOf(svg),
          w: Number(svg.getAttribute('width')),
          h: Number(svg.getAttribute('height')),
          lines: [
            ...(S.flat(e)
              ? [['SWR', `${S.swrText(e.low.swr)}:1 at every frequency measured`] as [string, string]]
              : ([
                  ['1 Lowest', `${S.swrText(e.low.swr)}:1 at ${S.mhz(e.low.hz)} MHz`],
                  ['2 Highest', `${S.swrText(e.high.swr)}:1 at ${S.mhz(e.high.hz)} MHz`],
                ] as [string, string][])),
            ...(u.length ? u : [`nowhere at ${+max.toFixed(1)}:1`]).map((s, i): [string, string] => [i ? '' : 'Usable', s]),
            ['Power', `${S.mw(avg(b.points, (p) => p.fwdW))} forward, ${S.mw(avg(b.points, (p) => p.revW))} reflected (average)`],
          ],
        },
      ];
    });
    if (!cells.length) return;
    const w = what();
    const key: [string, string][] = [...(under ? ([[past ? label(past) : 'This sweep', SERIES_COLORS[0]!], [`${label(under)} (dashed)`, SERIES_COLORS[1]!]] as [string, string][]) : []), ...bandplan.SEG_KINDS.map((k): [string, string] => [bandplan.SEG_NAMES[k], v(`--seg-${k}`)])];
    const p = pic.compose(cells, [[w.radio, w.antenna, w.name].filter(Boolean).join(' · '), pic.times(w.at)].filter(Boolean), key, { bg: v('--bg-1'), line: v('--line-1'), text: v('--text-1'), dim: v('--text-2') });
    void pic.save(root, file(w.at, of, 'png'), p).catch(fail);
  };
  useEffect(() => {
    if (!shoot) return;
    const t = setTimeout(() => {
      picture(shoot);
      setShoot(null);
    }, 120);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shoot]);
  const total = busy ? st.asked.length : 0;
  const nth = busy ? Math.max(1, st.asked.indexOf(st.now) + 1) : 0;

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && !busy && close()}>
      <section className="picker swr" ref={ref} role="dialog" aria-label="VSWR sweep">
        <header>
          <h2>VSWR sweep</h2>
          <button className={`btn ${browse ? 'on' : ''}`} aria-pressed={browse} disabled={busy} onClick={() => setBrowse(!browse)} title="The sweeps kept: shown again, or compared">
            Saved ({list.length})
          </button>
          <button className="btn" aria-label="Close" onClick={close} title={busy ? 'Stops the sweep and closes' : undefined}>
            ✕
          </button>
        </header>
        <div className="swr-body">
          <div className="swr-setup">
            <div className="swr-bands" role="group" aria-label="Bands to sweep">
              <button className={`btn ${here && pick.length === 1 && pick[0] === here ? 'on' : ''}`} disabled={busy || !here || !can(here)} onClick={() => setChosen(null)} title={here ? 'The band the transmitter is on' : 'The transmitter isn’t on a band that can be swept'}>
                Current band{here ? ` (${num(here)} m)` : ''}
              </button>
              <span className="swr-sep" />
              {plans.map((b) => (
                <button key={b.band} className={`btn ${pick.includes(b.band) ? 'on' : ''}`} aria-pressed={pick.includes(b.band)} disabled={busy || !!b.refused} title={b.refused || `${(b.loHz / 1e6).toFixed(3)}–${(b.hiHz / 1e6).toFixed(3)} MHz, about ${b.seconds.toFixed(0)} s`} onClick={() => toggle(b.band)}>
                  {num(b.band)}
                </button>
              ))}
              <span className="swr-sep" />
              <button className="btn" disabled={busy || !amateur.length} onClick={() => setChosen(amateur)} title="Every amateur band this radio can be swept on (11 m, CB, by its own button)">
                All
              </button>
              <button className="btn" disabled={busy || !pick.length} onClick={() => setChosen([])}>
                None
              </button>
            </div>
            <div className="swr-go">
              <span className="seg" title="How many frequencies are measured in each band">
                <button className={fine ? '' : 'on'} aria-pressed={!fine} disabled={busy} onClick={() => setFine(false)}>
                  Normal ({POINTS.normal} points)
                </button>
                <button className={fine ? 'on' : ''} aria-pressed={fine} disabled={busy} onClick={() => setFine(true)}>
                  Fine ({POINTS.fine})
                </button>
              </span>
              <Limit max={max} onChange={setMax} />
              <span className="txh-grow" />
              {busy ? (
                <>
                  <span className="swr-busy" role="status">
                    {st.phase === 'measuring' ? <span className="txl-dot" /> : null}
                    {num(st.now || st.asked[0] || '')} m{total > 1 ? ` (${nth} of ${total})` : ''}
                  </span>
                  <button className="btn danger swr-start" onClick={S.stop}>
                    Stop
                  </button>
                </>
              ) : (
                <button className="btn on swr-start" disabled={!!why || !pick.length} title={why || (pick.length ? undefined : 'Choose a band first')} onClick={go}>
                  Sweep {pick.length === 1 ? `${num(pick[0]!)} m` : pick.length ? `${pick.length} bands` : ''}
                </button>
              )}
            </div>
            <p className="swr-about">
              {why ||
                `A steady tone of about 50 mW${pick.length ? ` for about ${secs.toFixed(0)} s` : ''}, an external amplifier’s PTT held off. It listens first and keeps off signals it hears. Safe into any load, or none.${st.plan?.filters ? '' : ' No filter board is set up for this radio.'}`}
            </p>
            {(err || (!busy && !past && st.reason)) && <p className="picker-error">{err || (st.phase === 'refused' ? `It can’t start: ${st.reason}` : st.reason === 'stopped' ? 'Stopped: what was measured is kept' : `Stopped: ${st.reason}`)}</p>}
          </div>
          {browse && (
            <SavedList
              list={list}
              shown={shownId}
              under={under?.id ?? 0}
              onShow={(i) =>
                void S.get(i.id).then((s) => {
                  setPast(s);
                  setBig(null);
                  if (under?.id === s.id) setUnder(null);
                }, fail)
              }
              onUnder={(i) => (under?.id === i.id ? setUnder(null) : void S.get(i.id).then(setUnder, fail))}
              onName={(i, name) =>
                void S.rename(i.id, name).then(() => {
                  refresh();
                  if (past?.id === i.id) setPast({ ...past, name });
                  if (under?.id === i.id) setUnder({ ...under, name });
                }, fail)
              }
              onDelete={(i) =>
                void S.remove(i.id).then(() => {
                  refresh();
                  if (past?.id === i.id) setPast(null);
                  if (under?.id === i.id) setUnder(null);
                  if (st.saved === i.id) useSwr.setState({ saved: 0, bands: [], phase: 'idle', reason: '' });
                }, fail)
              }
            />
          )}
          {bands.length > 0 && (
            <div className="swr-legend">
              <span>
                <i style={{ background: SERIES_COLORS[0] }} /> {past ? label(past) : busy ? 'This sweep' : info?.name || 'This sweep'}
              </span>
              {under && (
                <span>
                  <i className="dash" style={{ color: SERIES_COLORS[1] }} /> {label(under)}
                  <button className="btn" aria-label="Stop comparing" title="Stop comparing" onClick={() => setUnder(null)}>
                    ✕
                  </button>
                </span>
              )}
              <span className="swr-kinds" title="The band plan, along each chart’s frequencies">
                {bandplan.SEG_KINDS.map((k) => (
                  <span key={k}>
                    <i style={{ background: `var(--seg-${k})` }} /> {bandplan.SEG_NAMES[k]}
                  </span>
                ))}
              </span>
              <span className="txh-grow" />
              {past && (
                <button className="btn" onClick={() => setPast(null)}>
                  {st.bands.length ? 'Back to this sweep' : 'Close it'}
                </button>
              )}
              {!busy && (
                <>
                  <button className="btn" onClick={() => setShoot(visible)} title="The charts shown, in one picture (PNG)">
                    {visible.length > 1 ? 'Save charts' : 'Save chart'}
                  </button>
                  <button className="btn" onClick={() => downloadText(ref.current, file(what().at, visible, 'csv'), S.csv(visible, what()))} title="Every reading: frequency, forward and reflected power, SWR, return loss and the meter’s counts">
                    Save CSV
                  </button>
                </>
              )}
            </div>
          )}
          <div className={`swr-grid-of ${visible.length + waiting.length === 1 ? 'one' : ''}`}>
            {visible.map((b) => (
              <BandCard key={b.band} b={b} under={beneath(b.band)} max={max} top={top} active={busy && !past && b.band === st.now} big={visible.length === 1 && waiting.length === 0} onBig={bands.length > 1 && !busy ? () => setBig(big ? null : b.band) : null} onTune={onTune} onImage={!busy && visible.length > 1 ? () => setShoot([b]) : null} />
            ))}
            {waiting.length > 0 && bands.length > 0 && <p className="swr-next">Next: {waiting.map((b) => `${num(b)} m`).join(', ')}</p>}
          </div>
          {!bands.length && !browse && !busy && <p className="picker-empty">Each band gets a chart of its SWR, with the lowest, the highest and the part of it that’s usable.</p>}
        </div>
        {shoot && (
          <div className="swr-shoot" aria-hidden="true">
            {shoot.map((b) => (
              <div key={b.band} data-shoot={b.band} style={{ width: shoot.length > 1 ? 620 : 900 }}>
                <Chart b={b} under={beneath(b.band)} max={max} top={top} height={shoot.length > 1 ? 250 : 380} onTune={() => {}} />
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
