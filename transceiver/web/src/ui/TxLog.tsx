// The TX summary panel (the over on the air, live; the last one's readings; the latest overs, a page at a time) and
// the history window (the session's whole TX log: search, filters, sorting, each over's details with its charts).

import { useEffect, useMemo, useRef, useState } from 'react';
import type { TxHistoryPage, TxOver, TxStatus } from '../wire/gen/control_pb';
import * as L from '../engine/txlog';
import { useTxLog } from '../engine/txlog';
import { swrText } from '../engine/swr';
import { antenna } from '../engine/amp';
import { SpectrumChart, StepCharts } from './TxCharts';

const PANEL_ROWS = ['Power', 'VSWR'];

function Tile({ label, value, unit, tone, title, sub }: { label: string; value: string; unit?: string; tone?: 'warn' | 'bad'; title?: string; sub?: string }) {
  return (
    <div className={`txl-tile ${tone ?? ''}`} title={title}>
      <span>{label}</span>
      <b>
        {value}
        {unit && <small>{unit}</small>}
      </b>
      {sub && <i>{sub}</i>}
    </div>
  );
}

const num = (v: number, d: number) => (Number.isFinite(v) ? v.toFixed(d) : '—');

/** A voice over's mic level judged: peaks near −10 dBFS are right; well under, the processing can't make up all
 *  of it (the average power falls); at 0 it clips. */
export function micAdvice(mode: string, micMax: number): { tone?: 'warn' | 'bad'; text: string } {
  const voice = ['USB', 'LSB', 'AM', 'FM'].includes(mode);
  if (!voice || !Number.isFinite(micMax)) return { text: '' };
  if (micMax >= -1) return { tone: 'bad', text: 'The mic clipped: turn its gain down until its peaks sit near −10 dBFS.' };
  if (micMax < -18)
    return { tone: 'warn', text: `The mic is quiet (peaks ${micMax.toFixed(0)} dBFS): raise its gain about ${Math.round(-10 - micMax)} dB, to peaks near −10 dBFS, for the most average power.` };
  return { text: '' };
}
const swrTone = (v: number) => (v >= 3 ? 'bad' : v >= 2 ? 'warn' : undefined);
const dbOrNone = (v: number) => (Number.isFinite(v) ? (v < -0.05 ? v.toFixed(1) : 'none') : '—');

/** The over in a line: "FT8 · 14.074 MHz · 20m". */
function headline(o: TxOver): string {
  return [o.mode || '—', L.mhz(o.freqHz), o.band].filter(Boolean).join(' · ');
}

