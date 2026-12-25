// A decoder's own window (FT8 / FT4 / FT2 / FST4; WSPR's is WsprWindow.tsx, FST4W's Fst4wWindow.tsx), drawn by the main window into its pop-up: the receiver it decodes and what it
// should be set to, the quick-tune dials, the period's progress, and the decodes. Its keys go to the main window
// (Space is the PTT there too). Closing it leaves the decoder running; Stop takes it off the receiver.

import { entitle } from '../engine/windows';
import * as qrz from '../engine/qrz';
import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { NO_PACE, paceText } from '../engine/pace';
import { useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import type { FtDecode, FtState } from '../engine/decoders/ft';
import { withFox } from '../engine/decoders/sfox';
import type { Ft2State } from '../engine/decoders/ft2';
import { useStation } from '../engine/station';
import * as digilink from '../engine/digilink';
import { Marked } from './Marked';
import { Mode } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import * as ftqso from '../engine/ftqso';
import type { TxLine } from '../engine/ftqso';
import { modsOf, senderOf } from '../engine/ftseq';
import * as grids from '../engine/grids';
import * as cty from '../engine/cty';
import { FtTx } from './FtTx';
import { pickedClass, type Picked } from './decpick';
import { FtWaterfall, useCallsShown } from './FtWaterfall';
import * as ftcalls from '../engine/ftcalls';
import * as ftfilter from '../engine/ftfilter';
import { PlaceFilters } from './PlaceFilters';
import type * as cand from '../engine/candidates';
import { CandidatesPopup, useCandidates } from './Candidates';
import { FtMark, PathCells, stationMenu, RowHears, RowLotw } from './FtCells';
import { openQsos } from './FtQsos';
import { FtFilesDialog } from './FtFiles';
import { useRowMenu } from './RowMenu';
import { openRun } from './RunWindow';
import { ReportChecks } from './ReportChecks';
import { WsprWindow } from './WsprWindow';
import { Fst4wWindow } from './Fst4wWindow';
import { CwWindow } from './CwWindow';
import { RttyWindow } from './RttyWindow';
import { PskWindow } from './PskWindow';
import { SstvWindow } from './SstvWindow';
import { JttyWindow } from './JttyWindow';
import { Js8Window } from './Js8Window';
import { PacketWindow } from './PacketWindow';


/** A key as WSJT-X names it ("Alt+H", "F4", "Escape"), from the key's position (Alt changes the character on a Mac). */
function keyName(e: KeyboardEvent): string {
  const base = /^Key[A-Z]$/.test(e.code) ? e.code.slice(3) : /^F\d+$/.test(e.code) || e.code === 'Escape' ? e.code : '';
  if (!base) return '';
  return (e.ctrlKey ? 'Ctrl+' : '') + (e.altKey ? 'Alt+' : '') + (e.shiftKey ? 'Shift+' : '') + base;
}

const NONE: FtState = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false };
const noSub = () => () => {};
const noGet = () => NONE;

export function useInstance(rx: number): host.FtLike | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.instance(rx);
}

export const hhmmss = (ms: number) => new Date(ms).toISOString().slice(11, 19).replace(/:/g, '');
/** At most this many rows drawn (the newest). */
const ROWS = 1000;

export function DecoderWindow({ rx }: { rx: number }) {
  const kind = useStore((s) => s.decoders[rx]?.kind);
  return kind === 'wspr' ? <WsprWindow rx={rx} /> : kind === 'fst4w' ? <Fst4wWindow rx={rx} /> : kind === 'cw' ? <CwWindow rx={rx} /> : kind === 'rtty' ? <RttyWindow rx={rx} /> : kind === 'sstv' ? <SstvWindow rx={rx} /> : kind === 'jtty' ? <JttyWindow rx={rx} /> : kind === 'psk' ? <PskWindow rx={rx} /> : kind === 'js8' ? <Js8Window rx={rx} /> : kind === 'packet' ? <PacketWindow rx={rx} /> : <FtWindow rx={rx} />;
}

function FtWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'ft' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  // The filters (the list's and the waterfalls' calls')
  const flt = useSyncExternalStore(ftfilter.onFilter, () => ftfilter.filterOf(rx));
  const setFlt = (p: Partial<ftfilter.DecFilter>) => ftfilter.setFilter(rx, { ...ftfilter.filterOf(rx), ...p });
  const [ctyIn, setCtyIn] = useState(false);
  const callsWf = useCallsShown('wf');
  const callsPan = useCallsShown('pan');
  const [now, setNow] = useState(Date.now());
  const [picked, setPicked] = useState<Picked | null>(null);
  // (the country table, fetched on first use: the rows again once it's in)
  useEffect(() => {
    const stop = cty.onReady(() => {
      setNow(Date.now());
      setCtyIn(true);
    });
    return () => void stop();
  }, []);
  const rootRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 250);
    return () => window.clearInterval(t);
  }, []);

  const ids = Object.keys(receivers).map(Number);
  const L = r ? V.letter(ids, rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const mode = spec?.opts.mode ?? 'ft8';
  const name = D.MODE_NAME[mode];

  // The window's title: what it decodes, where.
  const radio = useRadioName();
  useEffect(() => {
    const doc = rootRef.current?.ownerDocument;
    entitle(doc, `${name} · ${L} ${(dial / 1e3).toFixed(1)} kHz · ${radio}`);
  }, [name, L, dial, radio]);

  const me = useStation().call;
  // The QSO driver (in the main window: it goes on with this window closed).
  const q = useMemo(() => (spec ? decwin.ftQsoOf(rx) : null), [rx, spec?.opts.mode, !!spec]);
  const qv = useSyncExternalStore(q?.subscribe ?? noSub, q?.getVersion ?? (() => 0));
  void qv;
  // WSJT-X's keys in this window (before they go on to the main window's); any key or click restarts the watchdog.
  useEffect(() => {
    const doc = rootRef.current?.ownerDocument;
    if (!doc || !q) return;
    const down = (e: KeyboardEvent) => {
      q.seq.touched();
      const t = e.target as HTMLElement | null;
      if (t?.closest?.('[role="menu"]')) return;
      if (t && (t.tagName === 'INPUT' || t.tagName === 'SELECT' || t.tagName === 'TEXTAREA') && e.code !== 'Escape' && !e.altKey) return;
      const n = keyName(e);
      if (n && q.key(n)) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    const press = () => q.seq.touched();
    doc.addEventListener('keydown', down, true);
    doc.addEventListener('pointerdown', press, true);
    return () => {
      doc.removeEventListener('keydown', down, true);
      doc.removeEventListener('pointerdown', press, true);
    };
  }, [q]);
  // (Hound: a SuperFox's messages too, from the decoder beside)
  const foxDecodes = q?.fox?.get().decodes;
  const decodes = useMemo(() => withFox(st.decodes, foxDecodes), [st.decodes, foxDecodes]);
  const rows = useMemo(() => {
    const out = decodes.filter((d) =>
      (!q || q.shows(d)) &&
      ftfilter.passes(flt, d.message, () => {
        const c = senderOf(d.message).call;
        return c ? cty.lookup(c) : null;
      }, me),
    );
    return out.length > ROWS ? out.slice(out.length - ROWS) : out;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [decodes, flt, ctyIn, me, q?.hound, q?.seq.s.houndRxAll]);

  // Who hears me (PSK Reporter, followed while a decoder runs): each row's badge, and the candidates.
  const band = LF.bandOf(dial);
  const [candOpen, setCandOpen] = useState(false);
  const [filesOpen, setFilesOpen] = useState(false);
  // (the window's countries and continents narrow them too)
  const cands = useCandidates(st.decodes, band, name, me, q, now, (call) => ftfilter.placePasses(flt, cty.lookup(call)), D.recentMs(mode));
  const evFor = cands.evFor;
  const nReady = cands.ready;
  const feed = cands.feed;


  if (!spec) return <div className="decwin" ref={rootRef} />;

  const p = r?.params;
  const warn: string[] = [];
  if (p && p.mode !== Mode.USB) warn.push('not USB');
  const lo = p?.lowHz ?? 0;
  const hi = p?.highHz ?? 0;
  if (p && (lo > D.SEARCH[0] + 100 || hi < D.SEARCH[1] - 200)) warn.push(`passband ${(lo / 1000).toFixed(1)}–${(hi / 1000).toFixed(1)} kHz`);
  if (p?.nr?.enabled) warn.push('NR on');
  const onDial = D.onDial(mode, dial);
  const P = D.PERIOD_MS[mode];
  const reduced = (st as Partial<Ft2State>).reduced ?? null;
  const slow = reduced !== null ? `${name} at depth ${reduced} for now: at depth ${spec.opts.depth} its decodes came too late to answer.` : paceText(st.pace, name, P, spec?.opts.depth ?? 1);
  const frac = ((now % P) + P) % P / P;

  let status: string;
  if (st.status === 'error') status = `The decoder failed: ${st.error ?? 'unknown'}${/fetch|import|404|load/i.test(st.error ?? '') ? ` (this build has no FT decoder: npm run ${mode === 'ft2' ? 'build-ft2' : D.isFst4(mode) ? 'build-fst4' : 'fetch-ft'})` : ''}`;
  else if (st.status === 'loading') status = 'Loading the decoder…';
  else if (st.decoding !== null) status = `Decoding ${hhmmss(st.decoding)}…`;
  else if (st.last) status = `${hhmmss(st.last.periodMs)}: ${st.last.count} decode${st.last.count === 1 ? '' : 's'} in ${(st.last.ms / 1000).toFixed(1)} s`;
  else status = 'Waiting for the first whole period';

  // Band Activity: every decode; Rx Frequency (WSJT-X's right pane): what came on my Rx frequency, to me, or
  // between me and the DX, with what I sent.
  const txl = q?.txLines ?? [];
  const rxRows = q ? rows.filter((d) => q.rxIds.has(d.id)) : [];
  return (
    <div className="decwin" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`${name} on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <span className="dec-freq">{(dial / 1e3).toFixed(1)} kHz</span>
        {q?.cur?.state === 'on' && (
          <span className="dec-onair" role="status" title="Transmitting now">
            TX {q.cur.sent || q.cur.text}
          </span>
        )}
        <select aria-label="Mode" value={D.modeOf(spec)} onChange={(e) => decwin.setFtMode(rx, e.target.value as 'ft8' | 'ft4' | 'ft2' | 'fst4')}>
          <option value="ft8">FT8</option>
          <option value="ft4">FT4</option>
          <option value="ft2">FT2</option>
          <option value="fst4">FST4</option>
        </select>
        {D.isFst4(mode) && (
          <select aria-label="Period" title="How long each transmission's period is: both stations need the same. Longer reaches weaker signals: each doubling, about 3 dB" value={D.fst4Period(mode)} onChange={(e) => decwin.setPeriod(rx, Number(e.target.value))}>
            {D.FST4_PERIODS.map((p) => (
              <option key={p} value={p}>
                {p} s
              </option>
            ))}
          </select>
        )}
        <select
          aria-label="Dial"
          title="Tune to a band's usual dial (USB, set for the decoder)"
          value={onDial ?? ''}
          onChange={(e) => {
            const hz = Number(e.target.value);
            // (never while an over of mine is on the air: after it, Enable Tx off)
            if (hz) (q ? q.whenOff(() => decwin.tuneToDial(rx, hz)) : decwin.tuneToDial(rx, hz));
          }}
        >
          {onDial === null && <option value="">Band…</option>}
          {D.DIALS[mode].map((hz) => (
            <option key={hz} value={hz}>
              {D.bandName(hz)} {(hz / 1e6).toFixed(4).replace(/0+$/, '')}
            </option>
          ))}
        </select>
        <select
          aria-label="Depth"
          title="How hard it looks: 1 fast, 3 the most decodes (and the most CPU)"
          value={spec.opts.depth}
          onChange={(e) => decwin.update(rx, (s) => (s.kind === 'ft' ? { ...s, opts: { ...s.opts, depth: Number(e.target.value) } } : s))}
        >
          <option value={1}>Depth 1</option>
          <option value={2}>Depth 2</option>
          <option value={3}>Depth 3</option>
        </select>
        <label className="dec-check" title="The receiver's audio uncompressed (PCM, 12 kHz, ~190 kb/s) while it decodes: Opus loses weak signals">
          <input type="checkbox" checked={spec.lossless} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
          Lossless
        </label>
        <ReportChecks rx={rx} spec={spec} />
        <button className="btn" title="The QSOs heard going on (a table or a map), and the stations heard (on a map): their own window" onClick={() => openQsos(rx)}>
          QSOs &amp; map
        </button>
        <button className={`btn ${filesOpen ? 'on' : ''}`} aria-expanded={filesOpen} title="Keep the decodes in ALL.TXT and the periods' audio as WAVs, on the server's disk" onClick={() => setFilesOpen(!filesOpen)}>
          Keep files
        </button>
        {spec.kind === 'ft' && (
          <button className={`btn dec-run-btn ${q?.seq.auto ? 'running' : ''}`} title="The Run window: start and stop the automatic run, what it's doing, its numbers, the candidates and its settings" onClick={() => openRun(rx)}>
            ▶ Run
          </button>
        )}
        <button className="btn dec-stop" title={`Stop decoding ${L} (closes this window)`} onClick={() => decwin.detach(rx)}>
          Stop
        </button>
      </div>
      {warn.length > 0 && (
        <div className="dec-warn" role="status">
          <span>
            {L} is {warn.join(', ')}: {name} wants USB, {D.SEARCH[0] / 1000}–{D.SEARCH[1] / 1000} kHz, no NR
          </span>
          <button className="btn" title={`Set ${L} to USB, ${D.SEARCH[0] / 1000}–${D.SEARCH[1] / 1000} kHz, NR off`} onClick={() => decwin.fixReceiver(rx)}>
            Fix
          </button>
        </div>
      )}
      {slow && (
        <div className="dec-warn" role="status">
          <span>{slow}</span>
        </div>
      )}
      <div className="dec-status">
        <div className="dec-prog" title={`${name} period: ${Math.floor((frac * P) / 1000)} of ${P / 1000} s`}>
          <div style={{ width: `${frac * 100}%` }} />
        </div>
        <span className={st.status === 'error' ? 'dec-err' : ''}>{status}</span>
        {!st.stamped && st.last && <span className="dec-err" title="The server didn't time the audio: periods are cut by this browser's clock (DT may be off)">browser clock</span>}
      </div>
      {q && <FtWaterfall rx={rx} inst={inst} q={q} mode={mode} />}
      <div className="dec-tools">
        <input type="search" placeholder="Filter (call, grid…)" aria-label="Filter" value={flt.text} onChange={(e) => setFlt({ text: e.target.value })} />
        <label className="dec-check" title="Only the CQs, and any station calling me (in red)">
          <input type="checkbox" checked={flt.cqOnly} onChange={(e) => setFlt({ cqOnly: e.target.checked })} />
          CQ only
        </label>
        <PlaceFilters f={flt} onChange={(f) => ftfilter.setFilter(rx, f)} />
        <label className="dec-check" title="The last cycle's calls along the top of this waterfall (click one to answer it)">
          <input type="checkbox" checked={callsWf} onChange={(e) => ftcalls.showOn('wf', e.target.checked)} />
          Calls on waterfall
        </label>
        <label className="dec-check" title="The calls on the main waterfall too, each in the slot it was heard in (click one to answer it)">
          <input type="checkbox" checked={callsPan} onChange={(e) => ftcalls.showOn('pan', e.target.checked)} />
          On main waterfall
        </label>
        {q && (
          <button
            className={`btn dec-cand-btn ${nReady ? 'ready' : ''} ${candOpen ? 'on' : ''}`}
            aria-expanded={candOpen}
            title={
              feed === 'off'
                ? 'Candidates: who to call. No callsign set, so PSK Reporter can’t say who hears me'
                : `Candidates: stations heard in the last ${D.recentMs(mode) / 60_000} minutes, not worked on ${band}, ranked by whether they can hear me (PSK Reporter) and are free. ${nReady} calling CQ or free that hear me`
            }
            onClick={() => setCandOpen(!candOpen)}
          >
            <span className="hm-g">⇄</span> {nReady}
          </button>
        )}
        <span className="dec-count">{rows.length < decodes.length ? `${rows.length} of ${decodes.length}` : decodes.length} decodes</span>
        <button className="btn" onClick={() => digilink.clear(rx, inst)}>
          Clear
        </button>
      </div>
      <div className={`dec-panes ${q ? 'split' : ''}`}>
        <DecList label="Band Activity" rows={newestFirst(merge(rows, txl))} q={q} me={me} wide at={{ band: LF.bandOf(dial), mode: name }} picked={picked} onPick={setPicked} evFor={evFor} />
        {q && <DecList label="Rx Frequency" rows={newestFirst(merge(rxRows, txl.filter((t) => t.periodMs >= (q?.rxFrom ?? 0))))} q={q} me={me} wide={false} at={{ band: LF.bandOf(dial), mode: name }} picked={picked} onPick={setPicked} evFor={evFor} />}
        {q && candOpen && <CandidatesPopup c={cands} q={q} at={{ band, mode: name }} now={now} onClose={() => setCandOpen(false)} />}
      </div>
      {q && <FtTx q={q} />}
      {filesOpen && <FtFilesDialog onClose={() => setFilesOpen(false)} />}
    </div>
  );
}

type Row = FtDecode | { tx: TxLine };
const periodOf = (x: Row) => ('tx' in x ? x.tx.periodMs : x.periodMs);

/** The rows by cycle, the newest cycle first (each one's rows in their own order: this station's line, then what
 * was heard). */
function newestFirst(rows: Row[]): Row[] {
  const out: Row[] = [];
  let end = rows.length;
  while (end > 0) {
    let start = end - 1;
    while (start > 0 && periodOf(rows[start - 1]!) === periodOf(rows[end - 1]!)) start--;
    for (let k = start; k < end; k++) out.push(rows[k]!);
    end = start;
  }
  return out;
}

/** The decodes with this station's own lines among them, by period. */
function merge(rows: FtDecode[], tx: TxLine[]): (FtDecode | { tx: TxLine })[] {
  if (!tx.length) return rows;
  const from = rows.length ? rows[0]!.periodMs : -Infinity;
  const out: (FtDecode | { tx: TxLine })[] = [];
  let j = 0;
  const own = tx.filter((t) => t.periodMs >= from);
  for (const r of rows) {
    while (j < own.length && own[j]!.periodMs <= r.periodMs) out.push({ tx: own[j++]! });
    out.push(r);
  }
  while (j < own.length) out.push({ tx: own[j++]! });
  return out;
}

/** A pane of decodes (newest cycle at the top, a rule between cycles): Band Activity, wide (distance, bearing,
 * country), or Rx Frequency. It follows the newest unless scrolled down; then what's in view stays put. */
function DecList({ label, rows, q, me, wide, at, picked, onPick, evFor }: { label: string; rows: Row[]; q: ftqso.FtQso | null; me: string; wide: boolean; at: { band: string; mode: string }; picked: Picked | null; onPick: (p: Picked) => void; evFor: (call: string) => cand.Evidence }) {
  const [follow, setFollow] = useState(true);
  const listRef = useRef<HTMLDivElement>(null);
  const height = useRef(0);
  const top = rows.length ? (('tx' in rows[0]! ? 't' : 'd') + periodOf(rows[0]!) + rows.length) : '';
  useLayoutEffect(() => {
    const el = listRef.current;
    if (!el) return;
    if (follow) el.scrollTop = 0;
    else el.scrollTop += el.scrollHeight - height.current;
    height.current = el.scrollHeight;
  }, [top, follow]);

  let lastPeriod = NaN;
  let band = false;
  const rowMenu = useRowMenu();
  return (
    <div className={`dec-pane ${wide ? 'wide' : 'rxf'}`}>
      <div className="dec-pane-h">{label}</div>
      <div
        className="dec-list"
        ref={listRef}
        onScroll={(e) => {
          const atTop = e.currentTarget.scrollTop < 24;
          if (atTop !== follow) setFollow(atTop);
        }}
      >
        <table className="dec-table">
          <thead>
            <tr>
              <th>UTC</th>
              <th>dB</th>
              <th>DT</th>
              <th>Freq</th>
              {wide && (
                <>
                  <th title="Distance from this station's locator, km (from the locator the sender sent, now or earlier)">km</th>
                  <th title="Bearing from this station, degrees from true north">Az</th>
                  <th className="dec-cont" title="The sender's continent (from cty.dat)">Cont</th>
                  <th className="dec-cty" title="The sender's country (DXCC entity, from cty.dat)">Country</th>
                </>
              )}
              <th className="dec-msg">Message</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((x, i, all) => {
              // (a rule between cycles)
              const cycle = i > 0 && periodOf(all[i - 1]!) !== periodOf(x) ? ' dec-cycle' : '';
              if ('tx' in x) {
                const t = x.tx;
                return (
                  <tr key={`tx${t.periodMs}`} className={`dec-tx${cycle}`} onDoubleClick={(e) => q?.doubleClickTx(t, modsOf(e))} title="Sent by this station">
                    <td>{hhmmss(t.periodMs)}</td>
                    <td className="num">Tx</td>
                    <td className="num" />
                    <td className="num">{t.freq}</td>
                    {wide && (
                      <>
                        <td className="num" />
                        <td className="num" />
                        <td className="dec-cont" />
                        <td className="dec-cty" />
                      </>
                    )}
                    <td className="dec-msg">{t.message}</td>
                  </tr>
                );
              }
              const d = x;
              if (d.periodMs !== lastPeriod) {
                lastPeriod = d.periodMs;
                band = !band;
              }
              const cq = /^CQ\b/.test(d.message);
              const mine = !!me && new RegExp(`(^|\\s|<)${me.replace(/[/]/g, '\\/')}(>|\\s|$)`).test(d.message);
              const dx = !!q?.seq.dxCall && d.message.split(' ').some((w) => w.replace(/[<>]/g, '') === q.seq.dxCall);
              return (
                <tr
                  key={d.id}
                  className={`${band ? 'dec-alt' : ''} ${cq ? 'dec-cq' : ''} ${mine ? 'dec-mine' : ''} ${dx ? 'dec-dx' : ''}${cycle}${pickedClass(picked, d.id)}`}
                  onClick={() => {
                    if (picked?.id !== d.id) onPick({ id: d.id, n: 0 });
                    qrz.clicked(senderOf(d.message).call);
                  }}
                  onDoubleClick={(e) => {
                    e.preventDefault();
                    onPick({ id: d.id, n: picked?.id === d.id ? picked.n + 1 : 1 });
                    void q?.doubleClick(d, modsOf(e));
                  }}
                  {...rowMenu.on(senderOf(d.message).call, () => stationMenu(senderOf(d.message).call, q ? () => void q.doubleClick(d, []) : undefined))}
                  title={`Double-click: answer (Shift: Tx frequency too, Ctrl: both, Alt: without Enable Tx). Right-click: more${qrz.windowOpen() ? '. Click: look up the sender' : ''}`}
                >
                  <td>{hhmmss(d.periodMs)}</td>
                  <td className="num">{d.snr}</td>
                  <td className="num">{d.dt.toFixed(1)}</td>
                  <td className="num">{Math.round(d.freq)}</td>
                  {wide && <PathCells message={d.message} />}
                  <td className="dec-msg">
                    <FtMark message={d.message} at={at} />
                    <RowLotw message={d.message} />
                    <RowHears message={d.message} evFor={evFor} />
                    <Marked d={d} />
                    {d.lowConfidence ? ' ?' : ''}
                    {d.ap ? <span className="dec-ap"> a{d.ap}</span> : null}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {rowMenu.menu}
      {!follow && (
        <button className="btn dec-newest" onClick={() => setFollow(true)}>
          ↑ Newest
        </button>
      )}
    </div>
  );
}
