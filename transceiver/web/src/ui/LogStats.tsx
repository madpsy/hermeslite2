// The log window's Analytics: a logbook's QSOs counted and drawn. One row of choices at the top scopes everything
// below it (the period, the band, the mode, the time step); pages below for each question: how much and when
// (Summary, Activity), on what (Bands & modes), where (Where), how well heard (Signals), who (Stations), towards what
// (Awards), and how fast (Contest: rates, breaks, the hour-by-hour sheet, for a contest's logbook or any session).
//
// Every chart has its numbers as a table (sortable), to a CSV file, and its picture to a PNG; the QSOs shown go to an
// ADIF or CSV file. The counting is engine/logstats.ts.

import { useEffect, useMemo, useRef, useState } from 'react';
import L from 'leaflet';
import * as cty from '../engine/cty';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as S from '../engine/logstats';
import { useStore } from '../store';
import * as MH from '../engine/maidenhead';
import * as P from '../engine/prefs';
import { useStation } from '../engine/station';
import { gridBounds } from '../engine/worked';
import { useLeaflet } from './leafmap';
import {
  Calendar,
  Card,
  Columns,
  DataTable,
  Diverging,
  ExportCtx,
  HBars,
  Heat,
  Legend,
  Line,
  Meter,
  OTHER,
  Rose,
  SERIES,
  Tile,
  download,
  fmt,
  rampOf,
  slug,
  useBump,
  type Column,
  type ExportInfo,
  type TableData,
} from './LogCharts';

const PAGE = 5000;
const DAY = 86_400_000;

type Tab = 'summary' | 'activity' | 'bands' | 'where' | 'signals' | 'stations' | 'awards' | 'contest';
const TABS: { id: Tab; label: string; title: string }[] = [
  { id: 'summary', label: 'Summary', title: 'The headline figures, the activity, and what the QSOs were on and where' },
  { id: 'activity', label: 'Activity', title: 'When: QSOs over time, the running totals, the days and the hours' },
  { id: 'bands', label: 'Bands & modes', title: 'What each band gave and when, and the modes' },
  { id: 'where', label: 'Where', title: 'The squares on a map, the directions and distances, the countries' },
  { id: 'signals', label: 'Signals', title: 'The reports: how they heard me, how I heard them' },
  { id: 'stations', label: 'Stations', title: 'Who: the stations worked most, new ones, the logbook’s firsts' },
  { id: 'awards', label: 'Awards', title: 'Progress towards DXCC, WAZ, WAC, WAS, squares and WPX: worked and confirmed' },
  { id: 'contest', label: 'Contest', title: 'How fast: rates, operating time and breaks, the hour-by-hour sheet, each band’s QSOs and multipliers' },
];

/** The logbooks' QSOs read (the latest kept, while the logbook hasn't changed). */
const cache = new Map<number, { key: string; rows: LB.QsoRow[] }>();
const keyOf = (b: LB.Book) => `${b.count}|${b.last_ms}`;

async function readAll(book: number, progress: (n: number) => void): Promise<LB.QsoRow[]> {
  const out: LB.QsoRow[] = [];
  for (;;) {
    const last = out.at(-1);
    const at = last ? LF.fromAdif(last.fields.QSO_DATE ?? '', last.fields.TIME_ON ?? '') : NaN;
    const r = await LB.qsos(book, '', PAGE, last && Number.isFinite(at) ? { at, id: last.id } : undefined);
    out.push(...r);
    progress(out.length);
    if (r.length < PAGE) return out;
  }
}