function Result({ o }: { o: TxOver }) {
  return (
    <span className={`txl-result ${o.cut ? 'cut' : ''}`} title={o.faults.length ? `Faults: ${o.faults.join(', ')}` : undefined}>
      {o.cut ? `Cut: ${o.result}` : o.result}
    </span>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The panel

export function TxSummary({ st, keyed }: { st: TxStatus | null; keyed: boolean }) {
  const last = useTxLog((s) => s.last);
  const version = useTxLog((s) => s.version);
  const connected = useTxLog((s) => s.connected);
  const [page, setPage] = useState(0);
  const [list, setList] = useState<TxHistoryPage | null>(null);
  useEffect(() => {
    if (!connected) return;
    let live = true;
    L.query({ offset: page * L.RECENT, limit: L.RECENT })
      .then((p) => live && setList(p))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [connected, page, version]);
  const spec = useMemo(() => (st?.sentSpectrum?.length ? L.spectrumDb(st.sentSpectrum) : null), [st?.sentSpectrum]);
  // (the power and SWR at the antenna: an amplifier's while it transmits, as the over's log has them)
  const ant = antenna(st);
  const pages = list ? Math.max(1, Math.ceil(list.total / L.RECENT)) : 1;

  return (
    <section className="txpanel txp txl" aria-label="TX summary">
      {keyed && st && (
        <div className="txl-live">
          <div className="txl-sub">
            <span className="txl-dot" /> On the air <span className="dim">{st.keyedS.toFixed(1)} s</span>
          </div>
          <div className="txl-tiles">
            <Tile
              label="Forward"
              value={num(ant.fwd, ant.fwd < 10 ? 2 : 0)}
              unit="W"
              sub={ant.amp ? `HL2 ${num(st.fwdW, 2)} W` : undefined}
              title={ant.amp ? `At the ${ant.amp}'s output; the HL2's own, driving it, under` : "The HL2's output"}
            />
            <Tile label="VSWR" value={ant.swr !== undefined ? swrText(ant.swr) : '—'} tone={ant.swr !== undefined ? swrTone(ant.swr) : undefined} title={ant.amp ? `At the ${ant.amp}'s output` : undefined} />
            <Tile label="ALC" value={dbOrNone(st.alcDb)} unit={st.alcDb < -0.05 ? 'dB' : undefined} />
            <Tile label="Output" value={num(st.outDbfs, 1)} unit="dBFS" />
          </div>
          {spec && <SpectrumChart db={spec} hz={st.sentSpectrumHz} height={96} live />}
        </div>
      )}
      {last ? (
        <div className="txl-last">
          <div className="txl-sub">
            Last over
            <span className="dim">
              {L.when(last.startMs)} · {L.duration(last.durationS)}
            </span>
          </div>
          <button className="txl-head" onClick={() => L.openHistory(last.id || null)} title="Its details, in the history">
            <b>{headline(last)}</b>
            <Result o={last} />
          </button>
          <div className="txl-tiles">
            <Tile label="Peak" value={num(last.peakW, 2)} unit="W" />
            <Tile label="Average" value={num(last.avgW, 2)} unit="W" />
            <Tile label="VSWR max" value={last.swrMax > 0 ? swrText(last.swrMax) : '—'} tone={swrTone(last.swrMax)} />
            <Tile label="ALC" value={dbOrNone(last.alcDb)} unit={last.alcDb < -0.05 ? 'dB' : undefined} />
          </div>
          {last.sFwdW.length > 0 && <StepCharts over={last} rowH={44} only={PANEL_ROWS} />}
        </div>
      ) : (
        <div className="txl-empty">{connected ? 'No transmissions logged yet: each over is kept here as it ends' : 'Not connected'}</div>
      )}
      {list && list.total > 0 && (
        <div className="txl-recent">
          <div className="txl-sub">
            Recent
            <span className="dim">
              {list.total} · {L.airtime(list.totalS)} on air
            </span>
          </div>
          <ul>
            {list.overs.map((o) => (
              <li key={String(o.id)}>
                <button onClick={() => L.openHistory(o.id)} className={o.cut ? 'cut' : ''}>
                  <span className="t">{L.when(o.startMs)}</span>
                  <span className="m">{o.mode}</span>
                  <span className="f">{(o.freqHz / 1e6).toFixed(3)}</span>
                  <span className="d">{L.duration(o.durationS)}</span>
                  <span className="w">{num(o.peakW, 1)} W</span>
                  <span className={`s ${swrTone(o.swrMax) ?? ''}`}>{o.swrMax > 0 ? (o.swrMax < 10 ? o.swrMax.toFixed(1) : swrText(o.swrMax)) : '—'}</span>
                </button>
              </li>
            ))}
          </ul>
          <div className="txl-pager">
            <button className="btn" disabled={page === 0} onClick={() => setPage(page - 1)} aria-label="Newer">
              ‹
            </button>
            <span className="dim">
              {page + 1} / {pages}
            </span>
            <button className="btn" disabled={page + 1 >= pages} onClick={() => setPage(page + 1)} aria-label="Older">
              ›
            </button>
            <button className="btn txl-more" onClick={() => L.openHistory()}>
              History…
            </button>
          </div>
        </div>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The history window

type Sort = 'start' | 'duration' | 'freq' | 'mode' | 'peak' | 'swr';

interface Filters {
  search: string;
  mode: string;
  band: string;
  radio: string;
  from: string;
  to: string;
  cutOnly: boolean;
}

const NO_FILTERS: Filters = { search: '', mode: '', band: '', radio: '', from: '', to: '', cutOnly: false };
const SIZES = [25, 50, 100];

function dayMs(d: string, end: boolean): number {
  if (!d) return 0;
  const t = new Date(`${d}T00:00:00`).getTime();
  return Number.isFinite(t) ? t + (end ? 86_400_000 : 0) : 0;
}

export function TxHistoryWindow() {
  const open = useTxLog((s) => s.open);
  if (!open) return null;
  return <History />;
}

function History() {
  const focus = useTxLog((s) => s.focus);
  const version = useTxLog((s) => s.version);
  const connected = useTxLog((s) => s.connected);
  const [f, setF] = useState<Filters>(NO_FILTERS);
  const [search, setSearch] = useState('');
  const [sort, setSort] = useState<{ by: Sort; asc: boolean }>({ by: 'start', asc: false });
  const [size, setSize] = useState(25);
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<TxHistoryPage | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmAll, setConfirmAll] = useState(false);
  const close = () => useTxLog.setState({ open: false, focus: null });

  // (typing: asked for a moment after the last key)
  useEffect(() => {
    const t = window.setTimeout(() => setF((x) => (x.search === search ? x : { ...x, search })), 250);
    return () => window.clearTimeout(t);
  }, [search]);
  useEffect(() => setOffset(0), [f, sort, size]);
  const q = useMemo<L.Query>(
    () => ({
      search: f.search,
      mode: f.mode,
      band: f.band,
      radio: f.radio,
      fromMs: BigInt(dayMs(f.from, false)),
      toMs: BigInt(dayMs(f.to, true)),
      cutOnly: f.cutOnly,
      sort: sort.by,
      ascending: sort.asc,
      offset,
      limit: size,
    }),
    [f, sort, size, offset],
  );
  useEffect(() => {
    if (!connected) return;
    let live = true;
    setBusy(true);
    L.query(q)
      .then((p) => {
        if (!live) return;
        setPage(p);
        setErr(null);
      })
      .catch((e: Error) => live && setErr(e.message))
      .finally(() => live && setBusy(false));
    return () => {
      live = false;
    };
  }, [q, connected, version]);
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (useTxLog.getState().focus !== null) useTxLog.setState({ focus: null });
      else close();
    };
    window.addEventListener('keydown', k);
    return () => window.removeEventListener('keydown', k);
  }, []);

  const filtered = JSON.stringify(f) !== JSON.stringify(NO_FILTERS);
  const exportCsv = async () => {
    // (everything matching, not just this page: 200 at a time)
    const all: TxOver[] = [];
    try {
      for (let o = 0; ; o += 200) {
        const p = await L.query({ ...q, offset: o, limit: 200 });
        all.push(...p.overs);
        if (all.length >= p.total || !p.overs.length) break;
      }
    } catch (e) {
      setErr((e as Error).message);
      return;
    }
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([L.csv(all)], { type: 'text/csv' }));
    a.download = `tx-log-${new Date().toISOString().slice(0, 10)}.csv`;
    a.click();
    window.setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
  };
  const th = (by: Sort | null, label: string, cls = '') =>
    by ? (
      <th className={cls} aria-sort={sort.by === by ? (sort.asc ? 'ascending' : 'descending') : 'none'}>
        <button onClick={() => setSort((s) => ({ by, asc: s.by === by ? !s.asc : by === 'mode' }))}>
          {label}
          <i>{sort.by === by ? (sort.asc ? '▲' : '▼') : ''}</i>
        </button>
      </th>
    ) : (
      <th className={cls}>{label}</th>
    );
  const radioName = (mac: string) => {
    const i = page?.radios.indexOf(mac) ?? -1;
    return (i >= 0 && page?.radioNames[i]) || mac;
  };
  const ids = page?.overs.map((o) => o.id) ?? [];

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && close()}>
      <section className="picker txh" role="dialog" aria-label="Transmission history">
        <header>
          <h2>Transmission history</h2>
          <span className="dim">{page ? `${page.all} over${page.all === 1 ? '' : 's'} in this session’s log` : ''}</span>
          <button className="btn" aria-label="Close" onClick={close}>
            ✕
          </button>
        </header>
        {focus !== null ? (
          <Detail id={focus} ids={ids} onDeleted={() => useTxLog.setState({ focus: null })} />
        ) : (
          <div className="txh-body">
            <div className="txh-filters">
              <input type="search" className="txh-search" placeholder="Search text, call, mode, radio, kHz…" value={search} onChange={(e) => setSearch(e.target.value)} aria-label="Search" />
              <select value={f.mode} onChange={(e) => setF({ ...f, mode: e.target.value })} aria-label="Mode">
                <option value="">All modes</option>
                {page?.modes.map((m) => (
                  <option key={m}>{m}</option>
                ))}
              </select>
              <select value={f.band} onChange={(e) => setF({ ...f, band: e.target.value })} aria-label="Band">
                <option value="">All bands</option>
                {page?.bands.map((b) => (
                  <option key={b}>{b}</option>
                ))}
              </select>
              {(page?.radios.length ?? 0) > 1 && (
                <select value={f.radio} onChange={(e) => setF({ ...f, radio: e.target.value })} aria-label="Radio">
                  <option value="">All radios</option>
                  {page?.radios.map((r) => (
                    <option key={r} value={r}>
                      {radioName(r)}
                    </option>
                  ))}
                </select>
              )}
              <label className="txh-date">
                From
                <input type="date" value={f.from} onChange={(e) => setF({ ...f, from: e.target.value })} />
              </label>
              <label className="txh-date">
                To
                <input type="date" value={f.to} onChange={(e) => setF({ ...f, to: e.target.value })} />
              </label>
              <button
                className={`btn ${f.cutOnly ? 'on' : ''}`}
                aria-pressed={f.cutOnly}
                onClick={() => setF({ ...f, cutOnly: !f.cutOnly })}
                title="Only overs the transmitter cut short (a trip, a fault, the time-out)"
              >
                Cut short
              </button>
              {filtered && (
                <button
                  className="btn"
                  onClick={() => {
                    setF(NO_FILTERS);
                    setSearch('');
                  }}
                >
                  Clear
                </button>
              )}
            </div>
            {page && (
              <div className="txh-kpis">
                <div>
                  <span>Overs</span>
                  <b>{page.total}</b>
                </div>
                <div>
                  <span>Time on air</span>
                  <b>{L.airtime(page.totalS)}</b>
                </div>
                <div>
                  <span>Highest power</span>
                  <b>
                    {page.peakW.toFixed(2)}
                    <small>W</small>
                  </b>
                </div>
                <div className={swrTone(page.swrMax) ?? ''}>
                  <span>Worst VSWR</span>
                  <b>{page.swrMax > 0 ? swrText(page.swrMax) : '—'}</b>
                </div>
              </div>
            )}
            {err && <p className="picker-error">{err}</p>}
            <div className={`txh-table ${busy ? 'busy' : ''}`}>
              <table>
                <thead>
                  <tr>
                    {th('start', 'Time')}
                    {th('mode', 'Mode')}
                    {th('freq', 'Frequency', 'r')}
                    {th(null, 'Band')}
                    {th('duration', 'Length', 'r')}
                    {th('peak', 'Peak', 'r')}
                    {th(null, 'Avg', 'r')}
                    {th('swr', 'VSWR', 'r')}
                    {th(null, 'Station')}
                    {th(null, 'Radio')}
                    {th(null, 'Sent / result', 'wide')}
                  </tr>
                </thead>
                <tbody>
                  {page?.overs.map((o) => (
                    <tr
                      key={String(o.id)}
                      onClick={() => useTxLog.setState({ focus: o.id })}
                      className={o.cut ? 'cut' : ''}
                      tabIndex={0}
                      onKeyDown={(e) => e.key === 'Enter' && useTxLog.setState({ focus: o.id })}
                    >
                      <td className="mono">{L.when(o.startMs)}</td>
                      <td>
                        <span className="txh-mode">{o.mode}</span>
                      </td>
                      <td className="r mono">{(o.freqHz / 1e3).toFixed(1)}</td>
                      <td>{o.band}</td>
                      <td className="r mono">{L.duration(o.durationS)}</td>
                      <td className="r mono">{o.peakW.toFixed(2)}</td>
                      <td className="r mono">{o.avgW.toFixed(2)}</td>
                      <td className={`r mono ${swrTone(o.swrMax) ?? ''}`}>{o.swrMax > 0 ? swrText(o.swrMax) : '—'}</td>
                      <td className="mono">{o.call || '—'}</td>
                      <td title={`${o.radioAddress} · ${o.radio}`}>{o.radioName || o.radioAddress}</td>
                      <td className="wide">
                        {o.text ? <span className="txh-text">{o.text}</span> : null}
                        <Result o={o} />
                      </td>
                    </tr>
                  ))}
                  {page && !page.overs.length && (
                    <tr>
                      <td colSpan={11} className="txl-empty">
                        {page.all ? 'Nothing matches' : 'No transmissions logged yet'}
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
            <div className="txh-foot">
              {page && page.total > 0 && (
                <>
                  <span className="dim">
                    {offset + 1}–{Math.min(offset + size, page.total)} of {page.total}
                  </span>
                  <button className="btn" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - size))}>
                    ‹ Newer
                  </button>
                  <button className="btn" disabled={offset + size >= page.total} onClick={() => setOffset(offset + size)}>
                    Older ›
                  </button>
                  <select value={size} onChange={(e) => setSize(Number(e.target.value))} aria-label="Rows a page">
                    {SIZES.map((n) => (
                      <option key={n} value={n}>
                        {n} a page
                      </option>
                    ))}
                  </select>
                </>
              )}
              <span className="txh-grow" />
              <button className="btn" disabled={!page?.total} onClick={() => void exportCsv()} title="Everything matching the filters, as a spreadsheet">
                Export CSV
              </button>
              {confirmAll ? (
                <>
                  <span className="warn-text">Remove all {page?.all} from the log?</span>
                  <button
                    className="btn danger"
                    onClick={() =>
                      void L.remove([], true)
                        .then(setPage)
                        .finally(() => setConfirmAll(false))
                    }
                  >
                    Remove all
                  </button>
                  <button className="btn" onClick={() => setConfirmAll(false)}>
                    Keep
                  </button>
                </>
              ) : (
                <button className="btn" disabled={!page?.all} onClick={() => setConfirmAll(true)}>
                  Clear log…
                </button>
              )}
            </div>
          </div>
        )}
      </section>
    </div>
  );
}

