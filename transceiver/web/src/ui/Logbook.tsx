// The logbook: the Log button (the top bar), and its window (drawn by the main window, as the decoders' are). The
// window is a contest logger's entry: the call, the reports and exchange, name, grid, QTH, a comment and notes, the
// frequency and mode the radio's unless typed, the time when logged unless typed; Space moves on, Enter logs, Esc
// or Alt+W wipes. As the call is typed: check partial (the logs' calls with it anywhere in them), N+1 (those one
// character off), what was worked before, and DUPE by the logbook's rule; its country, zone and beam heading; from
// QRZ.com, if an account is set, its name, QTH and grid. Below it, the logbook's QSOs, searched as typed, a click to
// edit one. And the logbooks: made for a contest or a callsign, imported and exported as ADIF, deleted only by
// typing a name.

import { useEffect, useMemo, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as LB from '../engine/logbook';
import { esmSlot } from '../engine/autofill';
import { SideSwitch, useLogPref } from './FillRow';
import { UploadsDialog } from './Uploads';
import { ADIF_NAMES } from './adifnames';
import { WhyNot } from './LogAwards';
import { LogCopies } from './LogCopies';
import { LogDone, QsoList } from './LogList';
import { ActChip, ActDialog, ActStrip, useActTitle } from './Activation';
import * as Act from '../engine/activation';
import { useAct } from './actctl';
import { LogStats } from './LogStats';
import * as U from '../engine/uploads';
import * as LF from '../engine/logfields';
import * as P from '../engine/prefs';
import * as Q from '../engine/qrz';
import * as cty from '../engine/cty';
import * as MH from '../engine/maidenhead';
import { useStation } from '../engine/station';
import * as windows from '../engine/windows';
import * as M from '../engine/cwmem';
import { bookOf, usePskSet } from '../engine/pskset';
import { CabrilloPanel } from './Cabrillo';
import { LotwMark } from './FtCells';
import { CallFlag } from './CallFlag';
import { RefInput } from './RefInput';
import { CalendarDialog, HistoryDialog, ScoreChip, ScoreHost, setEditHook, VerdictText } from './Contest';
import * as C from '../engine/contest';
import * as CN from '../engine/contestnow';
import * as RD from '../engine/refdir';
import { openFor } from './openctl';

/** The log window opened, or brought forward; its call field to type in. */
export function openLog(): void {
  if (!windows.open(LB.WIN, { size: { w: 980, h: 780 }, at: P.get('logWin'), onMoved: (g) => P.put('logWin', g) })) return;
  setTimeout(() => focusField?.(), 50);
}
LB.setOpenHook(openLog);
/** A QSO to put right, from the contest score: in the entry, to edit. */
setEditHook((id) => {
  const { lookup } = LB.useLog.getState();
  const i = lookup.idx.id.indexOf(id);
  if (i < 0) return;
  void LB.qsos(lookup.idx.book[i]!, lookup.idx.call[i]!).then((rows) => {
    const r = rows.find((x) => x.id === id);
    if (!r) return notify('That QSO isn’t in the logbook any more');
    P.put('logView', 'entry');
    LB.edit(r);
    openLog();
  }, (e: Error) => notify(e.message));
});

/** Set by the window while it's open: puts the cursor in the next field to type (the call, or the first empty one
 * after it once there's a call). */
let focusField: (() => void) | null = null;

export function LogButton() {
  const denied = LB.useLog((s) => s.denied);
  const book = LB.useLog((s) => LB.activeBook(s));
  const problems = LB.useLog((s) => LB.uploadProblems(s).map(U.problemText).join('\n'));
  const act = useActTitle();
  return (
    <button
      className={`btn log-btn ${denied ? 'dim' : ''} ${problems ? 'log-btn-alert' : ''}`}
      title={
        denied
          ? `The logbook: ${denied}`
          : `The logbook${book ? ` (${book.name}${book.station_call ? `, ${book.station_call}` : ''}: ${book.count} QSOs)` : ''}: log a QSO, look calls up as they're typed, the logbooks${act ? `\n\n${act}` : ''}${problems ? `\n\nUploads: ${problems}` : ''}`
      }
      onClick={openLog}
    >
      Log
      <ActChip />
      {problems && <span className="log-btn-bang">!</span>}
    </button>
  );
}

const CONTEST_IDS = [
  'CQ-WW-CW',
  'CQ-WW-SSB',
  'CQ-WW-RTTY',
  'CQ-WPX-CW',
  'CQ-WPX-SSB',
  'CQ-WPX-RTTY',
  'CQ-160-CW',
  'CQ-160-SSB',
  'CQ-VHF',
  'ARRL-DX-CW',
  'ARRL-DX-SSB',
  'ARRL-SS-CW',
  'ARRL-SS-SSB',
  'ARRL-FD',
  'ARRL-10',
  'ARRL-160',
  'ARRL-RTTY',
  'ARRL-DIGI',
  'ARRL-VHF-JAN',
  'IARU-HF',
  'WW-DIGI',
  'NAQP-CW',
  'NAQP-SSB',
  'NAQP-RTTY',
  'RSGB-IOTA',
  'RSGB-80M-CC',
  'RSGB-80M-AUT',
  'RSGB-AFS-CW',
  'RSGB-AFS-SSB',
  'RSGB-AFS-DATA',
  'RSGB-FT4',
  'RSGB-HQP',
  'WAEDC',
  'SAC-CW',
  'SAC-SSB',
  'RDXC',
  'WAG',
  'JIDX-CW',
  'JIDX-SSB',
  'ARI-DX',
];

const fmtDate = (ms: number) => new Date(ms).toISOString().slice(0, 16).replace('T', ' ');

export function LogWindow() {
  const st = LB.useLog();
  const book = LB.activeBook(st);
  const d = st.draft;
  const radioHz = useStore((s) => LB.tuned(s).hz);
  const radioMode = useStore((s) => LB.tuned(s).mode);
  const contest = LB.isContest(book);
  const rule = LB.dupeRule(book);
  const dupeH = LB.dupesIn(book).hours;
  const refs = useRef<Record<string, HTMLInputElement | HTMLTextAreaElement | null>>({});
  const [booksOpen, setBooksOpen] = useState<{ make?: LB.BookIn } | null>(null);
  // (a file dropped on the window, or null to choose one)
  const [histOpen, setHistOpen] = useState<{ file: File | null } | null>(null);
  const [calOpen, setCalOpen] = useState(false);
  const [uploadsOpen, setUploadsOpen] = useState(false);
  const [actOpen, setActOpen] = useState(false);
  const problems = LB.useLog((s) => LB.uploadProblems(s).map(U.problemText).join(' · '));
  const mismatch = LB.callMismatch(st);
  const [others, setOthers] = useState(false);
  // (on a phone the QSOs are what's shown, the entry when it's asked for or has something in it)
  const phone = !windows.available();
  const [adding, setAdding] = useState(false);
  const [freqText, setFreqText] = useState('');
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [view, setView] = useState(() => P.get('logView'));
  const putView = (v: 'entry' | 'stats') => (P.put('logView', v), setView(v));

  // the clock (the time a QSO is logged at unless typed)
  useEffect(() => {
    const t = setInterval(() => setNowMs(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);
  useEffect(() => setFreqText(d.freqHz ? (d.freqHz / 1e6).toFixed(6) : ''), [d.freqHz]);
  // (looked at again with the clock, each second: the report sent's placeholder)
  const heard = d.editing ? '' : LB.heardRst();
  const qrzOk = Q.ready(Q.useQrz((s) => s.account));

  const fields = LF.ENTRY.filter((f) => contest || !f.contest);
  // (with their references, shown in a row of their own: not among the other fields)
  const shownAll: LF.FieldDef[] = [...fields, ...(contest ? [] : RD.THEIR_REFS.map((r) => ({ adif: r.key, label: r.label, width: 10 })))];
  const call = (d.f.CALL ?? '').trim().toUpperCase();
  const mode = d.mode || radioMode;
  const hz = d.freqHz || (d.editing ? 0 : radioHz);
  const band = hz ? LF.bandOf(hz) : (d.f.BAND ?? '');
  const worked = useMemo(() => LF.workedOf(st.lookup, call), [st.lookup, call]);
  // (activating: the programme's rule, against this activation's QSOs)
  const act = useAct((s) => s.a);
  const actDupe = act.on && !d.editing;
  const dupe = !book ? null : actDupe ? (call ? Act.dupe(worked, book.id, act, band, mode, nowMs, d.f.POTA_REF) : null) : LF.dupeOf(worked, d.editing?.book ?? book.id, band, mode, LB.dupesIn(st.books.find((b) => b.id === d.editing?.book) ?? book, (d.when.trim() && LF.typedTime(d.when, nowMs)) || nowMs), d.editing?.id ?? null);
  const check = useMemo(() => LF.partialBoth(st.lookup.calls, st.scp, call), [st.lookup, st.scp, call]);
  const n1 = useMemo(() => LF.nPlusOneBoth(st.lookup.calls, st.scp, call), [st.lookup, st.scp, call]);
  const bookName = (id: number) => st.books.find((b) => b.id === id)?.name ?? '?';

  // the cursor: the call, or once there is one, the first empty field after it
  const entering = !phone || adding || !!d.editing || !!call;
  focusField = () => {
    if (!entering) return;
    const order = fields.map((f) => f.adif);
    const first = !call ? 'CALL' : contest && !(d.f.SRX_STRING ?? '').trim() ? 'SRX_STRING' : (order.find((k) => k !== 'CALL' && !(d.f[k] ?? '').trim()) ?? 'CALL');
    const el = refs.current[first];
    el?.focus();
    if (el?.tagName === 'INPUT') (el as HTMLInputElement).select();
  };
  useEffect(() => () => void (focusField = null), []);
  /** Back to typing the next QSO. */
  const toLog = () => void setTimeout(() => focusField?.(), 0);
  // (a call put in the entry from elsewhere, a spot or a decode clicked, brings the entry back from the analytics)
  const lastCall = useRef(call);
  // (in a contest: what working it would be, and what it's expected to send, to be taken with ↓ in the exchange)
  const live = CN.useContest();
  CN.useHist((s) => s.h);
  const known = call.length >= 3 && !!live && !d.editing;
  const theirs = d.f.SRX_STRING ?? '';
  const verdict = known && !dupe ? CN.verdictOf(book, call, band, mode, theirs, d.f.GRIDSQUARE ?? '') : null;
  const expects = known && !dupe && !theirs.trim() ? CN.expectedOf(book, call) : null;
  const takeExpected = () => {
    if (!expects) return;
    LB.setField('SRX_STRING', expects.text);
    const el = refs.current.SRX_STRING;
    el?.focus();
  };
  useEffect(() => {
    if (call && call !== lastCall.current && view === 'stats') putView('entry');
    lastCall.current = call;
  }, [call]);

  /** The call typed and left (Space, Tab, Enter, a click away): the report sent from what's heard now (while they're
   * still sending), and from QRZ.com their name, QTH, grid, country and zones, into fields still empty. */
  const callDone = (c: string) => {
    if (!c || d.editing) return;
    const cur = LB.useLog.getState().draft;
    const rst = LF.reportSent(cur.mode || radioMode, LB.heardRst());
    if (rst && !(cur.f.RST_SENT ?? '').trim() && LB.heardRst()) LB.setField('RST_SENT', rst);
    void LB.fillDraft(c);
  };
  const log = async () => {
    if (await LB.logEntry()) {
      if (phone) return setAdding(false);
      setTimeout(() => refs.current.CALL?.focus(), 0);
    }
  };

  // The CW, RTTY or PSK window's memories, sent from here (as a contest logger's F-keys): the one for the entry's mode.
  const pskMsgs = usePskSet();
  const keyerBook = mode === 'CW' ? M.CW_BOOK : mode === 'RTTY' ? M.RTTY_BOOK : /^Q?PSK\d+$/.test(mode) ? bookOf(pskMsgs) : null;
  const keyer = keyerBook ? M.keyerFor(M.ownerOf(keyerBook)) : undefined;
  const [esm, setEsm] = useLogPref('logEsm');
  const [side] = useLogPref('logSide');
  const fkey = (i: number): boolean => {
    if (!keyerBook) {
      LB.useLog.setState({
        status: {
          text: 'F1–F8 send the CW, RTTY or PSK memories: in CW, RTTY or PSK',
          bad: true,
        },
      });
      return false;
    }
    if (!keyer) {
      LB.useLog.setState({
        status: {
          text: `F${i + 1}: open the ${mode} decoder (the Decode menu) to send its memories`,
          bad: true,
        },
      });
      return false;
    }
    const ok = keyer.send(i);
    if (!ok)
      LB.useLog.setState({
        status: {
          text: `F${i + 1} not sent: transmitting isn't possible now, or a macro has nothing to fill it`,
          bad: true,
        },
      });
    return ok;
  };
  const fkeyRef = useRef(fkey);
  fkeyRef.current = fkey;
  // F1–F8 anywhere in the window (the browser's own F-keys, F5's reload among them, not here); Esc stops sending
  // first (only then wipes, on the next).
  const rootRef = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    const w = rootRef.current?.ownerDocument.defaultView;
    if (!w) return;
    const down = (e: KeyboardEvent) => {
      const f = /^F([1-9]|1[0-2])$/.exec(e.key);
      if (f && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        e.stopPropagation();
        const n = Number(f[1]);
        if (n <= 8 && !e.repeat) fkeyRef.current(n - 1);
        return;
      }
      if (e.key === 'Escape' && useStore.getState().tx?.keyed) {
        e.preventDefault();
        e.stopPropagation();
        for (const k of M.anyKeyer()) k.stop();
      }
    };
    w.addEventListener('keydown', down, true);
    return () => w.removeEventListener('keydown', down, true);
  }, []);

  /** The fields Tab goes through, in order, round again: the QSO's (the frequency, mode and time are the radio's and
   * the clock's: a click to change them). */
  const cycle = [...fields.map((f) => f.adif), 'NOTES'];
  const go = (k: string) => {
    const el = refs.current[k];
    el?.focus();
    if (el?.tagName === 'INPUT') (el as HTMLInputElement).select();
  };
  const keys = (e: React.KeyboardEvent, k: string, spaces: boolean) => {
    const area = e.currentTarget.tagName === 'TEXTAREA';
    if (e.key === 'ArrowDown' && k === 'SRX_STRING' && expects) {
      e.preventDefault();
      takeExpected();
    } else if (e.key === 'Tab' && cycle.includes(k)) {
      e.preventDefault();
      if (k === 'CALL') callDone(call);
      const i = cycle.indexOf(k);
      go(cycle[(i + (e.shiftKey ? cycle.length - 1 : 1)) % cycle.length]!);
    } else if (e.key === 'Enter' && (!area || e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      if (k === 'CALL') callDone(call);
      // ESM (Enter Sends Message). Calling CQ: no call, CQ (F1); in the call, the exchange (F2) and on to theirs; in
      // the exchange, TU (F3) and logged. Answering: in the call, ours (F4), again while they've sent no exchange; in
      // the exchange, ours (F5) and logged.
      if (esm && keyer && keyerBook && !d.editing) {
        const say = (step: 'cq' | 'call' | 'exch') => {
          const i = esmSlot(M.load(keyerBook).list, side, step);
          if (i >= 0) return fkey(i);
          LB.useLog.setState({ status: { text: step === 'cq' ? 'Answering: their call first' : `No message sends your ${step === 'call' ? 'call' : 'exchange'}`, bad: true } });
          return false;
        };
        if (k === 'CALL' || (side === 'answer' && contest && !theirs.trim())) {
          if (!call) say('cq');
          else if (say('call')) go(contest ? 'SRX_STRING' : 'RST_RCVD');
          return;
        }
        if (call && say('exch')) void log();
        return;
      }
      void log();
    } else if (e.key === 'Escape' || (e.altKey && e.code === 'KeyW')) {
      e.preventDefault();
      LB.wipe();
      refs.current.CALL?.focus();
    } else if (e.key === ' ' && !spaces && !area) {
      // Space: on to the next field (from the call in a contest, to the exchange received)
      e.preventDefault();
      if (k === 'CALL') callDone(call);
      const order = fields.map((f) => f.adif);
      go(k === 'CALL' && contest ? 'SRX_STRING' : order[(order.indexOf(k) + 1) % order.length]!);
    }
  };

  const ex = book ? LB.settingsOf(book).exch : '';
  const entity = call.length >= 2 ? cty.lookup(call) : null;
  const grid = (d.f.GRIDSQUARE ?? '').trim();
  const path = grid && MH.isLocator(grid) ? MH.fromStation(grid) : null;
  const pathCty = !path && entity ? MH.fromStation(latLonLocator(entity.lat, entity.lon)) : null;
  const where = path ?? pathCty;

  return (
    <div
      className={`logwin ${phone ? (entering ? 'entering' : 'listing') : ''}`}
      ref={rootRef}
      onDragOver={(e) => e.dataTransfer.types.includes('Files') && e.preventDefault()}
      onDrop={(e) => {
        const f = e.dataTransfer.files[0];
        if (!f) return;
        e.preventDefault();
        if (/\.(adi|adif|adx)$/i.test(f.name)) notify('An ADIF file goes in from Logbooks… → Import…');
        else if (!contest) notify('A call history file is for a contest’s logbook: choose or make one first (Contests…)');
        else setHistOpen({ file: f });
      }}
    >
      <header className="log-head">
        <label className="log-book">
          <span className="st-l">Logbook</span>
          <select value={book?.id ?? ''} onChange={(e) => LB.setActive(Number(e.target.value))} aria-label="Logbook">
            {st.books.map((b) => (
              <option key={b.id} value={b.id} disabled={!LB.forSession(b, st.call)}>
                {b.name}
                {` · ${b.station_call || 'any call'}`}
                {b.contest ? ` · ${b.contest}` : ''}
                {LB.forSession(b, st.call) ? '' : ` (not ${st.call})`}
              </option>
            ))}
          </select>
        </label>
        <div className="seg" role="radiogroup" aria-label="Show">
          <button type="button" role="radio" aria-checked={view === 'entry'} className={`btn ${view === 'entry' ? 'on' : ''}`} title="The entry, the checks and the logbook’s QSOs" onClick={() => putView('entry')}>
            Log
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={view === 'stats'}
            className={`btn ${view === 'stats' ? 'on' : ''}`}
            title="This logbook’s analytics: activity, bands and modes, where, signals, stations, awards, contest rates; charts, tables and exports"
            disabled={!book}
            onClick={() => putView('stats')}
          >
            Analytics
          </button>
        </div>
        <button className="btn" onClick={() => setBooksOpen({})}>
          Logbooks…
        </button>
        <button className="btn" onClick={() => setCalOpen(true)} title="The contests on now and this week, and a logbook set up for one">
          Contests…
        </button>
        <button className="btn" disabled={!book} onClick={() => setUploadsOpen(true)} title="Uploading this logbook to QRZ.com, Club Log, eQSL and LoTW, and to your other loggers">
          Uploads…
        </button>
        {contest && (
          <button className="btn" onClick={() => setHistOpen({ file: null })} title="What stations have sent before, so their exchange can be suggested: a call history file (or drop one on this window)">
            Call history…
          </button>
        )}
        {!act.on && (
          <button className="btn" disabled={!book} onClick={() => setActOpen(true)} title="Activating a park, summit or nature area (POTA, SOTA, WWFF): your reference on every QSO, counted towards a valid activation">
            Activate…
          </button>
        )}
        {book && (
          <span className="st-v">
            {book.count} QSO{book.count === 1 ? '' : 's'}
            {book.station_call ? ` as ${book.station_call}` : ''}
            {rule !== 'none' ? ` · dupes ${LF.DUPE_RULES.find((r) => r.id === rule)?.said ?? ''}${dupeH ? `, within ${LF.DUPE_HOURS.find((x) => x.h === dupeH)?.label ?? `${dupeH} h`}` : ''}` : ''}
            {ex ? ` · sending ${ex}` : ''}
          </span>
        )}
        {st.denied && <span className="log-bad">{st.denied}</span>}
        <ScoreChip at="log" />
        {book && book.count > 0 && <Glance idx={st.lookup.idx} book={book.id} now={nowMs} />}
      </header>
      <ActStrip book={book} onChange={() => setActOpen(true)} onDone={toLog} />
      {mismatch && (
        <div className="log-up-alert" role="alert">
          <span>{mismatch}</span>
          <button className="btn" onClick={() => setBooksOpen({})}>
            Logbooks…
          </button>
        </div>
      )}
      {problems && (
        <div className="log-up-alert" role="alert">
          <span>{problems}</span>
          <button className="btn" onClick={() => setUploadsOpen(true)}>
            Uploads…
          </button>
        </div>
      )}

      {st.copiesError && (
        <div className="log-up-alert" role="alert">
          <span>The ADIF copies aren’t being written: {st.copiesError}</span>
          <button className="btn" onClick={() => setBooksOpen({})}>
            Logbooks…
          </button>
        </div>
      )}

      {view === 'stats' && book ? (
        <LogStats key={book.id} book={book} onUploads={() => setUploadsOpen(true)} />
      ) : (
        <>
      {phone && !entering && (
        <button type="button" className="btn primary log-add" disabled={!book} onClick={() => setAdding(true)}>
          + New QSO
        </button>
      )}
      <section className={`log-entry ${d.editing ? 'editing' : ''}`} aria-label="QSO entry">
        {d.editing && (
          <div className="log-editing">
            Editing the QSO with {d.f.CALL} in {bookName(d.editing.book)}: Enter saves, Esc leaves it as it was
          </div>
        )}
        <div className="log-fields">
          {fields.map((f) => (
            <label key={f.adif} className={`log-f log-f-${f.adif.toLowerCase()}`} title={f.title}>
              <span className="st-l">{f.label}</span>
              <input
                ref={(el) => void (refs.current[f.adif] = el)}
                className={f.adif === 'CALL' && dupe ? 'dupe' : ''}
                value={d.f[f.adif] ?? ''}
                size={f.width}
                spellCheck={false}
                autoComplete="off"
                placeholder={f.adif === 'RST_SENT' ? LF.reportSent(mode, heard) : f.adif === 'RST_RCVD' ? LF.defaultRst(mode) : f.adif === 'SRX_STRING' && expects ? `${expects.text}?` : undefined}
                onChange={(e) => LB.setField(f.adif, f.upper ? e.target.value.toUpperCase() : e.target.value)}
                onKeyDown={(e) => keys(e, f.adif, !!f.spaces)}
                onBlur={() => f.adif === 'CALL' && callDone(call)}
              />
            </label>
          ))}
        </div>
        {!contest && (
          <div className="log-fields log-refs">
            {RD.THEIR_REFS.map((r) => (
              <label key={r.key} className="log-f" title={`${r.hint} (${r.key})`}>
                <span className="st-l">{r.label}</span>
                <RefInput
                  field={r.key}
                  value={d.f[r.key] ?? ''}
                  onChange={(v) => LB.setField(r.key, v)}
                  onEnter={() => void log()}
                  onCommit={(got) => {
                    // (as the reference implementation's option: the place's name and locator into QTH and Grid)
                    const x = got[0];
                    if (!x || !P.get('logRefFill')) return;
                    LB.setField('QTH', x.name);
                    if (x.grid) LB.setField('GRIDSQUARE', x.grid);
                  }}
                />
              </label>
            ))}
            <label className="dec-check" title="A park's, summit's or area's name and locator into QTH and Grid as its reference is entered">
              <input type="checkbox" checked={P.get('logRefFill')} onChange={(e) => (P.put('logRefFill', e.target.checked), LB.useLog.setState({}))} />
              Fill QTH and grid
            </label>
          </div>
        )}
        <label className="log-notes">
          <span className="st-l">Notes</span>
          <textarea
            ref={(el) => void (refs.current.NOTES = el)}
            value={d.f.NOTES ?? ''}
            rows={2}
            placeholder="Anything to remember about this QSO (Ctrl+Enter logs)"
            onChange={(e) => LB.setField('NOTES', e.target.value)}
            onKeyDown={(e) => keys(e, 'NOTES', true)}
          />
        </label>
        <div className="log-fields">
          <label className="log-f" title="The frequency, MHz (empty: the transmitting receiver's)">
            <span className="st-l">MHz</span>
            <span className="log-freq">
              <input
                value={freqText}
                size={10}
                placeholder={d.editing ? '' : radioHz ? (radioHz / 1e6).toFixed(6) : 'the radio'}
                inputMode="decimal"
                onChange={(e) => setFreqText(e.target.value.replace(/[^0-9.]/g, ''))}
                onBlur={() => {
                  const v = Number(freqText);
                  LB.setDraft({
                    freqHz: freqText.trim() && Number.isFinite(v) && v > 0 ? Math.round(v * 1e6) : 0,
                  });
                }}
                onKeyDown={(e) => keys(e, 'FREQ', false)}
              />
              {band && <span className="log-band">{band}</span>}
            </span>
          </label>
          <label className="log-f" title="The mode (empty: the radio's, or the decoder's open on it)">
            <span className="st-l">Mode</span>
            <input
              value={d.mode}
              size={7}
              list="log-modes"
              placeholder={radioMode || 'mode'}
              onChange={(e) => LB.setDraft({ mode: e.target.value.toUpperCase() })}
              onKeyDown={(e) => keys(e, 'MODE', false)}
            />
            <datalist id="log-modes">
              {LF.MODES.map((m) => (
                <option key={m} value={m} />
              ))}
            </datalist>
          </label>
          <label className="log-f" title="When (UTC): empty, when it's logged; or 2026-12-11 13:45, or 13:45 today">
            <span className="st-l">UTC</span>
            <input value={d.when} size={17} placeholder={LF.shownTime(nowMs).slice(0, 16)} onChange={(e) => LB.setDraft({ when: e.target.value })} onKeyDown={(e) => keys(e, 'WHEN', true)} />
          </label>
          <button className="btn primary" onClick={() => void log()} title="Enter">
            {d.editing ? 'Save' : 'Log'}
          </button>
          <button className="btn" onClick={() => (LB.wipe(), phone ? setAdding(false) : refs.current.CALL?.focus())} title="Esc, Alt+W">
            {d.editing || phone ? 'Cancel' : 'Wipe'}
          </button>
          {d.editing && <DeleteQso id={d.editing.id} />}
          <button
            className="btn"
            disabled={!qrzOk || !LF.lookupable(d.f.CALL ?? '')}
            onClick={() => void LB.qrzIntoDraft().then((m) => m && notify(m))}
            title={qrzOk ? 'Look the call up: its name, QTH, grid, country and zones into the fields still empty (a QSO logged without them too: Save keeps them)' : 'No lookup account (Radios → Callsign lookup)'}
          >
            Look up
          </button>
          <button className="btn" disabled={!LF.lookupable(d.f.CALL ?? '')} title="Which bands are open to them now, and when the others open" onClick={() => openFor(d.f.CALL ?? '', d.f.GRIDSQUARE)}>
            When?
          </button>
          <button className={`btn ${others ? 'on' : ''}`} onClick={() => setOthers(!others)} title="Every other ADIF field of this QSO">
            Other fields{countOthers(d.f, shownAll)}
          </button>
        </div>
        {others && <OtherFields d={d} shown={shownAll} onEnter={() => void log()} />}
        {keyerBook && (
          <div className="log-fkeys" role="group" aria-label={`${mode} memories`}>
            {M.load(keyerBook)
              .list.slice(0, 8)
              .map((m, i) => (
                <button key={i} className="btn" disabled={!keyer || !m.text.trim()} title={keyer ? m.text : `Open the ${mode} decoder to send`} onClick={() => fkey(i)}>
                  <span className="cwmem-k">F{i + 1}</span> {m.label || `M${i + 1}`}
                </button>
              ))}
            <label
              className="dec-check"
              title={
                side === 'run'
                  ? 'Enter Sends Message: Enter with no call sends CQ (F1); in the call, the exchange (F2) and goes on to theirs; in their exchange, TU (F3) and logs. Memories 1–3 as CQ, exchange, TU'
                  : 'Enter Sends Message: Enter in the call sends yours, and again until their exchange is in; in their exchange, sends yours and logs'
              }
            >
              <input type="checkbox" checked={esm} onChange={(e) => setEsm(e.target.checked)} />
              ESM
            </label>
            {esm && <SideSwitch />}
            {!keyer && <span className="dim">Open the {mode} decoder (Decode menu) to send from here</span>}
          </div>
        )}
        <div className="log-status">
          {expects && (
            <button type="button" className="btn log-expects" title={`${call} is expected to send ${expects.text} (${expects.from}). Into the exchange received: ↓ there does it too. Nothing is logged that you haven’t taken or typed`} onClick={takeExpected}>
              ↓ Use {expects.text} <span className="dim">{expects.from}</span>
            </button>
          )}
          {dupe ? (
            <span className="log-dupe">
              DUPE: {call} on {dupe.band || 'this band'} {dupe.mode} at {fmtDate(dupe.at)}
              {actDupe ? ', on this activation' : ''}
            </span>
          ) : worked.length ? (
            <span className="log-worked">
              {call} worked {worked.length}×, last {fmtDate(worked[0]!.at)} {worked[0]!.band} {worked[0]!.mode} ({bookName(worked[0]!.book)})
            </span>
          ) : call.length >= 3 && !verdict ? (
            <span className="log-new">{call}: new</span>
          ) : null}
          {verdict && <VerdictText v={verdict} />}
          {call.length >= 3 && <LotwMark call={call} />}
          {st.status && <span className={st.status.bad ? 'log-bad' : 'log-ok'}>{st.status.text}</span>}
        </div>
        {st.editingRow && d.editing?.id === st.editingRow.id && <WhyNot row={st.editingRow} onUploads={() => setUploadsOpen(true)} />}
        {entity && (
          <div className="log-info">
            {cty.flag(entity.iso2)} {entity.name} · {entity.continent} · CQ {entity.cq} · ITU {entity.itu}
            {where ? ` · ${where.deg.toFixed(0)}° ${Math.round(where.km).toLocaleString()} km${path ? '' : ' (its country)'}` : ''}
            {` · ${localTime(nowMs, entity.utc)} there`}
          </div>
        )}
      </section>

      <section className="log-recall">
        <div className="log-panel">
          <h3>Check {check.length ? `(${check.length})` : ''}</h3>
          <CallList calls={check} typed={call} lookup={st.lookup} book={book?.id ?? -1} band={band} />
        </div>
        <div className="log-panel">
          <h3>N+1 {n1.length ? `(${n1.length})` : ''}</h3>
          <CallList calls={n1} typed="" lookup={st.lookup} book={book?.id ?? -1} band={band} />
        </div>
        <div className="log-panel log-panel-wide">
          <h3>Worked {call || ''}</h3>
          <BandStrip worked={worked} book={book?.id ?? -1} band={band} />
          <ul className="log-prev">
            {worked.slice(0, 50).map((w) => (
              <li key={w.id} className={w.book === book?.id ? 'here' : ''}>
                {fmtDate(w.at)} {w.band} {w.mode} <span className="dim">{bookName(w.book)}</span>
              </li>
            ))}
          </ul>
        </div>
      </section>

      {book && <QsoList book={book} contest={contest} />}
        </>
      )}
      <LogDone />
      <ScoreHost at="log" />
      {booksOpen && <Books make={booksOpen.make ?? null} onClose={() => setBooksOpen(null)} />}
      {histOpen && book && contest && <HistoryDialog book={book} given={histOpen.file} onClose={() => setHistOpen(null)} />}
      {calOpen && <CalendarDialog onSetUp={(b) => (setCalOpen(false), setBooksOpen({ make: b }))} onClose={() => setCalOpen(false)} />}
      {actOpen && <ActDialog
          book={book}
          onClose={() => {
            setActOpen(false);
            toLog();
          }}
        />}
      {uploadsOpen && book && <UploadsDialog book={book} onClose={() => setUploadsOpen(false)} />}
    </div>
  );
}

/** The rate (the last 10 minutes as an hour's, the last hour's) and the QSOs by band. */
function Glance({ idx, book, now }: { idx: LF.Index; book: number; now: number }) {
  const r = LF.rates(idx, book, Math.floor(now / 10_000) * 10_000);
  const bands = useMemo(() => LF.bandCounts(idx, book), [idx, book]);
  return (
    <span className="log-glance" title="Rate: the last 10 minutes as QSOs an hour, and the last hour's count. Then this logbook's QSOs by band">
      <b>{r.last10 * 6}</b>/h · {r.last60} last hour ·{' '}
      {bands.map(([b, n]) => (
        <span key={b} className="log-glance-b">
          {b} {n}
        </span>
      ))}
    </span>
  );
}

/** A locator of a point (for a bearing to a country's centre). */
function latLonLocator(lat: number, lon: number): string {
  const L = (lon + 180) / 20;
  const A = (lat + 90) / 10;
  const a = 'ABCDEFGHIJKLMNOPQR';
  return `${a[Math.floor(L)] ?? 'A'}${a[Math.floor(A)] ?? 'A'}${Math.floor(((lon + 180) % 20) / 2)}${Math.floor((lat + 90) % 10)}`;
}

function localTime(now: number, utcHours: number): string {
  const d = new Date(now + utcHours * 3_600_000);
  return `${String(d.getUTCHours()).padStart(2, '0')}:${String(d.getUTCMinutes()).padStart(2, '0')}`;
}

function countOthers(f: LF.Fields, shown: LF.FieldDef[]): string {
  const n = Object.keys(f).filter((k) => !shown.some((s) => s.adif === k) && !LF.OWN.includes(k) && (f[k] ?? '') !== '').length;
  return n ? ` (${n})` : '';
}

/** The calls of check partial or N+1: the typed part marked; one worked on this band in this logbook marked; those
 * only in the Super Check Partial list dimmed. */
function CallList({ calls, typed, lookup, book, band }: { calls: { call: string; scp: boolean }[]; typed: string; lookup: LF.Lookup; book: number; band: string }) {
  if (!calls.length) return <div className="dim log-none">—</div>;
  return (
    <ul className="log-calls">
      {calls.map(({ call: c, scp }) => {
        const w = LF.workedOf(lookup, c);
        const here = w.some((x) => x.book === book && x.band === band);
        const i = typed && !typed.includes('?') ? c.indexOf(typed) : -1;
        return (
          <li key={c}>
            <button
              className={scp ? 'scp' : here ? 'dupe' : w.some((x) => x.book === book) ? 'here' : ''}
              title={
                scp
                  ? `${c}: in the Super Check Partial list (active in contests), not in the logs`
                  : `${c}: ${w.length} QSO${w.length === 1 ? '' : 's'}${here ? ' (worked on this band in this logbook)' : ''}`
              }
              onClick={() => LB.setField('CALL', c)}
            >
              {i >= 0 ? (
                <>
                  {c.slice(0, i)}
                  <b>{c.slice(i, i + typed.length)}</b>
                  {c.slice(i + typed.length)}
                </>
              ) : (
                c
              )}
            </button>
          </li>
        );
      })}
    </ul>
  );
}

/** The bands a call was worked on: in this logbook, in another; this band ringed. */
function BandStrip({ worked, book, band }: { worked: LF.Worked[]; book: number; band: string }) {
  return (
    <div className="log-strip" aria-label="Bands worked">
      {LF.STRIP.map((b) => {
        const here = worked.some((w) => w.band === b && w.book === book);
        const any = worked.some((w) => w.band === b);
        return (
          <span
            key={b}
            className={`${here ? 'here' : any ? 'any' : ''} ${b === band ? 'cur' : ''}`}
            title={here ? `Worked on ${b} in this logbook` : any ? `Worked on ${b} in another logbook` : `Not worked on ${b}`}
          >
            {b.replace('m', '')}
          </span>
        );
      })}
    </div>
  );
}

/** Every field of the QSO the entry doesn't show: changed, removed, or one added (any ADIF field by its name). */
function OtherFields({ d, shown, onEnter }: { d: LF.Draft; shown: LF.FieldDef[]; onEnter: () => void }) {
  const [name, setName] = useState('');
  const keys = Object.keys(d.f)
    .filter((k) => !shown.some((s) => s.adif === k) && !LF.OWN.includes(k))
    .sort();
  const add = () => {
    const k = name.trim().toUpperCase().replace(/\s+/g, '_');
    if (!/^[A-Z0-9_]{1,64}$/.test(k)) return;
    LB.setField(k, d.f[k] ?? '');
    setName('');
  };
  return (
    <fieldset className="log-others">
      <legend>Other ADIF fields</legend>
      {keys.map((k) => (
        <label key={k} className="log-f">
          <span className="st-l">{k}</span>
          <input
            value={d.f[k] ?? ''}
            size={Math.min(30, Math.max(6, (d.f[k] ?? '').length + 1))}
            onChange={(e) => LB.setField(k, e.target.value)}
            onKeyDown={(e) => e.key === 'Enter' && (e.preventDefault(), onEnter())}
          />
          <button className="btn" title={`Remove ${k}`} onClick={() => LB.setField(k, '')}>
            ×
          </button>
        </label>
      ))}
      <label className="log-f">
        <input value={name} size={14} placeholder="field name" list="log-adif-names" onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && add()} />
        <datalist id="log-adif-names">
          {ADIF_NAMES.map((n) => (
            <option key={n} value={n} />
          ))}
        </datalist>
        <button className="btn" onClick={add} disabled={!name.trim()}>
          Add
        </button>
      </label>
    </fieldset>
  );
}

function DeleteQso({ id }: { id: number }) {
  return (
    <button className="btn danger" title="Delete this QSO (kept for 30 days: Undo, or Changes… → Recently deleted, brings it back)" onClick={() => void LB.removeQso(id).catch((e: Error) => LB.useLog.setState({ status: { text: e.message, bad: true } }))}>
      Delete
    </button>
  );
}

/** The Super Check Partial list (MASTER.SCP): what's kept, fetched now, one's own instead, or none. */
function Scp({ run, busy }: { run: (f: () => Promise<string>) => Promise<void>; busy: boolean }) {
  const i = LB.useLog((s) => s.scpInfo);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const what =
    !i || !i.count
      ? 'none'
      : `${i.count.toLocaleString()} calls${i.release ? `, release ${i.release}` : ''}, ${i.from === 'file' ? 'your own file' : 'from supercheckpartial.com'}, ${fmtDate(i.at_ms)} UTC`;
  return (
    <div className="picker-section">
      <h3 className="log-scp-h">Super Check Partial</h3>
      <p className="dim">
        The calls active in contests (MASTER.SCP): check partial and N+1 offer them besides your logs' own (dimmed). Fetched from supercheckpartial.com daily, unless you give your own file.
      </p>
      <div className="picker-line">
        <span className="st-v">{what}</span>
        {i?.error && <span className="log-bad">Last fetch: {i.error}</span>}
      </div>
      <div className="picker-line">
        <button className="btn" disabled={busy} onClick={() => void run(async () => `Fetched: ${(await LB.fetchScp()).count.toLocaleString()} calls`)}>
          Fetch now
        </button>
        <button className="btn" disabled={busy} title="A file of your own (one call a line): kept instead of the daily fetch, until Fetch now" onClick={() => fileRef.current?.click()}>
          Use a file…
        </button>
        <button
          className="btn"
          disabled={busy || !i?.count}
          title="No list (none fetched until Fetch now)"
          onClick={() => void run(async () => (await LB.clearScp(), 'No Super Check Partial list now'))}
        >
          None
        </button>
        <input
          ref={fileRef}
          type="file"
          accept=".scp,.SCP,.txt"
          hidden
          onChange={(e) => {
            const f = e.target.files?.[0];
            e.target.value = '';
            if (f) void run(async () => `${f.name}: ${(await LB.uploadScp(f)).count.toLocaleString()} calls, kept (not fetched over)`);
          }}
        />
      </div>
    </div>
  );
}

const EMPTY_BOOK: LB.BookIn = {
  name: '',
  station_call: '',
  operator: '',
  my_grid: '',
  contest: '',
  settings: {},
};

/** The logbooks: which one to log into, made, changed, imported into, exported, deleted (by typing its name). `make`: a
 * new one to make, its form filled. */
function Books({ make, onClose }: { make: LB.BookIn | null; onClose: () => void }) {
  const books = LB.useLog((s) => s.books);
  const active = LB.useLog((s) => LB.activeBook(s));
  const sessionCall = LB.useLog((s) => s.call);
  const [form, setForm] = useState<{ id: number | null; b: LB.BookIn } | null>(make ? { id: null, b: make } : null);
  const [deleting, setDeleting] = useState<LB.Book | null>(null);
  const [cabrillo, setCabrillo] = useState<LB.Book | null>(null);
  const [typed, setTyped] = useState('');
  const [msg, setMsg] = useState<{ text: string; bad: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const importInto = useRef<number | null>(null);

  const run = async (f: () => Promise<string>) => {
    setBusy(true);
    try {
      setMsg({ text: await f(), bad: false });
    } catch (e) {
      setMsg({ text: (e as Error).message, bad: true });
    } finally {
      setBusy(false);
    }
  };
  const save = () =>
    form &&
    void run(async () => {
      if (form.id === null) {
        const id = await LB.createBook(form.b);
        LB.setActive(id);
        setForm(null);
        return `Made ${form.b.name.trim()}: logging into it now`;
      }
      await LB.updateBook(form.id, form.b);
      setForm(null);
      return `Saved ${form.b.name.trim()}`;
    });
  const s = form?.b.settings ?? {};
  const setB = (p: Partial<LB.BookIn>) => form && setForm({ ...form, b: { ...form.b, ...p } });
  const setS = (p: LB.BookSettings) =>
    form &&
    setForm({
      ...form,
      b: { ...form.b, settings: { ...form.b.settings, ...p } },
    });

  return (
    <div
      className="picker-wrap"
      onClick={(e) => e.target === e.currentTarget && onClose()}
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.stopPropagation();
          if (cabrillo) setCabrillo(null);
          else if (deleting) setDeleting(null);
          else if (form) setForm(null);
          else onClose();
        }
      }}
    >
      <section className="picker log-books" role="dialog" aria-label="Logbooks">
        <header>
          <h2>Logbooks</h2>
          <button className="btn" onClick={onClose} aria-label="Close">
            ×
          </button>
        </header>
        <div className="picker-section">
          <table className="log-table log-books-table">
            <thead>
              <tr>
                <th />
                <th>Name</th>
                <th>Call</th>
                <th>Contest</th>
                <th className="num">QSOs</th>
                <th>Last</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {books.map((b) => (
                <tr key={b.id} className={b.id === active?.id ? 'editing' : ''}>
                  <td>
                    <input
                      type="radio"
                      name="logbook"
                      checked={b.id === active?.id}
                      disabled={!LB.forSession(b, sessionCall)}
                      onChange={() => LB.setActive(b.id)}
                      aria-label={`Log into ${b.name}`}
                      title={
                        LB.forSession(b, sessionCall) ? 'Log into this one (this session)' : `${b.station_call}'s logbook: this session is ${sessionCall} (change the session's callsign to log here)`
                      }
                    />
                  </td>
                  <td>{b.name}</td>
                  <td className={b.station_call ? '' : 'dim'}>{b.station_call || 'any'}</td>
                  <td>{b.contest}</td>
                  <td className="num">{b.count}</td>
                  <td>{b.last_ms ? fmtDate(b.last_ms) : ''}</td>
                  <td className="log-books-acts-td">
                    <div className="log-books-acts">
                      <button
                        className="btn"
                        onClick={() => (
                          setDeleting(null),
                          setCabrillo(null),
                          setForm({
                            id: b.id,
                            b: {
                              name: b.name,
                              station_call: b.station_call,
                              operator: b.operator,
                              my_grid: b.my_grid,
                              contest: b.contest,
                              settings: LB.settingsOf(b),
                            },
                          })
                        )}
                      >
                        Edit
                      </button>
                      <a className="btn" href={LB.exportUrl(b.id, 'adi')} download title="Download it as an ADIF file (.adi: what every logger reads)">
                        ADI
                      </a>
                      <a className="btn" href={LB.exportUrl(b.id, 'adx')} download title="Download it as ADX (ADIF's XML)">
                        ADX
                      </a>
                      <button
                        className="btn"
                        disabled={!b.count}
                        title="Download a contest's QSOs as a Cabrillo log, for the contest's sponsor"
                        onClick={() => (setForm(null), setDeleting(null), setCabrillo(b))}
                      >
                        Cabrillo…
                      </button>
                      <button
                        className="btn"
                        disabled={busy}
                        title="Add the QSOs of an ADIF file (.adi or .adx) to it: every field kept; those already in it skipped"
                        onClick={() => {
                          importInto.current = b.id;
                          fileRef.current?.click();
                        }}
                      >
                        Import…
                      </button>
                      <button
                        className="btn danger"
                        disabled={books.length <= 1}
                        title={books.length <= 1 ? 'The last logbook stays: make another first' : 'Delete it, with its QSOs'}
                        onClick={() => (setForm(null), setCabrillo(null), setTyped(''), setDeleting(b))}
                      >
                        Delete…
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <input
            ref={fileRef}
            type="file"
            accept=".adi,.adif,.adx,.xml,.txt"
            hidden
            onChange={(e) => {
              const f = e.target.files?.[0];
              const id = importInto.current;
              e.target.value = '';
              if (!f || id === null) return;
              const name = books.find((b) => b.id === id)?.name ?? '';
              void run(async () => {
                const r = await LB.importFile(id, f);
                const bad = r.invalid.length
                  ? `; ${r.invalid.length} not QSOs (${r.invalid
                      .slice(0, 3)
                      .map(([n, why]) => `record ${n}: ${why}`)
                      .join('; ')}${r.invalid.length > 3 ? '…' : ''})`
                  : '';
                return `${f.name} into ${name}: ${r.records} records, ${r.added} added, ${r.duplicates} already there${bad}`;
              });
            }}
          />
          <div className="picker-line">
            <button className="btn primary" onClick={() => (setDeleting(null), setForm({ id: null, b: { ...EMPTY_BOOK, station_call: sessionCall } }))}>
              New logbook…
            </button>
            {msg && <span className={msg.bad ? 'log-bad' : 'log-ok'}>{msg.text}</span>}
          </div>
        </div>

        <LogCopies />

        <Scp run={run} busy={busy} />

        {form && (
          <div className="picker-section log-book-form">
            <h3>{form.id === null ? 'A new logbook' : `Changing ${books.find((b) => b.id === form.id)?.name ?? ''}`}</h3>
            <div className="log-fields">
              <label className="log-f">
                <span className="st-l">Name</span>
                <input value={form.b.name} size={22} placeholder="CQWW CW 2026" onChange={(e) => setB({ name: e.target.value })} autoFocus />
              </label>
              <label
                className="log-f"
                title="The callsign this logbook is for (STATION_CALLSIGN): a QSO made as another can't be logged into it, so a session must have this callsign to log here. Empty: any callsign"
              >
                <span className="st-l">Station call</span>
                <input value={form.b.station_call} size={12} placeholder="(any)" onChange={(e) => setB({ station_call: e.target.value.toUpperCase() })} />
              </label>
              <label className="log-f" title="The operator, if not the station call (OPERATOR)">
                <span className="st-l">Operator</span>
                <input value={form.b.operator} size={10} onChange={(e) => setB({ operator: e.target.value.toUpperCase() })} />
              </label>
              <label className="log-f" title="Where it's operated from (MY_GRIDSQUARE; empty: the session's)">
                <span className="st-l">My locator</span>
                <input value={form.b.my_grid} size={8} placeholder="(the session's)" onChange={(e) => setB({ my_grid: e.target.value })} />
              </label>
            </div>
            <div className="log-fields">
              <label className="log-f" title="ADIF's CONTEST_ID, put on each QSO. It also says which contest's rules are followed for dupes, the score and the Cabrillo log: pick it from the list if it's there, and start an RSGB contest's with RSGB">
                <span className="st-l">Contest</span>
                <input value={form.b.contest} size={14} list="log-contests" placeholder="(none)" onChange={(e) => setB({ contest: e.target.value.toUpperCase() })} />
                <datalist id="log-contests">
                  {CONTEST_IDS.map((c) => (
                    <option key={c} value={c} />
                  ))}
                </datalist>
              </label>
              <label className="log-f" title="When a call is a dupe. “Each data mode”: once on RTTY, once on PSK (any speed), once on FT8 and so on, as in the RSGB’s datamodes contests">
                <span className="st-l">Dupes</span>
                <select value={LB.dupeRule(form.b)} onChange={(e) => setS({ dupe: e.target.value as LF.DupeRule })}>
                  {LF.DUPE_RULES.map((r) => (
                    <option key={r.id} value={r.id}>
                      {r.label}
                    </option>
                  ))}
                </select>
              </label>
              {LB.dupeRule(form.b) !== 'none' && (
                <label className="log-f" title="How far back a QSO makes a dupe: for a logbook kept for a contest held every month or year, so that last time’s QSOs aren’t dupes of this one’s">
                  <span className="st-l">Dupes within</span>
                  <select value={LB.dupesIn(form.b).hours} onChange={(e) => setS({ dupe_h: Number(e.target.value) })}>
                    {LF.DUPE_HOURS.map((r) => (
                      <option key={r.h} value={r.h}>
                        {r.label}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <label className="log-f" title="The exchange sent, filled into each QSO: # is the serial (001, 002, …), as in “#” for a serial, “14” for a zone, “M9PSY IO75” …">
                <span className="st-l">Exchange sent</span>
                <input value={(s.exch as string) ?? ''} size={12} placeholder="# (serial), 14, …" onChange={(e) => setS({ exch: e.target.value.toUpperCase() })} />
              </label>
            </div>
            <ContestHint b={form.b} use={(exch) => setS({ exch })} />
            <div className="log-fields" title="An activation's logbook: the references this station is at, put on each QSO logged into it">
              {LF.MY_REF_FIELDS.map((r) => {
                const refs = (s.my_refs as Record<string, string> | undefined) ?? {};
                return (
                  <label key={r.key} className="log-f" title={`${r.hint} (${r.key}, put on each QSO)`}>
                    <span className="st-l">{r.label}</span>
                    {RD.PROG_OF[r.key] ? (
                      <RefInput
                        field={r.key}
                        value={refs[r.key] ?? ''}
                        placeholder="(none)"
                        onChange={(v) => {
                          const next = { ...refs, [r.key]: v };
                          if (!v) delete next[r.key];
                          setS({ my_refs: next });
                        }}
                      />
                    ) : (
                      <input
                        value={refs[r.key] ?? ''}
                        size={10}
                        placeholder="(none)"
                        spellCheck={false}
                        onChange={(e) => {
                          const v = e.target.value.toUpperCase();
                          const next = { ...refs, [r.key]: v };
                          if (!v) delete next[r.key];
                          setS({ my_refs: next });
                        }}
                      />
                    )}
                  </label>
                );
              })}
            </div>
            <div className="picker-line">
              <button className="btn primary" disabled={busy || !form.b.name.trim()} onClick={save}>
                {form.id === null ? 'Make it' : 'Save'}
              </button>
              <button className="btn" onClick={() => setForm(null)}>
                Cancel
              </button>
            </div>
          </div>
        )}

        {cabrillo && <CabrilloPanel key={cabrillo.id} book={books.find((x) => x.id === cabrillo.id) ?? cabrillo} books={books} onClose={() => setCabrillo(null)} />}

        {deleting && (
          <div className="picker-section log-delete">
            <h3>Delete {deleting.name}?</h3>
            <p>
              This removes the logbook and its {deleting.count} QSO
              {deleting.count === 1 ? '' : 's'} for good, for every session. Export it first (ADI) to keep a copy.
            </p>
            <div className="picker-line">
              <label className="log-f">
                <span className="st-l">Type its name to delete it</span>
                <input value={typed} size={24} placeholder={deleting.name} onChange={(e) => setTyped(e.target.value)} autoFocus spellCheck={false} autoComplete="off" />
              </label>
              <button
                className="btn danger"
                disabled={busy || typed.trim().toLowerCase() !== deleting.name.toLowerCase()}
                onClick={() =>
                  void run(async () => {
                    const n = await LB.deleteBook(deleting.id, typed);
                    const name = deleting.name;
                    setDeleting(null);
                    setTyped('');
                    return `Deleted ${name} and its ${n} QSOs`;
                  })
                }
              >
                Delete it for good
              </button>
              <button className="btn" onClick={() => setDeleting(null)}>
                Keep it
              </button>
            </div>
          </div>
        )}
      </section>
    </div>
  );
}

/** What a contest's rules here say to send, by the station (a click puts it in), and whether its score is counted. */
export function ContestHint({ b, use }: { b: LB.BookIn; use: (exch: string) => void }) {
  const session = useStation();
  if (!b.contest) return null;
  const r = C.rulesOf(b.contest);
  if (!r)
    return (
      <p className="dim log-hint">
        {b.contest}: its rules aren’t in this program, so its QSOs are counted but its score isn’t.{' '}
        {LF.isRsgb(b.contest)
          ? 'As an RSGB contest (by its name), it starts with each data mode counted for dupes (PSK63 and RTTY each once), and PSK as PS in its Cabrillo log; both can be changed.'
          : 'If it’s one of the RSGB’s, start its name with RSGB: dupes and the Cabrillo log then follow the RSGB’s rules.'}
      </p>
    );
  const call = b.station_call || session.call;
  const s = r.sends(C.meOf(call, b.my_grid || session.locator, '', cty.lookup));
  const now = ((b.settings.exch as string | undefined) ?? '').trim();
  return (
    <p className="dim log-hint">
      {r.name}: scored as you log. {s.hint && `Send ${s.hint}. `}
      {call && s.exch && s.exch !== now && (
        <button type="button" className="btn" onClick={() => use(s.exch)}>
          Use {s.exch}
        </button>
      )}
    </p>
  );
}
