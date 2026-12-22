// The logbook analytics' charts: drawn here as SVG (no chart library), each in a card with its title, a line saying
// what it shows, a tooltip on hover, and its numbers as a table at a click (Table).
//
// Colour by its job: a series (a mode group, a band) takes its slot of the categorical palette, in a fixed order, and
// keeps it whatever is filtered; a count (heatmaps, the map, the rose) one blue ramp, dark for few to light for many;
// a difference (reports) blue for better, red for worse, from a grey nothing. Text is always the page's text colours.

import { themeNow, themeOf, varsOf } from '../engine/theme';
import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { toCsv } from '../engine/logstats';
import { save as savePng, times } from './swrimage';
import { winOf } from './winof';

// ---------------------------------------------------------------------------------------------------------------
// Colours (validated against the cards' surface, #1a1e22: dark mode)

/** The categorical slots, in order: never cycled; past them, "Other". */
export const SERIES = ['#338ced', '#e76624', '#00a888', '#d28e05', '#e24d8b', '#0aac23', '#9887ef'];
export const OTHER = '#6b737b';
/** The blue ramp, few (dark, near the surface) to many (light); on a light page the other way (rampOf). */
const RAMP = ['#0e3d7e', '#0f4a96', '#1757ac', '#1b64be', '#2370cd', '#257de0', '#338ced', '#519ced', '#6aabf1', '#84b9f3', '#9dc8f7', '#b6d5f8', '#cce3fd'];
export const BETTER = '#338ced';
export const WORSE = '#eb6263';

/** A count's colour on the ramp (0 none: null), by its share of the most (square root: a few big cells don't leave
 *  the rest all dark). */
export function rampOf(v: number, max: number, light = !!themeOf(themeNow()).light): string | null {
  if (!v || !max) return null;
  const f = Math.sqrt(v / max);
  const i = Math.min(RAMP.length - 1, Math.round(f * (RAMP.length - 1)));
  return RAMP[light ? RAMP.length - 1 - i : i]!;
}

/** Text that sits on a ramp colour: dark on the light end. */
export const inkOn = (c: string | null) => (c && RAMP.indexOf(c) >= 8 ? '#0b0d0f' : c ? '#e6e9ec' : 'var(--text-1)');

export const fmt = (n: number) => (Number.isFinite(n) ? n.toLocaleString('en-GB') : '—');

// ---------------------------------------------------------------------------------------------------------------
// The card

export interface TableData {
  head: string[];
  rows: (string | number)[][];
  /** Columns aligned right (numbers): by index. */
  num?: number[];
}

/** What an export's file is named by and its picture says: the logbook, what's shown. */
export interface ExportInfo {
  /** For file names ("main-last-30-days"). */
  base: string;
  /** For a picture's heading ("Main · M9PSY · last 30 days · 20m · FT8"). */
  heading: string;
}
export const ExportCtx = createContext<ExportInfo>({ base: 'logbook', heading: 'Logbook' });

export const slug = (s: string) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');

/** A file saved from the box's window. */
export function download(near: Element, name: string, body: string, type: string): void {
  const doc = near.ownerDocument;
  const a = doc.createElement('a');
  // (a CSV starts with a byte-order mark: Excel reads it as UTF-8 then, °, – and accented names intact)
  a.href = URL.createObjectURL(new Blob([type === 'text/csv' ? `\ufeff${body}` : body], { type }));
  a.download = name;
  a.click();
  window.setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
}

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const STYLED = ['fill', 'stroke', 'stroke-width', 'stroke-dasharray', 'opacity', 'font-family', 'font-size', 'font-weight'];

/** The chart's SVG (the first in `box`) as a PNG, with its title, what's shown and when above it. Its styles written
 *  into it (the page's own aren't there when it's drawn alone). */