const utc = (t: number) => `${new Date(t).toISOString().slice(0, 16).replace('T', ' ')}Z`;
const dateOf = (t: number) => new Date(t).toISOString().slice(0, 10);
const hm = (ms: number) => {
  const m = Math.round(ms / 60_000);
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`;
};
const pct = (a: number, b: number) => (b ? `${Math.round((100 * a) / b)}%` : '—');
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const day = (t: number) => {
  const d = new Date(t);
  return `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}`;
};

export function LogStats({ book }: { book: LB.Book }) {
  useStore((s) => s.theme); // (the charts' scale goes the other way on a light page)
  const station = useStation();
  const ctyN = useBump(cty.onReady);
  const [rows, setRows] = useState<LB.QsoRow[] | null>(() => (cache.get(book.id)?.key === keyOf(book) ? cache.get(book.id)!.rows : null));
  const [loaded, setLoaded] = useState(0);
  const [err, setErr] = useState<string | null>(null);
  // (a contest's logbook opens on its own page: Contest, unless another was picked for one)
  const tabPref = book.contest ? 'statsTabContest' : 'statsTab';
  const [tab, setTab] = useState<Tab>(() => {
    const v = book.contest ? P.get('statsTabContest') : P.get('statsTab');
    return TABS.some((t) => t.id === v) ? (v as Tab) : 'summary';
  });
  const [period, setPeriod] = useState<S.Period>(() => (S.PERIODS.some((p) => p.id === P.get('statsPeriod')) ? (P.get('statsPeriod') as S.Period) : 'all'));
  const [stepPick, setStepPick] = useState<S.Step | 'auto'>(() => (P.get('statsStep') === 'auto' || S.STEPS.some((s) => s.id === P.get('statsStep')) ? (P.get('statsStep') as S.Step | 'auto') : 'auto'));
  const [split, setSplit] = useState(() => P.get('statsSplit'));
  const [band, setBand] = useState('');
  const [mode, setMode] = useState('');
  const [custom, setCustom] = useState({ from: '', to: '' });
  const [reload, setReload] = useState(0);
  const key = keyOf(book);
  const scroller = useRef<HTMLDivElement>(null);
  // (another page starts at its top)
  useEffect(() => void scroller.current?.scrollTo({ top: 0 }), [tab]);

  useEffect(() => {
    const c = cache.get(book.id);
    if (c?.key === key && !reload) {
      setRows(c.rows);
      return;
    }
    let gone = false;
    setErr(null);
    setLoaded(0);
    readAll(book.id, (n) => !gone && setLoaded(n))
      .then((r) => {
        if (gone) return;
        cache.set(book.id, { key, rows: r });
        setRows(r);
      })
      .catch((e: Error) => !gone && setErr(e.message));
    return () => void (gone = true);
  }, [book.id, key, reload]);

  const myGrid = book.my_grid || station.locator;
  // (the whole logbook, oldest first: its firsts and dupes counted through all of it)
  const all = useMemo(() => (rows ? S.read(rows, cty.lookup, myGrid) : []), [rows, myGrid, ctyN]);
  const now = Date.now();
  const [from, to] = useMemo(() => S.periodSpan(period, all, Math.floor(now / 60_000) * 60_000, custom), [period, all, custom, Math.floor(now / 60_000)]);
  const filter = { fromMs: from, toMs: to, band, mode };
  const qs = useMemo(() => S.filtered(all, filter), [all, from, to, band, mode]);
  const step: S.Step = stepPick === 'auto' ? S.autoStep(Math.max(qs.length ? (qs.at(-1)!.t - qs[0]!.t) : to - from, 1)) : stepPick;
  // (the time axis: the period's own span, or for "All" the QSOs')
  const [t0, t1] = period === 'all' && qs.length ? [qs[0]!.t, qs.at(-1)!.t + 1] : [from, Math.min(to, now + 1)];

  // Colours that follow a series whatever is filtered: the logbook's bands, in band order, the first seven; modes'
  // groups their three.
  const bandColour = useMemo(() => {
    const bs = S.bandsOf(all);
    const top = S.countBy(all, (q) => q.band)
      .slice(0, SERIES.length)
      .map(([b]) => b);
    const m = new Map<string, string>();
    let i = 0;
    for (const b of bs) m.set(b, top.includes(b) ? SERIES[i++]! : OTHER);
    return m;
  }, [all]);

  const bands = S.bandsOf(all);
  const modes = S.countBy(all, (q) => q.mode).map(([m]) => m);
  const periodName = period === 'custom' ? `${custom.from || '…'} to ${custom.to || '…'}` : (S.PERIODS.find((p) => p.id === period)?.label ?? '');
  const scope = [periodName === 'All' ? 'all QSOs' : periodName.toLowerCase(), band, mode ? (S.GROUP_NAME[mode as S.Group] ?? mode) : ''].filter(Boolean).join(' · ');
  const info: ExportInfo = {
    base: slug(`${book.name}-${period === 'all' ? 'all' : periodName}${band ? `-${band}` : ''}${mode ? `-${mode}` : ''}`),
    heading: `${book.name}${book.station_call ? ` · ${book.station_call}` : ''}${book.contest ? ` · ${book.contest}` : ''} · ${scope} · ${fmt(qs.length)} QSOs`,
  };

  const put = {
    tab: (v: Tab) => (tabPref === 'statsTabContest' ? P.put('statsTabContest', v) : P.put('statsTab', v), setTab(v)),
    period: (v: S.Period) => (P.put('statsPeriod', v), setPeriod(v)),
    step: (v: S.Step | 'auto') => (P.put('statsStep', v), setStepPick(v)),
    split: (v: typeof split) => (P.put('statsSplit', v), setSplit(v)),
  };

  const exportQsos = (el: Element, as: 'adi' | 'csv') => {
    const ids = new Set(qs.map((q) => q.id));
    const picked = (rows ?? []).filter((r) => ids.has(r.id)).reverse();
    if (as === 'adi') download(el, `${info.base}.adi`, S.toAdif(picked, info.heading), 'text/plain');
    else {
      const t = S.qsoTable(picked);
      download(el, `${info.base}-qsos.csv`, S.toCsv(t.head, t.rows), 'text/csv');
    }
  };

  if (err) return <div className="ls-msg log-bad">The QSOs couldn’t be read: {err}</div>;
  if (!rows) return <div className="ls-msg dim">Reading the QSOs… {loaded ? fmt(loaded) : ''}</div>;

  return (
    <ExportCtx.Provider value={info}>
      <div className="ls">
        <div className="ls-bar" role="group" aria-label="What's counted">
          <label className="ls-f">
            <span className="st-l">Period</span>
            <select value={period} onChange={(e) => put.period(e.target.value as S.Period)}>
              {S.PERIODS.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </select>
          </label>
          {period === 'custom' && (
            <>
              <label className="ls-f">
                <span className="st-l">From</span>
                <input type="date" value={custom.from} onChange={(e) => setCustom({ ...custom, from: e.target.value })} />
              </label>
              <label className="ls-f">
                <span className="st-l">To</span>
                <input type="date" value={custom.to} onChange={(e) => setCustom({ ...custom, to: e.target.value })} />
              </label>
            </>
          )}
          <label className="ls-f">
            <span className="st-l">Band</span>
            <select value={band} onChange={(e) => setBand(e.target.value)}>
              <option value="">All</option>
              {bands.map((b) => (
                <option key={b} value={b}>
                  {b}
                </option>
              ))}
            </select>
          </label>
          <label className="ls-f">
            <span className="st-l">Mode</span>
            <select value={mode} onChange={(e) => setMode(e.target.value)}>
              <option value="">All</option>
              <optgroup label="Kinds">
                {S.GROUPS.map((g) => (
                  <option key={g} value={g}>
                    {S.GROUP_NAME[g]}
                  </option>
                ))}
              </optgroup>
              <optgroup label="Modes">
                {modes.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </optgroup>
            </select>
          </label>
          <label className="ls-f" title="The time charts’ steps: Auto follows the span shown (10 minutes for a few hours, hours for a contest weekend, days, months, years)">
            <span className="st-l">Step</span>
            <select value={stepPick} onChange={(e) => put.step(e.target.value as S.Step | 'auto')}>
              <option value="auto">Auto ({S.STEPS.find((s) => s.id === step)!.label.toLowerCase()})</option>
              {S.STEPS.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.label}
                </option>
              ))}
            </select>
          </label>
          <span className="ls-count">
            <b>{fmt(qs.length)}</b> of {fmt(all.length)} QSOs
            {(band || mode || period !== 'all') && (
              <button
                className="btn ls-x"
                onClick={() => {
                  setBand('');
                  setMode('');
                  put.period('all');
                }}
              >
                Show all
              </button>
            )}
          </span>
          <span className="ls-bar-r">
            <button className="btn" disabled={!qs.length} title="The QSOs shown (this period, band and mode) as an ADIF file: every field" onClick={(e) => exportQsos(e.currentTarget, 'adi')}>
              QSOs to ADIF
            </button>
            <button className="btn" disabled={!qs.length} title="The QSOs shown as a CSV file (a spreadsheet): every field, a column each" onClick={(e) => exportQsos(e.currentTarget, 'csv')}>
              QSOs to CSV
            </button>
            <button className="btn" title="Read the logbook again" onClick={() => setReload((n) => n + 1)}>
              Reload
            </button>
          </span>
        </div>

        <div className="seg ls-tabs" role="tablist" aria-label="Analytics">
          {TABS.map((t) => (
            <button key={t.id} type="button" role="tab" aria-selected={tab === t.id} className={`btn ${tab === t.id ? 'on' : ''}`} title={t.title} onClick={() => put.tab(t.id)}>
              {t.label}
            </button>
          ))}
        </div>

        <div ref={scroller} className="ls-scroll" role="tabpanel">
          {!all.length ? (
            <div className="ls-msg dim">This logbook has no QSOs yet.</div>
          ) : !qs.length ? (
            <div className="ls-msg">
              No QSOs in {scope}. This logbook’s are from {day(all[0]!.t)} to {day(all.at(-1)!.t)}.{' '}
              <button
                className="btn"
                onClick={() => {
                  setBand('');
                  setMode('');
                  put.period('all');
                }}
              >
                Show all
              </button>
            </div>
          ) : (
            <div className="ls-grid">
              {tab === 'summary' && <Summary all={all} qs={qs} step={step} t0={t0} t1={t1} split={split} setSplit={put.split} bandColour={bandColour} />}
              {tab === 'activity' && <Activity all={all} qs={qs} step={step} t0={t0} t1={t1} split={split} setSplit={put.split} bandColour={bandColour} />}
              {tab === 'bands' && <BandsModes qs={qs} />}
              {tab === 'where' && <Where qs={qs} myGrid={myGrid} />}
              {tab === 'signals' && <Signals qs={qs} />}
              {tab === 'stations' && <Stations qs={qs} step={step} t0={t0} t1={t1} />}
              {tab === 'awards' && <Awards qs={qs} />}
              {tab === 'contest' && <Contest qs={qs} t0={t0} t1={t1} bandColour={bandColour} />}
            </div>
          )}
        </div>
      </div>
    </ExportCtx.Provider>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Over time

type Split = 'group' | 'band' | 'new' | 'none';

interface TimeProps {
  all: S.Q[];
  qs: S.Q[];
  step: S.Step;
  t0: number;
  t1: number;
  split: Split;
  setSplit: (v: Split) => void;
  bandColour: Map<string, string>;
}

/** QSOs a step, split by kind of mode, band, new or not, or not at all: the columns, their series, a table. */
function overTime(qs: S.Q[], t0: number, t1: number, step: S.Step, split: Split, bandColour: Map<string, string>): { cols: Column[]; series: { name: string; colour: string }[]; table: TableData } {
  const tl = S.timeline(qs, t0, t1, step);
  let series: { name: string; colour: string }[];
  let valuesOf: (b: S.Bucket) => number[];
  if (split === 'group') {
    const used = S.GROUPS.filter((g, i) => tl.some((b) => b.by[i]));
    series = used.map((g) => ({ name: S.GROUP_NAME[g], colour: SERIES[S.GROUPS.indexOf(g)]! }));
    valuesOf = (b) => used.map((g) => b.by[S.GROUPS.indexOf(g)]!);
  } else if (split === 'new') {
    series = [
      { name: 'New stations', colour: SERIES[0]! },
      { name: 'Worked before', colour: OTHER },
    ];
    valuesOf = (b) => [b.fresh, b.n - b.fresh];
  } else if (split === 'band') {
    // (the bands with their own colour, then the rest as one)
    const bs = S.bandsOf(qs);
    const own = bs.filter((b) => bandColour.get(b) !== OTHER);
    const rest = bs.filter((b) => bandColour.get(b) === OTHER);
    series = [...own.map((b) => ({ name: b, colour: bandColour.get(b)! })), ...(rest.length ? [{ name: rest.length === 1 ? rest[0]! : 'Other bands', colour: OTHER }] : [])];
    const per = new Map<number, number[]>();
    for (const q of qs) {
      const t = S.stepStart(q.t, step);
      let v = per.get(t);
      if (!v) per.set(t, (v = series.map(() => 0)));
      const i = own.indexOf(q.band);
      v[i >= 0 ? i : series.length - 1]!++;
    }
    valuesOf = (b) => per.get(b.t) ?? series.map(() => 0);
  } else {
    series = [{ name: 'QSOs', colour: SERIES[0]! }];
    valuesOf = (b) => [b.n];
  }
  const cols = tl.map((b) => ({ label: S.stepLabel(b.t, step), long: S.stepLabel(b.t, step, true), values: valuesOf(b) }));
  const table: TableData = {
    head: ['When', ...(series.length > 1 ? series.map((s) => s.name) : []), 'QSOs'],
    rows: cols.filter((c) => c.values.some(Boolean)).map((c) => [c.long, ...(series.length > 1 ? c.values : []), c.values.reduce((a, b) => a + b, 0)]),
    num: series.length > 1 ? [...series.map((_, i) => i + 1), series.length + 1] : [1],
  };
  return { cols, series, table };
}

function SplitPick({ split, setSplit }: { split: Split; setSplit: (v: Split) => void }) {
  return (
    <label className="ls-f ls-f-in" title="What each column is split by">
      <span className="st-l">Split</span>
      <select value={split} onChange={(e) => setSplit(e.target.value as Split)}>
        <option value="group">Data / CW / Phone</option>
        <option value="band">Band</option>
        <option value="new">New or worked before</option>
        <option value="none">Nothing</option>
      </select>
    </label>
  );
}

function ActivityCard({ qs, step, t0, t1, split, setSplit, bandColour }: Omit<TimeProps, 'all'>) {
  const o = useMemo(() => overTime(qs, t0, t1, step, split, bandColour), [qs, t0, t1, step, split, bandColour]);
  const stepName = S.STEPS.find((s) => s.id === step)!.label.toLowerCase();
  return (
    <Card title="QSOs over time" note={`QSOs each ${stepName === '10 minutes' ? '10 minutes' : stepName.replace(/s$/, '')} (UTC).`} table={o.table} wide tools={<SplitPick split={split} setSplit={setSplit} />}>
      <Legend items={o.series} />
      <Columns cols={o.cols} series={o.series} height={210} />
    </Card>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Summary

function Summary(p: TimeProps) {
  const { qs } = p;
  const k = useMemo(() => S.kpis(qs), [qs]);
  const span = k.last - k.first;
  const best = useMemo(() => S.bestRate(qs, 3_600_000), [qs]);
  const byBand = S.bandsOf(qs).map((b) => ({ name: b, value: qs.filter((q) => q.band === b).length }));
  const byMode = S.countBy(qs, (q) => q.mode).map(([m, n]) => ({ name: m, value: n }));
  const byCont = S.countBy(qs, (q) => q.cont).map(([c, n]) => ({ name: CONT[c] ?? c, value: n }));
  const cs = S.countries(qs);
  const top = cs.slice(0, 10).map((c) => ({ name: `${cty.flag(c.iso2)} ${c.dxcc}`, value: c.n, more: c.bands.join(' ') }));
  if (cs.length > 10) top.push({ name: `${cs.length - 10} others`, value: cs.slice(10).reduce((a, c) => a + c.n, 0), more: '' });
  const tbl = (head: string, r: { name: string; value: number }[]): TableData => ({ head: [head, 'QSOs', 'Share'], rows: r.map((x) => [x.name, x.value, pct(x.value, qs.length)]), num: [1] });
  return (
    <>
      <div className="ls-tiles wide">
        <Tile label="QSOs" value={fmt(k.qsos)} sub={span < 4 * DAY ? `best hour ${fmt(best.n)}` : `${(k.qsos / k.activeDays).toFixed(1)} a day on ${fmt(k.activeDays)} days`} />
        <Tile
          label="Stations"
          value={fmt(k.stations)}
          sub={k.newStations < k.stations ? `${fmt(k.newStations)} new to the logbook` : `${fmt(S.stations(qs).filter((s) => s.n > 1).length)} worked again`}
          title="Different calls (a /P or /M the same station)"
        />
        <Tile label="DXCC" value={fmt(k.dxcc)} sub={`${k.newDxcc < k.dxcc ? `${fmt(k.newDxcc)} new · ` : ''}of ${S.DXCC_TOTAL}`} title="DXCC entities (countries), by cty.dat" />
        <Tile label="Continents" value={`${k.continents.filter((c) => c !== 'AN').length}/6`} sub={k.continents.join(' ') || '—'} />
        <Tile label="CQ zones" value={`${k.zones}/40`} />
        <Tile label="Squares" value={fmt(k.squares)} sub="4-character" title="Grid squares (4 characters) of the QSOs that have one" />
        <Tile label="Best DX" value={k.best ? `${fmt(Math.round(k.best.km))} km` : '—'} sub={k.best ? `${k.best.call} · ${k.best.square}` : 'no squares'} title="The furthest QSO whose square is known" />
        <Tile label="Prefixes" value={fmt(k.prefixes)} sub="WPX" title="Different call prefixes (as CQ WPX counts them)" />
      </div>
      <ActivityCard {...p} />
      <Card title="Bands" note="QSOs on each band." table={tbl('Band', byBand)}>
        <HBars rows={byBand} />
      </Card>
      <Card title="Modes" note="QSOs in each mode, most first." table={tbl('Mode', byMode)}>
        <HBars rows={byMode.slice(0, 12)} total={qs.length} />
      </Card>
      <Card title="Continents" note="QSOs with each continent, most first." table={tbl('Continent', byCont)}>
        <HBars rows={byCont} />
      </Card>
      <Card title="Countries" note={`The ten worked most of ${fmt(cs.length)}.`} table={{ head: ['Country', 'QSOs', 'Bands'], rows: cs.map((c) => [c.dxcc, c.n, c.bands.join(' ')]), num: [1] }}>
        <HBars rows={top} total={qs.length} />
      </Card>
    </>
  );
}

const CONT: Record<string, string> = { EU: 'Europe', AS: 'Asia', AF: 'Africa', NA: 'North America', SA: 'South America', OC: 'Oceania', AN: 'Antarctica' };

// ---------------------------------------------------------------------------------------------------------------
// Activity

function Activity(p: TimeProps) {
  const { all, qs, t0, t1 } = p;
  const run = useMemo(() => S.cumulative(all, qs), [all, qs]);
  const week = useMemo(() => S.weekByHour(qs), [qs]);
  const days = useMemo(() => S.perDay(qs), [qs]);
  const span = t1 - t0;
  const label = (t: number) => (span < 3 * DAY ? utc(t).slice(5) : day(t));
  const small = (name: string, pick: (r: (typeof run)[0]) => number, colour: string) => (
    <div className="ls-sm">
      <div className="ls-sm-h">
        {name} <b>{fmt(run.length ? pick(run.at(-1)!) : 0)}</b>
      </div>
      <Line pts={run.map((r) => ({ t: r.t, v: pick(r) }))} label={name} valueName={name} timeLabel={label} colour={colour} height={130} />
    </div>
  );
  return (
    <>
      <ActivityCard {...p} />
      <Card
        title="Running totals"
        note="How the totals grew: QSOs in this period, and the logbook’s DXCC entities and squares (counting those worked before it)."
        wide
        table={{ head: ['When', 'QSOs', 'DXCC', 'Squares'], rows: run.filter((r, i) => i === run.length - 1 || run[i + 1]!.t !== r.t).map((r) => [utc(r.t), r.qsos, r.dxcc, r.squares]), num: [1, 2, 3] }}
      >
        <div className="ls-sms">
          {small('QSOs', (r) => r.qsos, SERIES[0]!)}
          {small('DXCC', (r) => r.dxcc, SERIES[0]!)}
          {small('Squares', (r) => r.squares, SERIES[0]!)}
        </div>
      </Card>
      {span >= 14 * DAY && (
        <Card title="Days on the air" note="Each day by its QSOs: a column a week, Monday at the top (UTC)." wide table={{ head: ['Day', 'QSOs'], rows: [...days].sort((a, b) => a[0] - b[0]).map(([d, n]) => [dateOf(d), n]), num: [1] }}>
          <Calendar days={days} from={t0} to={t1} />
        </Card>
      )}
      <Card
        title="Day of the week by hour"
        note="When the QSOs were made: each weekday by the hour (UTC). The stronger the colour against the page, the more."
        wide
        table={{ head: ['Day', ...week.cols.map((c) => `${c}Z`), 'Total'], rows: week.rows.map((r, i) => [r, ...week.cells[i]!, week.cells[i]!.reduce((a, b) => a + b, 0)]), num: Array.from({ length: 25 }, (_, i) => i + 1) }}
      >
        <Heat rows={week.rows} cols={week.cols} cells={week.cells} rowName={(r) => r} colName={(c) => `${c}:00–${String((+c + 1) % 24).padStart(2, '0')}:00Z`} every={2} cellH={24} />
      </Card>
    </>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Bands & modes

function BandsModes({ qs }: { qs: S.Q[] }) {
  const bh = useMemo(() => S.bandByHour(qs), [qs]);
  const bm = useMemo(() => S.bandByMode(qs), [qs]);
  const groups = S.GROUPS.map((g, i) => ({ name: S.GROUP_NAME[g], value: qs.filter((q) => q.group === g).length, colour: SERIES[i] })).filter((g) => g.value);
  const sum = S.bandSummary(qs);
  const cols = bm.cols.slice(0, 10);
  return (
    <>
      <Card
        title="Bands by hour"
        note="When each band gave QSOs: each band by the hour (UTC). Where the cells stand out most is when the band was open for you."
        wide
        table={{ head: ['Band', ...bh.cols.map((c) => `${c}Z`), 'Total'], rows: bh.rows.map((r, i) => [r, ...bh.cells[i]!, bh.cells[i]!.reduce((a, b) => a + b, 0)]), num: Array.from({ length: 25 }, (_, i) => i + 1) }}
      >
        <Heat rows={bh.rows} cols={bh.cols} cells={bh.cells} rowName={(r) => r} colName={(c) => `${c}:00–${String((+c + 1) % 24).padStart(2, '0')}:00Z`} every={2} />
      </Card>
      <Card
        title="Bands by mode"
        note={`QSOs on each band in each mode${bm.cols.length > cols.length ? ` (the ${cols.length} used most)` : ''}.`}
        table={{ head: ['Band', ...bm.cols, 'Total'], rows: bm.rows.map((r, i) => [r, ...bm.cells[i]!, bm.cells[i]!.reduce((a, b) => a + b, 0)]), num: bm.cols.map((_, i) => i + 1).concat(bm.cols.length + 1) }}
      >
        <Heat rows={bm.rows} cols={cols} cells={bm.cells.map((r) => r.slice(0, cols.length))} rowName={(r) => r} colName={(c) => c} values />
      </Card>
      <Card title="Data, CW and phone" note="QSOs of each kind of mode." table={{ head: ['Kind', 'QSOs', 'Share'], rows: groups.map((g) => [g.name, g.value, pct(g.value, qs.length)]), num: [1] }}>
        <HBars rows={groups} />
      </Card>
      <Card title="Each band" note="Each band’s QSOs, the stations, countries, zones and prefixes on it." wide png={false}>
        <DataTable
          t={{
            head: ['Band', 'QSOs', 'Share', 'DXCC', 'CQ zones', 'Prefixes', 'Same station again'],
            rows: sum.map((b) => [b.band, b.qsos, pct(b.qsos, qs.length), b.dxcc, b.zones, b.prefixes, b.dupes]),
            num: [1, 3, 4, 5, 6],
          }}
        />
      </Card>
    </>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Where

function Where({ qs, myGrid }: { qs: S.Q[]; myGrid: string }) {
  const [rough, setRough] = useState(false);
  const rose = useMemo(() => S.byBearing(qs, rough), [qs, rough]);
  const dist = useMemo(() => S.byDistance(qs), [qs]);
  const cs = useMemo(() => S.countries(qs), [qs]);
  const exact = qs.filter((q) => q.exact);
  const far = [...exact].sort((a, b) => b.km - a.km).slice(0, 15);
  const sq = useMemo(() => S.squares(qs), [qs]);
  const roseN = rose.reduce((a, b) => a + b, 0);
  return (
    <>
      <Card
        title="Squares worked"
        note={`${fmt(sq.size)} squares (4-character) from the QSOs that have one (${pct(qs.filter((q) => q.square).length, qs.length)} of them). Lighter: more QSOs.`}
        wide
        png={false}
        table={{ head: ['Square', 'QSOs'], rows: [...sq].sort((a, b) => b[1] - a[1]), num: [1] }}
      >
        <SquaresMap squares={sq} qs={qs} myGrid={myGrid} />
      </Card>
      <Card
        title="Directions"
        note={`Which way the QSOs were (the bearing from you), by the 16 points of the compass: ${fmt(roseN)} QSOs${rough ? ', those without a square by their country’s middle' : ' with a square'}.`}
        table={{ head: ['Direction', 'Bearing', 'QSOs'], rows: rose.map((n, i) => [S.COMPASS[i]!, `${Math.round(i * 22.5)}°`, n]), num: [2] }}
        tools={
          <label className="dec-check" title="Count the QSOs without a square too, by their country’s middle (rougher)">
            <input type="checkbox" checked={rough} onChange={(e) => setRough(e.target.checked)} />
            All QSOs
          </label>
        }
        empty={!myGrid ? 'Your locator isn’t set (the logbook’s, or the station’s): no bearings' : !roseN && 'No QSOs with a square'}
      >
        <div className="ls-center">
          <Rose values={rose} names={S.COMPASS} />
        </div>
      </Card>
      <Card
        title="Distances"
        note={`How far the QSOs were (those with a square: ${fmt(exact.length)}), in km.`}
        table={{ head: ['Distance (km)', 'QSOs', 'Share'], rows: dist.map((n, i) => [S.kmLabel(i), n, pct(n, exact.length)]), num: [1] }}
        empty={!myGrid ? 'Your locator isn’t set: no distances' : !exact.length && 'No QSOs with a square'}
      >
        <Columns cols={dist.map((n, i) => ({ label: S.kmLabel(i), long: `${S.kmLabel(i)} km`, values: [n] }))} series={[{ name: 'QSOs', colour: SERIES[0]! }]} every={1} />
      </Card>
      <Card title="Furthest" note="The 15 furthest QSOs (by their square)." png={false} empty={!far.length && 'No QSOs with a square'}>
        <DataTable t={{ head: ['Call', 'km', 'Square', 'Country', 'Band', 'Mode', 'When'], rows: far.map((q) => [q.call, Math.round(q.km), q.square, q.dxcc, q.band, q.mode, utc(q.t)]), num: [1] }} />
      </Card>
      <Card title="Countries" note={`The ${fmt(cs.length)} DXCC entities worked: click a column’s heading to sort.`} wide png={false}>
        <DataTable
          t={{
            head: ['', 'Country', 'Continent', 'QSOs', 'Bands', 'Modes', 'First', 'Last'],
            rows: cs.map((c) => [cty.flag(c.iso2), c.dxcc, c.cont, c.n, c.bands.join(' '), c.modes.join(' '), dateOf(c.first), dateOf(c.last)]),
            num: [3],
          }}
        />
      </Card>
    </>
  );
}

/** The squares worked on a map, each by its QSOs (the blue ramp), and the station's own square. */
function SquaresMap({ squares, qs, myGrid }: { squares: Map<string, number>; qs: S.Q[]; myGrid: string }) {
  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const fitted = useRef('');
  useEffect(() => {
    if (!map) return;
    const g = L.layerGroup().addTo(map);
    const max = Math.max(1, ...squares.values());
    const calls = new Map<string, Set<string>>();
    for (const q of qs) if (q.square) (calls.get(q.square) ?? calls.set(q.square, new Set()).get(q.square)!).add(q.call);
    const pts: [number, number][] = [];
    for (const [sq, n] of squares) {
      const b = gridBounds(sq);
      if (!b) continue;
      const c = rampOf(n, max, false)!; // (the map is dark in every theme)
      const cs = [...(calls.get(sq) ?? [])];
      L.rectangle(b, { color: c, weight: 1, opacity: 0.9, fillColor: c, fillOpacity: 0.75 })
        .bindTooltip(`<b>${sq}</b> · ${n} QSO${n === 1 ? '' : 's'}<br>${cs.slice(0, 8).join(', ')}${cs.length > 8 ? '…' : ''}`, { sticky: true, className: 'qrz-tip' })
        .addTo(g);
      pts.push(b[0], b[1]);
    }
    const me = MH.toLatLon(myGrid);
    if (me) {
      L.circleMarker([me.lat, me.lon], { radius: 5, color: '#e6e9ec', weight: 2, fillColor: '#ff3b47', fillOpacity: 1 }).bindTooltip(`You: ${myGrid}`, { className: 'qrz-tip' }).addTo(g);
      pts.push([me.lat, me.lon]);
    }
    const key = [...squares.keys()].sort().join();
    if (pts.length && fitted.current !== key) {
      fitted.current = key;
      map.fitBounds(L.latLngBounds(pts).pad(0.1), { maxZoom: 6 });
    }
    return () => void g.remove();
  }, [map, squares, qs, myGrid]);
  return <div ref={box} className="ls-map" />;
}

// ---------------------------------------------------------------------------------------------------------------
// Signals

function Signals({ qs }: { qs: S.Q[] }) {
  const db = qs.filter((q) => q.db);
  const rcvd = db.map((q) => q.rcvd).filter(Number.isFinite);
  const sent = db.map((q) => q.sent).filter(Number.isFinite);
  const hr = S.reportHist(rcvd);
  const hs = S.reportHist(sent);
  const bal = S.reportBalance(qs);
  const top = Math.max(1, ...hr.map((b) => b.n), ...hs.map((b) => b.n));
  const lab = (b: { from: number }) => `${b.from > 0 ? '+' : ''}${b.from}`;
  const cols = (h: typeof hr) => h.map((b) => ({ label: lab(b), long: `${lab(b)} to ${b.from + 2 > 0 ? '+' : ''}${b.from + 2} dB`, values: [b.n] }));
  const rst = qs.filter((q) => !q.db && (Number.isFinite(q.sent) || Number.isFinite(q.rcvd)));
  const hist = (title: string, h: typeof hr, values: number[], note: string) => (
    <Card title={title} note={`${note} Median ${Number.isFinite(S.median(values)) ? `${S.median(values) > 0 ? '+' : ''}${S.median(values)} dB` : '—'}, ${fmt(values.length)} reports.`} table={{ head: ['Report (dB)', 'QSOs'], rows: h.map((b) => [lab(b), b.n]), num: [1] }} empty={!values.length && 'No dB reports'}>
      <Columns cols={cols(h)} series={[{ name: 'QSOs', colour: SERIES[0]! }]} every={2} maxY={top} />
    </Card>
  );
  if (!db.length && !rst.length) return <div className="ls-msg dim wide">No reports in these QSOs.</div>;
  return (
    <>
      {db.length > 0 && (
        <>
          {hist('How they heard me', hr, rcvd, 'The reports received (data modes, dB): further right, louder.')}
          {hist('How I heard them', hs, sent, 'The reports sent (data modes, dB): the same scale, side by side.')}
          <Card
            title="Who heard whom better, by band"
            note="On each band, the median of each QSO’s report received less the one sent (dB). Blue: they heard me better than I heard them; red: I heard them better (my noise, their power, or their antenna)."
            wide
            table={{ head: ['Band', 'QSOs', 'Received (median dB)', 'Sent (median dB)', 'Difference (dB)'], rows: bal.map((b) => [b.band, b.n, b.rcvd, b.sent, b.diff]), num: [1, 2, 3, 4] }}
            empty={!bal.length && 'No QSOs with reports both ways'}
          >
            <Diverging rows={bal.map((b) => ({ label: b.band, value: b.diff, more: `${fmt(b.n)} QSOs · received ${b.rcvd} · sent ${b.sent}` }))} unit="dB" better="they heard me better" worse="I heard them better" />
          </Card>
        </>
      )}
      {rst.length > 0 && <RstCard qs={rst} />}
    </>
  );
}

/** CW and phone: the S figures of the RSTs, both ways. */
function RstCard({ qs }: { qs: S.Q[] }) {
  const rows = [1, 2, 3, 4, 5, 6, 7, 8, 9].map((s) => [`S${s}`, qs.filter((q) => q.rcvd === s).length, qs.filter((q) => q.sent === s).length] as [string, number, number]).filter((r) => r[1] || r[2]);
  return (
    <Card title="CW and phone reports" note="The S figure of the RSTs (59, 599: S9), received and sent. Contest QSOs are mostly 59 both ways." table={{ head: ['Strength', 'Received', 'Sent'], rows, num: [1, 2] }}>
      <Legend
        items={[
          { name: 'Received', colour: SERIES[0]! },
          { name: 'Sent', colour: SERIES[1]! },
        ]}
      />
      <Columns cols={rows.map((r) => ({ label: r[0], long: r[0], values: [r[1], r[2]] }))} series={[{ name: 'Received', colour: SERIES[0]! }, { name: 'Sent', colour: SERIES[1]! }]} every={1} grouped />
    </Card>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Stations

function Stations({ qs, step, t0, t1 }: { qs: S.Q[]; step: S.Step; t0: number; t1: number }) {
  const st = useMemo(() => S.stations(qs), [qs]);
  const fi = useMemo(() => S.firsts(qs), [qs]);
  const o = useMemo(() => overTime(qs, t0, t1, step, 'new', new Map()), [qs, t0, t1, step]);
  const again = st.filter((s) => s.n > 1).length;
  return (
    <>
      <div className="ls-tiles wide">
        <Tile label="Stations" value={fmt(st.length)} />
        <Tile label="Worked again" value={fmt(again)} sub={pct(again, st.length)} />
        <Tile label="New" value={fmt(qs.filter((q) => q.firstCall).length)} title="Stations never worked before this period (in this logbook)" />
        <Tile label="Firsts" value={fmt(fi.length)} sub="DXCC, continents, zones" />
      </div>
      <Card title="New stations over time" note="Each column’s QSOs: with stations never worked before (blue), and those worked before." table={o.table} wide>
        <Legend items={o.series} />
        <Columns cols={o.cols} series={o.series} height={190} />
      </Card>
      <Card title="Stations worked" note="Every station, the most QSOs first: click a heading to sort." wide png={false}>
        <DataTable t={{ head: ['Call', 'Name', 'Country', 'QSOs', 'Bands', 'Modes', 'First', 'Last'], rows: st.map((s) => [s.call, s.name, `${cty.flag(s.iso2)} ${s.dxcc}`, s.n, s.bands.join(' '), s.modes.join(' '), dateOf(s.first), dateOf(s.last)]), num: [3] }} />
      </Card>
      <Card title="Firsts" note="The QSOs that brought the logbook a new DXCC entity, continent or CQ zone, the latest first." wide png={false} empty={!fi.length && 'None in these QSOs'}>
        <DataTable t={{ head: ['When', 'Call', 'Country', 'Band', 'Mode', 'New'], rows: fi.map((f) => [utc(f.q.t), f.q.call, `${cty.flag(f.q.iso2)} ${f.q.dxcc}`, f.q.band, f.q.mode, f.what.join(', ')]) }} />
      </Card>
    </>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Awards

function Awards({ qs }: { qs: S.Q[] }) {
  const aw = useMemo(() => S.awards(qs), [qs]);
  const slots = useMemo(() => S.dxccSlots(qs), [qs]);
  const anyConf = qs.some((q) => q.confirmed);
  const zones = new Map(S.countBy(qs, (q) => (q.cq >= 1 && q.cq <= 40 ? q.cq : 0)));
  const zmax = Math.max(1, ...zones.values());
  return (
    <>
      <Card
        title="Progress"
        note={anyConf ? 'Worked (the bar), and confirmed by a QSL card or LoTW (the darker part), as the QSOs record it.' : 'Worked. Confirmations show here when the QSOs record them (a QSL card or LoTW, as an imported log has).'}
        wide
        png={false}
        table={{ head: ['Award', 'What', 'Worked', 'Confirmed', 'Of'], rows: aw.map((a) => [a.name, a.what, a.worked, a.confirmed, a.of || '']), num: [2, 3, 4] }}
      >
        <div className="ls-meters">
          {aw.map((a) => (
            <Meter key={a.id} {...a} showConfirmed={anyConf} />
          ))}
        </div>
      </Card>
      <References qs={qs} />
      <Card title="CQ zones" png={false} note="The 40 zones: worked ones by their QSOs, the rest empty." table={{ head: ['Zone', 'QSOs'], rows: Array.from({ length: 40 }, (_, i) => [i + 1, zones.get(i + 1) ?? 0]), num: [0, 1] }}>
        <div className="ls-zones">
          {Array.from({ length: 40 }, (_, i) => {
            const n = zones.get(i + 1) ?? 0;
            const c = rampOf(n, zmax);
            return (
              <span key={i} className={n ? 'on' : ''} style={c ? { background: c, color: RAMP_INK(c) } : undefined} title={`Zone ${i + 1}: ${n ? `${fmt(n)} QSO${n === 1 ? '' : 's'}` : 'not worked'}`}>
                {i + 1}
              </span>
            );
          })}
        </div>
      </Card>
      <Card title="DXCC band slots" note={`Each entity and the bands it’s been worked on: ${fmt(slots.slots)} band slots, ${fmt(slots.rows.length)} entities.`} wide png={false}>
        <DataTable
          t={{
            head: ['Country', ...slots.bands, 'Bands'],
            rows: slots.rows.map((r) => [`${cty.flag(r.iso2)} ${r.dxcc}`, ...r.on.map((n) => (n ? `✓ ${n}` : '')), r.slots]),
            num: [slots.bands.length + 1],
          }}
        />
      </Card>
    </>
  );
}

/** The references worked, each programme's (parks, summits, areas, islands, others'): what the QSOs' POTA_REF,
 *  SOTA_REF... say. */
function References({ qs }: { qs: S.Q[] }) {
  const anyConf = useMemo(() => qs.some((q) => q.confBy.paper || q.confBy.lotw || q.confBy.eqsl), [qs]);
  const worked = useMemo(() => S.refsWorked(qs), [qs]);
  const day = (t: number) => new Date(t).toISOString().slice(0, 10);
  return (
    <>
      {S.PROGRAMMES.filter((p) => worked.has(p.id)).flatMap((p) => {
        const all = worked.get(p.id) ?? [];
        // (SIG's: a table for each, its references its SIG_INFO)
        const groups: { key: string; title: string; what: string; rows: S.RefWorked[] }[] =
          p.id === 'sig'
            ? [...new Set(all.map((r) => r.ref.split(': ')[0]!))].map((t) => ({
                key: `sig-${t}`,
                title: t,
                what: `${t} references (SIG_INFO)`,
                rows: all.filter((r) => r.ref.startsWith(`${t}: `)).map((r) => ({ ...r, ref: r.ref.slice(t.length + 2) || '(none)' })),
              }))
            : [{ key: p.id, title: p.name, what: p.what, rows: all }];
        return groups.map(({ key, title, what, rows }) => {
          const conf = rows.filter((r) => r.confirmed).length;
          return (
            <Card
              key={key}
              title={`${title}: ${fmt(rows.length)} worked${anyConf ? `, ${fmt(conf)} confirmed` : ''}`}
              note={`${what} worked, as the QSOs record them${p.id === 'pota' ? ' (a two-fer counts for each)' : ''}; confirmed by a QSL card or LoTW${p.id === 'sig' ? ', or eQSL' : ''}.`}
              png={false}
            >
              <DataTable
                t={{
                  head: ['Reference', 'QSOs', 'Bands', 'First', 'Last', ...(anyConf ? ['Confirmed'] : [])],
                  rows: rows.map((r) => [r.ref, r.qsos, r.bands.join(' '), day(r.first), day(r.last), ...(anyConf ? [r.confirmed ? '✓' : ''] : [])]),
                  num: [1],
                }}
              />
            </Card>
          );
        });
      })}
    </>
  );
}

const RAMP_INK = (c: string) => (['#9dc8f7', '#b6d5f8', '#cce3fd', '#84b9f3', '#6aabf1'].includes(c) ? '#0b0d0f' : '#e6e9ec');

// ---------------------------------------------------------------------------------------------------------------
// Contest

function Contest({ qs, t0, t1, bandColour }: { qs: S.Q[]; t0: number; t1: number; bandColour: Map<string, string> }) {
  const [gap, setGap] = useState(30);
  const on = useMemo(() => S.onTime(qs, gap * 60_000), [qs, gap]);
  const b10 = useMemo(() => S.bestRate(qs, 600_000), [qs]);
  const b60 = useMemo(() => S.bestRate(qs, 3_600_000), [qs]);
  const sheet = useMemo(() => S.hourSheet(qs), [qs]);
  const sum = useMemo(() => S.bandSummary(qs), [qs]);
  const k = useMemo(() => S.kpis(qs), [qs]);
  const span = qs.at(-1)!.t - qs[0]!.t;
  // (the rate charts for a contest's span: a long period's rate in hours isn't readable)
  const short = span <= 4 * DAY;
  const rate = useMemo(() => (short ? S.rollingRate(qs, qs[0]!.t, qs.at(-1)!.t) : []), [qs, short]);
  const o = useMemo(() => overTime(qs, short ? qs[0]!.t : t0, short ? qs.at(-1)!.t + 1 : t1, short ? 'hour' : S.autoStep(t1 - t0), 'band', bandColour), [qs, t0, t1, short, bandColour]);
  let cum = 0;
  return (
    <>
      <div className="ls-tiles wide">
        <Tile label="QSOs" value={fmt(qs.length)} sub={`${fmt(k.dupes)} dupes`} title="Dupes: a station worked again on the same band and kind of mode" />
        <Tile label="On time" value={hm(on.onMs)} sub={`of ${hm(span)}; ${gap} min+ off`} title="Operating time as contests count it: the time between QSOs, less the gaps of the break length or more" />
        <Tile label="Rate on time" value={on.onMs ? `${((qs.length / on.onMs) * 3_600_000).toFixed(1)}` : '—'} sub={`/h · ${span ? ((qs.length / span) * 3_600_000).toFixed(1) : '—'}/h over all`} />
        <Tile label="Best 10 min" value={fmt(b10.n)} sub={b10.n ? `${b10.n * 6}/h · ${utc(b10.from).slice(5)}` : ''} />
        <Tile label="Best 60 min" value={fmt(b60.n)} sub={b60.n ? `from ${utc(b60.from).slice(5)}` : ''} />
        <Tile label="DXCC" value={fmt(k.dxcc)} sub="whole contest" title="Whole-contest counts (not per band): each band’s are below" />
        <Tile label="CQ zones" value={fmt(k.zones)} sub="whole contest" />
        <Tile label="Prefixes" value={fmt(k.prefixes)} sub="WPX" />
      </div>
      <Card title={short ? 'QSOs each hour, by band' : 'QSOs over time, by band'} note="The classic rate sheet as columns: each hour’s QSOs, each band its colour." table={o.table} wide>
        <Legend items={o.series} />
        <Columns cols={o.cols} series={o.series} height={220} />
      </Card>
      {short && (
        <Card title="Rate" note="QSOs in the 60 minutes before each moment (every 10 minutes): how the run went." wide table={{ head: ['At', 'QSOs in the last hour'], rows: rate.map((r) => [utc(r.t), r.rate]), num: [1] }}>
          <Line pts={rate.map((r) => ({ t: r.t, v: r.rate }))} label="Rate" valueName="QSOs/hour" timeLabel={(t) => utc(t).slice(5)} height={170} />
        </Card>
      )}
      <Card title="Each band" note="QSOs and multipliers on each band (each band’s own: the way most contests count them)." png={false}>
        <DataTable
          t={{
            head: ['Band', 'QSOs', 'Share', 'DXCC', 'Zones', 'Prefixes', 'Dupes'],
            rows: [...sum.map((b) => [b.band, b.qsos, pct(b.qsos, qs.length), b.dxcc, b.zones, b.prefixes, b.dupes]), ['Total', qs.length, '100%', sum.reduce((a, b) => a + b.dxcc, 0), sum.reduce((a, b) => a + b.zones, 0), sum.reduce((a, b) => a + b.prefixes, 0), k.dupes]],
            num: [1, 3, 4, 5, 6],
          }}
        />
      </Card>
      <Card
        title="Breaks"
        note={`The gaps of ${gap} minutes or more between QSOs, longest first.`}
        png={false}
        tools={
          <label className="ls-f ls-f-in" title="The shortest gap that counts as a break (contest rules: 30 or 60 minutes)">
            <span className="st-l">Break</span>
            <select value={gap} onChange={(e) => setGap(Number(e.target.value))}>
              {[10, 15, 30, 60].map((m) => (
                <option key={m} value={m}>
                  {m} min
                </option>
              ))}
            </select>
          </label>
        }
        empty={!on.breaks.length && 'No breaks'}
      >
        <DataTable t={{ head: ['From', 'To', 'Length'], rows: on.breaks.map((b) => [utc(b.from), utc(b.to), hm(b.to - b.from)]) }} />
      </Card>
      <Card title="Hour by hour" note="Each hour with QSOs: by band, the hour’s total and the running total." wide png={false}>
        <DataTable
          t={{
            head: ['Hour (UTC)', ...sheet.bands, 'Total', 'Running'],
            rows: sheet.hours.map((h) => [S.stepLabel(h.t, 'hour', true), ...h.by.map((n) => n || ''), h.n, (cum += h.n)]),
            num: Array.from({ length: sheet.bands.length + 2 }, (_, i) => i + 1),
          }}
        />
      </Card>
    </>
  );
}