function Detail({ id, ids, onDeleted }: { id: bigint; ids: bigint[]; onDeleted: () => void }) {
  const [o, setO] = useState<TxOver | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [confirm, setConfirm] = useState(false);
  const last = useTxLog((s) => s.last);
  const top = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let live = true;
    setConfirm(false);
    // (the newest, as it was pushed, is already whole)
    if (last && last.id === id) {
      setO(last);
      setErr(null);
      return;
    }
    setO(null);
    L.get(id)
      .then((x) => live && (setO(x), setErr(null)))
      .catch((e: Error) => live && setErr(e.message));
    top.current?.scrollIntoView({ block: 'nearest' });
    return () => {
      live = false;
    };
  }, [id, last]);
  const i = ids.indexOf(id);
  const go = (to: bigint | undefined) => to !== undefined && useTxLog.setState({ focus: to });

  return (
    <div className="txh-body txh-detail" ref={top}>
      <div className="txh-nav">
        <button className="btn" onClick={() => useTxLog.setState({ focus: null })}>
          ‹ All transmissions
        </button>
        <span className="txh-grow" />
        <button className="btn" disabled={i <= 0} onClick={() => go(ids[i - 1])} title="The one above in the list">
          ‹ Previous
        </button>
        <button className="btn" disabled={i < 0 || i + 1 >= ids.length} onClick={() => go(ids[i + 1])} title="The one below in the list">
          Next ›
        </button>
      </div>
      {err && <p className="picker-error">{err}</p>}
      {!o && !err && <p className="picker-empty">Loading…</p>}
      {o && (
        <>
          <div className="txh-title">
            <div>
              <h3>{headline(o)}</h3>
              <span className="dim">
                {new Date(Number(o.startMs)).toLocaleString([], { dateStyle: 'medium', timeStyle: 'medium' })} · {new Date(Number(o.startMs)).toISOString().slice(11, 19)} UTC ·{' '}
                {L.duration(o.durationS)}
              </span>
            </div>
            <Result o={o} />
          </div>
          <div className="txh-tiles">
            <Tile label="Peak power" value={num(o.peakW, 2)} unit="W" />
            <Tile label="Average power" value={num(o.avgW, 2)} unit="W" />
            <Tile label="Reflected" value={num(o.revW, 2)} unit="W" />
            <Tile label="VSWR max" value={o.swrMax > 0 ? swrText(o.swrMax) : '—'} tone={swrTone(o.swrMax)} />
            <Tile label="VSWR average" value={o.swrAvg > 0 ? swrText(o.swrAvg) : '—'} tone={swrTone(o.swrAvg)} />
            <Tile label="Back-off" value={dbOrNone(o.backoffDb)} unit={o.backoffDb < -0.05 ? 'dB' : undefined} tone={o.backoffDb < -0.05 ? 'warn' : undefined} />
            <Tile label="PA temperature" value={num(o.tempC, 0)} unit="°C" tone={o.tempC >= 55 ? 'bad' : o.tempC >= 48 ? 'warn' : undefined} />
            <Tile label="PA current" value={num(o.currentA, 2)} unit="A" />
            {o.ampTempC > 0 && <Tile label={`${o.amp || 'Amplifier'} temperature`} value={num(o.ampTempC, 0)} unit="°C" tone={o.ampTempC >= 70 ? 'warn' : undefined} />}
            {o.amp && <Tile label="Drive power" value={num(o.driveW, 2)} unit="W" title={`The radio's own highest output, into the ${o.amp}`} />}
            <Tile
              label="Mic / waveform"
              value={Number.isFinite(o.micAvg) ? `${num(o.micMin, 1)} / ${num(o.micAvg, 1)} / ${num(o.micMax, 1)}` : '—'}
              unit={Number.isFinite(o.micAvg) ? 'dBFS' : undefined}
              tone={micAdvice(o.mode, o.micMax).tone}
              title={['Peak per 20 ms: lowest / average / highest', micAdvice(o.mode, o.micMax).text].filter(Boolean).join('. ')}
            />
            <Tile label="Output peak" value={num(o.outDbfs, 1)} unit={Number.isFinite(o.outDbfs) ? 'dBFS' : undefined} />
            <Tile label="ALC" value={dbOrNone(o.alcDb)} unit={o.alcDb < -0.05 ? 'dB' : undefined} />
            <Tile label="Drive" value={`${o.drive4} · ${o.driveDb.toFixed(1)} dB`} title="The radio's 4-bit drive and the digital level" />
          </div>
          {o.amp && <p className="dim">Power and VSWR as the {o.amp} measured them while it transmitted (the radio&apos;s own in standby)</p>}
          {micAdvice(o.mode, o.micMax).text && <p className={`txh-advice ${micAdvice(o.mode, o.micMax).tone ?? ''}`}>{micAdvice(o.mode, o.micMax).text}</p>}
          <div className="txh-cols">
            <div className="txh-card">
              <h4>Readings through the over</h4>
              <StepCharts over={o} rowH={62} />
            </div>
            <div className="txh-side">
              <div className="txh-card">
                <h4>Spectrum as sent</h4>
                {o.spectrum.length ? (
                  <SpectrumChart db={o.spectrum} hz={o.spectrumHz} height={170} />
                ) : (
                  <div className="txl-empty">{o.mode === 'CW' || o.mode === 'Tune' ? 'The radio makes the carrier itself: no I/Q to show' : 'None kept'}</div>
                )}
              </div>
              <div className="txh-card">
                <h4>Details</h4>
                <dl className="txh-dl">
                  <dt>Station</dt>
                  <dd>
                    {o.call || <span className="dim">no callsign was set</span>}
                    {o.locator && <span className="dim"> · {o.locator}</span>}
                  </dd>
                  <dt>Radio</dt>
                  <dd>
                    {o.radioName || '—'}
                    <span className="dim mono">
                      {' '}
                      · {o.radioAddress} · {o.radio}
                    </span>
                  </dd>
                  <dt>Frequency</dt>
                  <dd className="mono">{(o.freqHz / 1e3).toFixed(3)} kHz</dd>
                  {o.label && (
                    <>
                      <dt>Source</dt>
                      <dd>{o.label}</dd>
                    </>
                  )}
                  {o.text && (
                    <>
                      <dt>Sent</dt>
                      <dd className="mono txh-sent">{o.text}</dd>
                    </>
                  )}
                  {o.levelDb !== 0 && (
                    <>
                      <dt>Level</dt>
                      <dd>{o.levelDb.toFixed(1)} dB</dd>
                    </>
                  )}
                  <dt>PureSignal</dt>
                  <dd>{o.ps ? 'correcting' : 'off'}</dd>
                  <dt>Ended</dt>
                  <dd>{o.result}</dd>
                  {o.faults.length > 0 && (
                    <>
                      <dt>Faults</dt>
                      <dd className="warn-text">{o.faults.join(', ')}</dd>
                    </>
                  )}
                  <dt>Steps</dt>
                  <dd className="dim">
                    {o.sFwdW.length} of {o.stepMs} ms
                  </dd>
                </dl>
              </div>
            </div>
          </div>
          <div className="txh-foot">
            <button
              className="btn"
              onClick={() => {
                const a = document.createElement('a');
                a.href = URL.createObjectURL(new Blob([L.csv([o])], { type: 'text/csv' }));
                a.download = `tx-over-${new Date(Number(o.startMs)).toISOString().replace(/[:.]/g, '-').slice(0, 19)}.csv`;
                a.click();
                window.setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
              }}
            >
              Export CSV
            </button>
            <span className="txh-grow" />
            {confirm ? (
              <>
                <span className="warn-text">Remove this over from the log?</span>
                <button className="btn danger" onClick={() => void L.remove([o.id]).then(onDeleted, (e: Error) => setErr(e.message))}>
                  Remove
                </button>
                <button className="btn" onClick={() => setConfirm(false)}>
                  Keep
                </button>
              </>
            ) : (
              <button className="btn" onClick={() => setConfirm(true)}>
                Remove…
              </button>
            )}
          </div>
        </>
      )}
    </div>
  );
}