export async function chartPng(box: HTMLElement, title: string, info: ExportInfo): Promise<void> {
  const svg = box.querySelector('svg');
  if (!svg) return;
  const win = winOf(box);
  const clone = svg.cloneNode(true) as SVGSVGElement;
  const from = [svg, ...svg.querySelectorAll('*')];
  const to = [clone, ...clone.querySelectorAll('*')];
  from.forEach((el, i) => {
    const cs = win.getComputedStyle(el);
    const t = to[i] as SVGElement;
    for (const k of STYLED) t.style.setProperty(k, cs.getPropertyValue(k));
  });
  const w = svg.width.baseVal.value;
  const h = svg.height.baseVal.value;
  const PAD = 16;
  // (the legend, if any, drawn in a row under the heading)
  const keys = [...box.querySelectorAll('.ls-legend span')].map((el) => ({ name: el.textContent ?? '', colour: win.getComputedStyle(el.querySelector('i')!).backgroundColor }));
  const TOP = keys.length ? 78 : 58;
  const W = w + 2 * PAD;
  const H = h + TOP + PAD + 18;
  clone.setAttribute('x', String(PAD));
  clone.setAttribute('y', String(TOP));
  const SANS = "'IBM Plex Sans', system-ui, sans-serif";
  // (the theme's own colours: the chart's are, written into it above)
  const v = varsOf(themeNow());
  const out =
    `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}">` +
    `<rect width="${W}" height="${H}" fill="${v['--bg-1']}"/>` +
    `<text x="${PAD}" y="26" fill="${v['--text-1']}" font-family="${SANS}" font-size="16" font-weight="600">${esc(title)}</text>` +
    `<text x="${PAD}" y="46" fill="${v['--text-2']}" font-family="${SANS}" font-size="12">${esc(info.heading)}</text>` +
    (() => {
      let x = PAD;
      return keys
        .map((k) => {
          const g = `<rect x="${x}" y="57" width="10" height="10" rx="2" fill="${k.colour}"/><text x="${x + 15}" y="66" fill="${v['--text-2']}" font-family="${SANS}" font-size="12">${esc(k.name)}</text>`;
          x += 28 + k.name.length * 7;
          return g;
        })
        .join('');
    })() +
    new XMLSerializer().serializeToString(clone) +
    `<text x="${PAD}" y="${H - 10}" fill="${v['--text-3']}" font-family="${SANS}" font-size="10">hl2trx · ${esc(times(Date.now()))}</text>` +
    `</svg>`;
  await savePng(box, `${info.base}-${slug(title)}.png`, { svg: out, w: W, h: H });
}

/** A chart's card: a title, a line saying what it shows, the chart or its table; its numbers to a CSV, its chart to
 *  a PNG. `wide`: the whole row. */
export function Card({
  title,
  note,
  table,
  wide,
  tools,
  empty,
  png = true,
  children,
}: {
  title: string;
  note?: ReactNode;
  table?: TableData;
  wide?: boolean;
  tools?: ReactNode;
  /** Said instead of the chart when there's nothing to show. */
  empty?: string | false;
  /** A picture of it can be saved (not a map: its tiles are another site's). */
  png?: boolean;
  children: ReactNode;
}) {
  const [asTable, setAsTable] = useState(false);
  const info = useContext(ExportCtx);
  const body = useRef<HTMLDivElement>(null);
  return (
    <section className={`ls-card ${wide ? 'wide' : ''}`} aria-label={title}>
      <header className="ls-card-h">
        <h3>{title}</h3>
        <span className="ls-card-tools">
          {tools}
          {table && !empty && (
            <button
              type="button"
              className="btn ls-x"
              title="Save these numbers as a CSV file (a spreadsheet opens it)"
              onClick={(e) => download(e.currentTarget, `${info.base}-${slug(title)}.csv`, toCsv(table.head, table.rows), 'text/csv')}
            >
              CSV
            </button>
          )}
          {png && !empty && !asTable && (
            <button type="button" className="btn ls-x" title="Save this chart as a picture (PNG), with its title and what it shows" onClick={() => body.current && void chartPng(body.current, title, info)}>
              PNG
            </button>
          )}
          {table && !empty && (
            <span className="seg" role="radiogroup" aria-label={`${title}: shown as`}>
              <button type="button" role="radio" aria-checked={!asTable} className={`btn ${!asTable ? 'on' : ''}`} onClick={() => setAsTable(false)}>
                Chart
              </button>
              <button type="button" role="radio" aria-checked={asTable} className={`btn ${asTable ? 'on' : ''}`} onClick={() => setAsTable(true)}>
                Table
              </button>
            </span>
          )}
        </span>
      </header>
      {note && <p className="ls-note">{note}</p>}
      <div ref={body} className="ls-body">
        {empty ? <div className="ls-empty">{empty}</div> : asTable && table ? <DataTable t={table} /> : children}
      </div>
    </section>
  );
}

/** A table: sorted by a click on a column's head (again: the other way). */
export function DataTable({ t, max = 400, initial }: { t: TableData; max?: number; initial?: { col: number; desc: boolean } }) {
  const [sort, setSort] = useState<{ col: number; desc: boolean } | null>(initial ?? null);
  const rows = sort
    ? [...t.rows].sort((a, b) => {
        const x = a[sort.col]!;
        const y = b[sort.col]!;
        const c = typeof x === 'number' && typeof y === 'number' ? x - y : String(x).localeCompare(String(y), 'en', { numeric: true });
        return sort.desc ? -c : c;
      })
    : t.rows;
  return (
    <div className="ls-table-box">
      <table className="ls-table">
        <thead>
          <tr>
            {t.head.map((h, i) => (
              <th
                key={i}
                className={t.num?.includes(i) ? 'n' : ''}
                aria-sort={sort?.col === i ? (sort.desc ? 'descending' : 'ascending') : undefined}
                onClick={() => setSort((s) => (s?.col === i ? { col: i, desc: !s.desc } : { col: i, desc: !!t.num?.includes(i) }))}
                title="Sort by this"
              >
                {h}
                {sort?.col === i ? (sort.desc ? ' ▾' : ' ▴') : ''}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.slice(0, max).map((r, i) => (
            <tr key={i}>
              {r.map((c, j) => (
                <td key={j} className={t.num?.includes(j) ? 'n' : ''}>
                  {typeof c === 'number' ? fmt(c) : c}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      {rows.length > max && <div className="dim ls-more">… and {fmt(rows.length - max)} more</div>}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Sizes and the tooltip

/** The element's width, followed (in a popout too). */
export function useWidth<T extends HTMLElement>(min = 240): [React.RefObject<T | null>, number] {
  const ref = useRef<T>(null);
  const [w, setW] = useState(600);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    setW(Math.max(min, el.clientWidth));
    const ro = new (winOf(el).ResizeObserver)(() => setW(Math.max(min, el.clientWidth)));
    ro.observe(el);
    return () => ro.disconnect();
  }, [min]);
  return [ref, w];
}

interface TipAt {
  x: number;
  y: number;
  body: ReactNode;
}

/** A tooltip in a chart's box: `show` at the pointer, `hide`. Kept inside the box. */
export function useTip(shared?: React.RefObject<HTMLDivElement | null>): {
  box: React.RefObject<HTMLDivElement | null>;
  tip: ReactNode;
  show: (e: React.PointerEvent | React.MouseEvent, body: ReactNode) => void;
  hide: () => void;
} {
  const own = useRef<HTMLDivElement>(null);
  const box = shared ?? own;
  const [at, setAt] = useState<TipAt | null>(null);
  const show = (e: React.PointerEvent | React.MouseEvent, body: ReactNode) => {
    const r = box.current?.getBoundingClientRect();
    if (!r) return;
    setAt({ x: e.clientX - r.left, y: e.clientY - r.top, body });
  };
  const hide = () => setAt(null);
  const w = box.current?.clientWidth ?? 600;
  const tip = at ? (
    <div className="ls-tip" role="tooltip" style={{ left: Math.min(at.x + 12, w - 190), top: at.y + 14 }}>
      {at.body}
    </div>
  ) : null;
  return { box, tip, show, hide };
}

/** A tooltip's lines: a heading, then label: value rows (a swatch beside each, if coloured). */
export function TipBody({ head, rows }: { head: ReactNode; rows: [string, ReactNode, string?][] }) {
  return (
    <>
      <div className="ls-tip-h">{head}</div>
      {rows.map(([l, v, c], i) => (
        <div key={i} className="ls-tip-r">
          {c && <i style={{ background: c }} />}
          <span>{l}</span>
          <b>{v}</b>
        </div>
      ))}
    </>
  );
}

/** Round steps for an axis: about `n` from 0 to past `max`. */
export function ticks(max: number, n = 4): number[] {
  if (max <= 0) return [0, 1];
  const raw = max / n;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? raw;
  const st = Math.max(step, 1);
  const out: number[] = [];
  for (let v = 0; v < max + st; v += st) out.push(v);
  return out;
}

/** A bar's path, anchored at its base, its end rounded (r ≤ 4): up from y0 (vertical), or right from x0. */
function barUp(x: number, y: number, w: number, h: number, round: boolean): string {
  const r = round ? Math.min(4, w / 2, h) : 0;
  return `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h}Z`;
}
function barRight(x: number, y: number, w: number, h: number): string {
  const r = Math.min(4, h / 2, w);
  return `M${x},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h - r}Q${x + w},${y + h} ${x + w - r},${y + h}H${x}Z`;
}
function barLeft(x: number, y: number, w: number, h: number): string {
  const r = Math.min(4, h / 2, w);
  return `M${x + w},${y}H${x + r}Q${x},${y} ${x},${y + r}V${y + h - r}Q${x},${y + h} ${x + r},${y + h}H${x + w}Z`;
}

/** A legend: a swatch and each series' name. */
export function Legend({ items }: { items: { name: string; colour: string }[] }) {
  if (items.length < 2) return null;
  return (
    <div className="ls-legend">
      {items.map((s) => (
        <span key={s.name}>
          <i style={{ background: s.colour }} />
          {s.name}
        </span>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Columns (over time, or a histogram), stacked by series

export interface Column {
  label: string;
  /** For the tooltip. */
  long: string;
  values: number[];
}

/** Columns: stacked by series, or `grouped` side by side; `maxY` a scale shared with another chart. */
export function Columns({
  cols,
  series,
  height = 200,
  unit = 'QSO',
  every,
  maxY,
  grouped,
}: {
  cols: Column[];
  series: { name: string; colour: string }[];
  height?: number;
  unit?: string;
  every?: number;
  maxY?: number;
  grouped?: boolean;
}) {
  const [ref, w] = useWidth<HTMLDivElement>();
  const { tip, show, hide } = useTip(ref);
  const [hot, setHot] = useState(-1);
  const PAD = { l: 38, r: 8, t: 8, b: 22 };
  const totals = cols.map((c) => c.values.reduce((a, b) => a + b, 0));
  const max = maxY ?? Math.max(1, ...(grouped ? cols.flatMap((c) => c.values) : totals));
  const tk = ticks(max);
  const top = tk.at(-1)!;
  const iw = w - PAD.l - PAD.r;
  const ih = height - PAD.t - PAD.b;
  const step = iw / Math.max(1, cols.length);
  const bw = Math.max(1, Math.min(24, step * 0.78));
  const y = (v: number) => PAD.t + ih - (v / top) * ih;
  // (labels: about one every 56 px)
  const labelEvery = every ?? Math.max(1, Math.ceil(56 / step));
  return (
    <div ref={ref} className="ls-chart" onPointerLeave={() => (hide(), setHot(-1))}>
      <svg width={w} height={height} role="img" aria-label={`${cols.length} columns, the most ${fmt(max)}`}>
        {tk.map((v) => (
          <g key={v}>
            <line x1={PAD.l} x2={w - PAD.r} y1={y(v)} y2={y(v)} className={v === 0 ? 'ls-base' : 'ls-grid'} />
            <text x={PAD.l - 6} y={y(v) + 4} className="ls-ax" textAnchor="end">
              {fmt(v)}
            </text>
          </g>
        ))}
        {cols.map((c, i) => {
          const x = PAD.l + i * step + (step - bw) / 2;
          let acc = 0;
          const last = c.values.reduce((l, v, k) => (v ? k : l), -1);
          const gw = Math.max(1, (bw - 2 * (c.values.length - 1)) / c.values.length);
          return (
            <g key={i} opacity={hot >= 0 && hot !== i ? 0.55 : 1}>
              {grouped && c.values.map((v, k) => (v ? <path key={k} d={barUp(x + k * (gw + 2), y(v), gw, y(0) - y(v), true)} fill={series[k]?.colour ?? OTHER} /> : null))}
              {!grouped && c.values.map((v, k) => {
                if (!v) return null;
                const y1 = y(acc + v);
                const h = y(acc) - y1;
                acc += v;
                // (a 2 px gap between stacked parts: the surface's colour)
                return <path key={k} d={barUp(x, y1, bw, Math.max(0.5, h), k === last)} fill={series[k]?.colour ?? OTHER} stroke="var(--bg-1)" strokeWidth={c.values.filter(Boolean).length > 1 ? 1 : 0} />;
              })}
              {i % labelEvery === 0 && (
                <text x={PAD.l + i * step + step / 2} y={height - 6} className="ls-ax" textAnchor="middle">
                  {c.label}
                </text>
              )}
              <rect
                x={PAD.l + i * step}
                y={PAD.t}
                width={step}
                height={ih}
                fill="transparent"
                onPointerMove={(e) => {
                  setHot(i);
                  show(
                    e,
                    <TipBody
                      head={c.long}
                      rows={[
                        ...(series.length > 1 ? series.map((s, k) => [s.name, fmt(c.values[k] ?? 0), s.colour] as [string, string, string]).filter((r, k) => c.values[k]) : []),
                        ['Total', `${fmt(totals[i]!)} ${unit}${totals[i] === 1 ? '' : 's'}`],
                      ]}
                    />,
                  );
                }}
              />
            </g>
          );
        })}
      </svg>
      {tip}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Ranked horizontal bars

export interface HRow {
  /** Its name (and the tooltip's heading). */
  name: string;
  value: number;
  colour?: string;
  /** A second line in the tooltip. */
  more?: string;
}

export function HBars({ rows, total, unit = 'QSO' }: { rows: HRow[]; total?: number; unit?: string }) {
  const [ref, w] = useWidth<HTMLDivElement>();
  const { tip, show, hide } = useTip(ref);
  const [hot, setHot] = useState(-1);
  const ROW = 24;
  const longest = Math.max(3, ...rows.map((r) => r.name.length));
  const LABEL = Math.min(180, w * 0.36, 14 + longest * 6.6);
  const VAL = 70;
  const max = Math.max(1, ...rows.map((r) => r.value));
  const iw = Math.max(20, w - LABEL - VAL - 8);
  const sum = total ?? rows.reduce((a, r) => a + r.value, 0);
  // (a name too long for its room: cut, the whole of it in the tooltip)
  const room = Math.floor((LABEL - 10) / 6.6);
  return (
    <div ref={ref} className="ls-chart" onPointerLeave={() => (hide(), setHot(-1))}>
      <svg width={w} height={rows.length * ROW + 2} role="img" aria-label={`${rows.length} bars, the most ${fmt(max)}`}>
        {rows.map((r, i) => {
          const y = i * ROW;
          const len = Math.max(2, (r.value / max) * iw);
          return (
            <g
              key={i}
              opacity={hot >= 0 && hot !== i ? 0.6 : 1}
              onPointerMove={(e) => (
                setHot(i),
                show(e, <TipBody head={r.name} rows={[[`${unit}s`, fmt(r.value)], ['Share', `${sum ? ((100 * r.value) / sum).toFixed(1) : 0}%`], ...(r.more ? ([['', r.more]] as [string, string][]) : [])]} />)
              )}
            >
              <rect x={0} y={y} width={w} height={ROW} fill="transparent" />
              <text x={LABEL - 8} y={y + ROW / 2 + 4} className="ls-ax ls-ax-row" textAnchor="end">
                {r.name.length > room ? `${r.name.slice(0, room - 1)}…` : r.name}
              </text>
              <path d={barRight(LABEL, y + 6, len, 12)} fill={r.colour ?? SERIES[0]} />
              <text x={LABEL + len + 6} y={y + ROW / 2 + 4} className="ls-ax ls-ax-v">
                {fmt(r.value)}
                {sum ? <tspan className="ls-ax"> {Math.round((100 * r.value) / sum)}%</tspan> : null}
              </text>
            </g>
          );
        })}
      </svg>
      {tip}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// A heatmap: rows by columns, counts on the blue ramp

export function Heat({
  rows,
  cols,
  cells,
  rowName,
  colName,
  colLabel,
  every = 1,
  totals = true,
  cellH = 22,
  values = false,
}: {
  rows: string[];
  cols: string[];
  cells: number[][];
  rowName: (r: string) => string;
  colName: (c: string) => string;
  colLabel?: (c: string, i: number) => string;
  every?: number;
  totals?: boolean;
  cellH?: number;
  /** The count written in each cell (few columns). */
  values?: boolean;
}) {
  const [ref, w] = useWidth<HTMLDivElement>();
  const { tip, show, hide } = useTip(ref);
  const LEFT = 56;
  const RIGHT = totals ? 50 : 6;
  const TOP = 18;
  const max = Math.max(1, ...cells.flat());
  const cw = (w - LEFT - RIGHT) / Math.max(1, cols.length);
  const height = TOP + rows.length * cellH + 26;
  const rowTotal = cells.map((r) => r.reduce((a, b) => a + b, 0));
  return (
    <div ref={ref} className="ls-chart" onPointerLeave={hide}>
      <svg width={w} height={height} role="img" aria-label={`${rows.length} rows by ${cols.length} columns, the most ${fmt(max)}`}>
        {cols.map((c, j) =>
          j % every === 0 ? (
            <text key={c} x={LEFT + j * cw + cw / 2} y={12} className="ls-ax" textAnchor="middle">
              {colLabel ? colLabel(c, j) : c}
            </text>
          ) : null,
        )}
        {totals && (
          <text x={w - 4} y={12} className="ls-ax" textAnchor="end">
            Total
          </text>
        )}
        {rows.map((r, i) => (
          <g key={r}>
            <text x={LEFT - 6} y={TOP + i * cellH + cellH / 2 + 4} className="ls-ax ls-ax-row" textAnchor="end">
              {r}
            </text>
            {cols.map((c, j) => {
              const v = cells[i]![j]!;
              const fill = rampOf(v, max);
              return (
                <g key={c}>
                  <rect
                    x={LEFT + j * cw + 1}
                    y={TOP + i * cellH + 1}
                    width={Math.max(1, cw - 2)}
                    height={cellH - 2}
                    rx={2}
                    fill={fill ?? 'var(--bg-2)'}
                    onPointerMove={(e) => show(e, <TipBody head={`${rowName(r)} · ${colName(c)}`} rows={[['QSOs', fmt(v)], ['Of the row', `${rowTotal[i] ? Math.round((100 * v) / rowTotal[i]!) : 0}%`]]} />)}
                  />
                  {values && v > 0 && cw >= 22 && (
                    <text x={LEFT + j * cw + cw / 2} y={TOP + i * cellH + cellH / 2 + 4} textAnchor="middle" className="ls-cellv" fill={inkOn(fill)}>
                      {fmt(v)}
                    </text>
                  )}
                </g>
              );
            })}
            {totals && (
              <text x={w - 4} y={TOP + i * cellH + cellH / 2 + 4} className="ls-ax ls-ax-row" textAnchor="end">
                {fmt(rowTotal[i]!)}
              </text>
            )}
          </g>
        ))}
        <RampKey x={LEFT} y={TOP + rows.length * cellH + 8} max={max} />
      </svg>
      {tip}
    </div>
  );
}

/** The ramp's key: few to many. */
function RampKey({ x, y, max }: { x: number; y: number; max: number }) {
  const n = RAMP.length;
  return (
    <g aria-hidden>
      <text x={x} y={y + 10} className="ls-ax" textAnchor="start">
        1
      </text>
      {(themeOf(themeNow()).light ? [...RAMP].reverse() : RAMP).map((c, i) => (
        <rect key={c} x={x + 14 + i * 10} y={y + 2} width={10} height={9} fill={c} />
      ))}
      <text x={x + 18 + n * 10} y={y + 10} className="ls-ax">
        {fmt(max)} QSOs
      </text>
    </g>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// A line over time (one measure: running totals, a rate), the crosshair on hover

export function Line({ pts, height = 150, colour = SERIES[0]!, label, valueName, timeLabel }: { pts: { t: number; v: number }[]; height?: number; colour?: string; label: string; valueName: string; timeLabel: (t: number) => string }) {
  const [ref, w] = useWidth<HTMLDivElement>();
  const { tip, show, hide } = useTip(ref);
  const [hot, setHot] = useState<number | null>(null);
  const PAD = { l: 38, r: 10, t: 10, b: 22 };
  if (!pts.length) return <div className="ls-empty">Nothing</div>;
  const t0 = pts[0]!.t;
  const t1 = Math.max(pts.at(-1)!.t, t0 + 1);
  const max = Math.max(1, ...pts.map((p) => p.v));
  const tk = ticks(max, 3);
  const top = tk.at(-1)!;
  const iw = w - PAD.l - PAD.r;
  const ih = height - PAD.t - PAD.b;
  const x = (t: number) => PAD.l + ((t - t0) / (t1 - t0)) * iw;
  const y = (v: number) => PAD.t + ih - (v / top) * ih;
  // (a step line: each value holds until the next)
  let d = `M${x(pts[0]!.t)},${y(pts[0]!.v)}`;
  for (let i = 1; i < pts.length; i++) d += `H${x(pts[i]!.t)}V${y(pts[i]!.v)}`;
  const area = `${d}V${y(0)}H${x(pts[0]!.t)}Z`;
  const p = hot === null ? null : pts[hot]!;
  const xTicks = [t0, t0 + (t1 - t0) / 2, t1];
  return (
    <div
      ref={ref}
      className="ls-chart"
      onPointerLeave={() => (hide(), setHot(null))}
      onPointerMove={(e) => {
        const r = e.currentTarget.getBoundingClientRect();
        const t = t0 + ((e.clientX - r.left - PAD.l) / iw) * (t1 - t0);
        let lo = 0;
        let hi = pts.length - 1;
        while (lo < hi) {
          const m = (lo + hi + 1) >> 1;
          if (pts[m]!.t <= t) lo = m;
          else hi = m - 1;
        }
        setHot(lo);
        show(e, <TipBody head={timeLabel(pts[lo]!.t)} rows={[[valueName, fmt(pts[lo]!.v), colour]]} />);
      }}
    >
      <svg width={w} height={height} role="img" aria-label={`${label}: ${fmt(pts.at(-1)!.v)} at the end`}>
        {tk.map((v) => (
          <g key={v}>
            <line x1={PAD.l} x2={w - PAD.r} y1={y(v)} y2={y(v)} className={v === 0 ? 'ls-base' : 'ls-grid'} />
            <text x={PAD.l - 6} y={y(v) + 4} className="ls-ax" textAnchor="end">
              {fmt(v)}
            </text>
          </g>
        ))}
        {xTicks.map((t, i) => (
          <text key={i} x={x(t)} y={height - 6} className="ls-ax" textAnchor={i === 0 ? 'start' : i === 2 ? 'end' : 'middle'}>
            {timeLabel(t)}
          </text>
        ))}
        <path d={area} fill={colour} opacity={0.12} />
        <path d={d} fill="none" stroke={colour} strokeWidth={2} strokeLinejoin="round" />
        {p && (
          <>
            <line x1={x(p.t)} x2={x(p.t)} y1={PAD.t} y2={PAD.t + ih} className="ls-cross" />
            <circle cx={x(p.t)} cy={y(p.v)} r={4} fill={colour} stroke="var(--bg-1)" strokeWidth={2} />
          </>
        )}
      </svg>
      {tip}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The bearing rose: 16 sectors from north, each one's length its QSOs

export function Rose({ values, names, size = 260 }: { values: number[]; names: string[]; size?: number }) {
  const { box, tip, show, hide } = useTip();
  const [hot, setHot] = useState(-1);
  const c = size / 2;
  const R = c - 24;
  const max = Math.max(1, ...values);
  const total = values.reduce((a, b) => a + b, 0);
  const sector = (i: number, r: number) => {
    const a0 = ((i * 22.5 - 10) * Math.PI) / 180;
    const a1 = ((i * 22.5 + 10) * Math.PI) / 180;
    const p = (a: number, rr: number) => `${c + rr * Math.sin(a)},${c - rr * Math.cos(a)}`;
    return `M${c},${c}L${p(a0, r)}A${r},${r} 0 0 1 ${p(a1, r)}Z`;
  };
  return (
    <div ref={box} className="ls-chart ls-rose" onPointerLeave={() => (hide(), setHot(-1))}>
      <svg width={size} height={size} role="img" aria-label="QSOs by bearing">
        {[0.25, 0.5, 0.75, 1].map((f) => (
          <circle key={f} cx={c} cy={c} r={R * f} className="ls-grid" fill="none" />
        ))}
        {[0, 4, 8, 12].map((i) => (
          <text key={i} x={c + (R + 13) * Math.sin((i * 22.5 * Math.PI) / 180)} y={c - (R + 13) * Math.cos((i * 22.5 * Math.PI) / 180) + 4} className="ls-ax" textAnchor="middle">
            {names[i]}
          </text>
        ))}
        {values.map((v, i) => (
          <path
            key={i}
            d={sector(i, Math.max(v ? 3 : 0, Math.sqrt(v / max) * R))}
            fill={SERIES[0]}
            opacity={hot >= 0 && hot !== i ? 0.5 : 1}
            stroke="var(--bg-1)"
            strokeWidth={1}
          />
        ))}
        {values.map((v, i) => (
          <path
            key={`h${i}`}
            d={sector(i, R)}
            fill="transparent"
            onPointerMove={(e) => (setHot(i), show(e, <TipBody head={`${names[i]} (${Math.round(i * 22.5)}°)`} rows={[['QSOs', fmt(v)], ['Share', `${total ? Math.round((100 * v) / total) : 0}%`]]} />))}
          />
        ))}
      </svg>
      {tip}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Diverging bars: a difference each side of nothing (blue better, red worse)

export function Diverging({ rows, unit, better, worse }: { rows: { label: string; value: number; more: string }[]; unit: string; better: string; worse: string }) {
  const [ref, w] = useWidth<HTMLDivElement>();
  const { tip, show, hide } = useTip(ref);
  const ROW = 26;
  const LABEL = 54;
  const lim = Math.max(3, ...rows.map((r) => Math.abs(r.value)));
  const iw = w - LABEL - 60;
  const mid = LABEL + iw / 2;
  const sx = (v: number) => (v / lim) * (iw / 2);
  const height = rows.length * ROW + 22;
  return (
    <div ref={ref} className="ls-chart" onPointerLeave={hide}>
      <svg width={w} height={height} role="img" aria-label="Differences by band">
        <text x={mid - 6} y={12} className="ls-ax" textAnchor="end">
          ◂ {worse}
        </text>
        <text x={mid + 6} y={12} className="ls-ax">
          {better} ▸
        </text>
        <line x1={mid} x2={mid} y1={16} y2={height - 4} stroke="#383838" strokeWidth={2} />
        {rows.map((r, i) => {
          const y = 20 + i * ROW;
          const len = Math.abs(sx(r.value));
          return (
            <g key={r.label} onPointerMove={(e) => show(e, <TipBody head={r.label} rows={[[`Median difference`, `${r.value > 0 ? '+' : ''}${r.value.toFixed(1)} ${unit}`], ['', r.more]]} />)}>
              <rect x={0} y={y} width={w} height={ROW} fill="transparent" />
              <text x={LABEL - 6} y={y + ROW / 2 + 4} className="ls-ax ls-ax-row" textAnchor="end">
                {r.label}
              </text>
              {r.value === 0 ? (
                <circle cx={mid} cy={y + ROW / 2} r={3} fill="#5a6168" />
              ) : r.value > 0 ? (
                <path d={barRight(mid + 1, y + 7, len, 12)} fill={BETTER} />
              ) : (
                <path d={barLeft(mid - 1 - len, y + 7, len, 12)} fill={WORSE} />
              )}
              <text x={r.value >= 0 ? mid + len + 6 : mid - len - 6} y={y + ROW / 2 + 4} className="ls-ax" textAnchor={r.value >= 0 ? 'start' : 'end'}>
                {`${r.value > 0 ? '+' : ''}${r.value.toFixed(1)}`}
              </text>
            </g>
          );
        })}
      </svg>
      {tip}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The calendar: a column a week, a row a day (Monday first), each day by its QSOs

export function Calendar({ days, from, to }: { days: Map<number, number>; from: number; to: number }) {
  const [ref, w] = useWidth<HTMLDivElement>();
  const { tip, show, hide } = useTip(ref);
  const DAY = 86_400_000;
  const d0 = Math.floor(from / DAY) * DAY;
  const start = d0 - ((new Date(d0).getUTCDay() + 6) % 7) * DAY;
  const weeks = Math.max(1, Math.ceil((to - start) / (7 * DAY)));
  const LEFT = 30;
  const cell = Math.max(6, Math.min(16, (w - LEFT - 4) / weeks));
  const max = Math.max(1, ...days.values());
  const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  const cells: ReactNode[] = [];
  const months: ReactNode[] = [];
  let lastX = -99;
  let lastW = 0;
  for (let wk = 0; wk < weeks; wk++) {
    const ws = start + wk * 7 * DAY;
    const md = new Date(ws + 6 * DAY);
    const mx = LEFT + wk * cell;
    if (md.getUTCDate() <= 7 && mx - lastX >= lastW && ((lastX = mx), (lastW = md.getUTCMonth() === 0 ? 62 : 30))) months.push(<text key={`m${wk}`} x={LEFT + wk * cell} y={10} className="ls-ax">{`${MONTHS[md.getUTCMonth()]}${md.getUTCMonth() === 0 ? ` ${md.getUTCFullYear()}` : ''}`}</text>);
    for (let d = 0; d < 7; d++) {
      const t = ws + d * DAY;
      if (t < d0 || t >= to) continue;
      const v = days.get(t) ?? 0;
      const dt = new Date(t);
      cells.push(
        <rect
          key={t}
          x={LEFT + wk * cell + 1}
          y={16 + d * cell + 1}
          width={cell - 2}
          height={cell - 2}
          rx={2}
          fill={rampOf(v, max) ?? 'var(--bg-2)'}
          onPointerMove={(e) => show(e, <TipBody head={`${['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'][d]} ${dt.getUTCDate()} ${MONTHS[dt.getUTCMonth()]} ${dt.getUTCFullYear()}`} rows={[['QSOs', fmt(v)]]} />)}
        />,
      );
    }
  }
  return (
    <div ref={ref} className="ls-chart" onPointerLeave={hide}>
      <svg width={w} height={16 + 7 * cell + 26} role="img" aria-label="QSOs a day">
        {months}
        {['Mon', 'Wed', 'Fri'].map((n, i) => (
          <text key={n} x={LEFT - 4} y={16 + i * 2 * cell + cell / 2 + 4} className="ls-ax" textAnchor="end">
            {n}
          </text>
        ))}
        {cells}
        <RampKey x={LEFT} y={16 + 7 * cell + 8} max={max} />
      </svg>
      {tip}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Headline figures and progress

export function Tile({ label, value, sub, title }: { label: string; value: ReactNode; sub?: ReactNode; title?: string }) {
  return (
    <div className="ls-tile" title={title}>
      <span className="ls-tile-l">{label}</span>
      <b className="ls-tile-v">{value}</b>
      {sub !== undefined && <span className="ls-tile-s">{sub}</span>}
    </div>
  );
}

/** Progress towards an award: worked (and confirmed inside it), out of its total. */
export function Meter({ name, what, worked, confirmed, of, showConfirmed }: { name: string; what: string; worked: number; confirmed: number; of: number; showConfirmed: boolean }) {
  const top = of || Math.max(1, worked);
  return (
    <div className="ls-meter" title={`${what}: ${fmt(worked)} worked${showConfirmed ? `, ${fmt(confirmed)} confirmed` : ''}${of ? ` of ${fmt(of)}` : ''}`}>
      <span className="ls-meter-n">
        <b>{name}</b> <span className="dim">{what}</span>
      </span>
      {of ? (
        <span className="ls-meter-bar" role="meter" aria-valuemin={0} aria-valuemax={top} aria-valuenow={worked} aria-label={`${name}: worked`}>
          <i style={{ width: `${(100 * worked) / top}%` }} />
          {showConfirmed && <i className="conf" style={{ width: `${(100 * confirmed) / top}%` }} />}
        </span>
      ) : (
        <span className="dim ls-meter-none">no fixed total</span>
      )}
      <span className="ls-meter-v">
        {fmt(worked)}
        {of ? <span className="dim"> / {fmt(of)}</span> : null}
        {showConfirmed && <small> · {fmt(confirmed)} cfm</small>}
      </span>
    </div>
  );
}

/** Redraws when something outside React changes (the country table arriving). */
export function useBump(on: (f: () => void) => () => void): number {
  const [n, setN] = useState(0);
  useEffect(() => on(() => setN((x) => x + 1)), [on]);
  return n;
}
