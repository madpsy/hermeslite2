import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { openLookup } from './Qrz';
import * as LB from '../engine/logbook';
import * as P from '../engine/prefs';
import * as LF from '../engine/logfields';
import * as M from '../engine/cwmem';
import { receivedBy, setReceived, useReceived } from '../engine/autofill';
import * as K from '../engine/keys';
import * as report from '../engine/report';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import { cleanCall, useStation } from '../engine/station';
import { notify, useStore } from '../store';
import { NumberBox, Toggle } from './controls';
import { openFor } from './openctl';

/** CW (or RTTY, or PSK) memories: the other station's call, the report and serial, the message buttons (each with its key:
 * 1–8 to start with, any key can be set),
 * and an editor for the messages ({MYCALL} and {MYLOC} are the session's station). Keys are heard in `win` (a pop-out's
 * own); where two are shown in one window (the Transmit panel's, the CW window's), a key sends once. They show the same
 * memories: an edit or a serial moving on in one is in the other at once. */
export function CwMemories({
  active,
  can,
  onSend,
  onStop,
  book = M.CW_BOOK,
  logAs = book.mode,
  win,
  call: callIn,
  setCall: setCallIn,
  cue,
}: {
  active: boolean;
  can: boolean;
  onSend: (text: string) => void;
  onStop: () => void;
  book?: M.Book;
  /** The mode a QSO is logged as (PSK's: which of them). */
  logAs?: string;
  win?: Window | null;
  /** The call box, held by the caller (a click on a call fills it); else the book's own (M.getCall: the CW
   * decoder's clicked calls fill it). */
  call?: string;
  setCall?: (c: string) => void;
  /** The memory the turn lamp marks (CwTurn.tsx): for now, or perhaps. */
  cue?: { i: number; how: 'now' | 'maybe' } | null;
}) {
  const [mem, setMem] = useState<M.CwMemories>(() => M.load(book));
  const station = useStation();
  const shared = useSyncExternalStore(M.subscribeCall, () => M.getCall(book));
  const call = callIn ?? shared;
  const setCall = setCallIn ?? ((c: string) => M.setCall(c, book));
  const [editing, setEditing] = useState(false);
  // Logging here (the Log button logs, no log window): the report and exchange received
  const [direct, setDirect] = useState(() => P.get('keyerLogDirect'));
  const rcv = useReceived((s) => receivedBy(s, M.ownerOf(book)).RST_RCVD);
  const srx = useReceived((s) => receivedBy(s, M.ownerOf(book)).SRX_STRING);
  const setRcv = (v: string) => setReceived(M.ownerOf(book), { RST_RCVD: v });
  const setSrx = (v: string) => setReceived(M.ownerOf(book), { SRX_STRING: v });
  const contestBook = LB.useLog((s) => LB.isContest(LB.activeBook(s)));
  const bookName = LB.useLog((s) => LB.activeBook(s)?.name ?? 'the logbook');
  /** The memory whose key is being set (waiting for a press), or null. */
  const [rec, setRec] = useState<number | null>(null);
  // (another showing the same book saved: this one follows)
  useEffect(() => M.subscribe((key, m) => key === book.key && setMem(m)), [book.key]);

  const update = (m: Partial<M.CwMemories>) =>
    setMem((cur) => {
      const n = M.clamp({ ...cur, ...m }, book);
      M.save(n, book);
      return n;
    });
  // The report from what the transmitting receiver heard ({AUTORST}): looked at again each second, for the chip.
  const [, tick] = useState(0);
  useEffect(() => {
    const t = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(t);
  }, []);
  const heard = heardNow();
  // (a logbook with its own call and locator: the messages go out as it)
  const bookCall = LB.useLog((s) => LB.activeBook(s)?.station_call ?? '');
  const bookGrid = LB.useLog((s) => LB.activeBook(s)?.my_grid ?? '');
  const me = { call: station.call || bookCall, locator: bookGrid || station.locator };
  // (a contest logbook sending a serial: its next one is {NR}, moved on as QSOs are logged, on any page)
  const bookSerial = LB.useLog((s) => {
    const b = LB.activeBook(s);
    return b && (LB.settingsOf(b).exch ?? '').includes('#') ? LF.nextSerial(s.lookup.idx, b.id) : 0;
  });
  const bookExch = LB.useLog((s) => LB.settingsOf(LB.activeBook(s)).exch ?? '');
  /** The other operator's name, as the log entry has it (typed, or looked up). */
  const name = LB.useLog((s) => (call && (s.draft.f.CALL ?? '').trim().toUpperCase() === call ? (s.draft.f.NAME ?? '').trim().split(/\s+/)[0]! : ''));
  /** The serial last sent ({NR} or {EXCH} in a message): the one a QSO is logged with, though {INC} has moved it on since. */
  const sentNr = useRef<number | null>(null);
  const nr = bookSerial || mem.nr;
  const ctx = { myCall: me.call, myLoc: me.locator, heardRst: heard?.rst ?? '', call, rst: mem.rst, nr, exch: bookExch, cut: mem.cut, lines: book.lines, name, about: mem.about };

  const send = (i: number): boolean => {
    const m = mem.list[i];
    if (!m || !m.text.trim()) return false;
    const e = M.expand(m.text, ctx);
    if (e.missing.length) {
      const names: Record<string, string> = {
        CALL: 'their call',
        MYCALL: 'your call (Edit…)',
        MYLOC: 'your locator (Edit…)',
        MYNAME: 'your name (Edit…)',
        MYQTH: 'your QTH (Edit…)',
        MYRIG: 'your station (Edit…)',
        AUTORST: `a report (nothing heard on the transmitting receiver in the last ${report.HOLD_MS / 1000} s)`,
      };
      const what = e.missing.map((x) => names[x] ?? `{${x}}`);
      notify(`${m.label}: nothing for ${what.join(', ')}`);
      return false;
    }
    if (!can || !e.text) return false;
    onSend(book.lines ? e.text : e.text + ' ');
    if (M.usesSerial(m.text, bookExch)) sentNr.current = nr;
    // (a logbook's serial moves on as QSOs are logged)
    if (e.inc && !bookSerial) update({ nr: mem.nr + 1 });
    return true;
  };
  /** Logged here, straight into the logbook: then the call and what was received cleared for the next. */
  const logHere = async () => {
    if (!call) return;
    const ok = await LB.logFromKeyer({ call, mode: logAs, rstSent: mem.rst, rstRcvd: rcv, srx, serial: sentNr.current });
    if (ok) {
      setCall('');
      setRcv('');
      setSrx('');
      sentNr.current = null;
    }
  };

  const sendRef = useRef(send);
  sendRef.current = send;
  const stopRef = useRef(onStop);
  stopRef.current = onStop;
  const listRef = useRef(mem.list);
  listRef.current = mem.list;
  // offered to the log window: F1–F8 send these memories, Esc stops
  useEffect(() => M.offerKeyer(M.ownerOf(book), { send: (i) => sendRef.current(i), stop: () => stopRef.current() }), [book]);

  // A memory's key sends it, Esc stops, anywhere on the page while in CW (before the page's own shortcuts: a digit
  // here is a memory's, not a receiver's). Not while a dialog is open or a key is being set; a key that types is left
  // to a text field being typed in.
  useEffect(() => {
    if (!active) return;
    const down = (e: KeyboardEvent) => {
      const doc = (e.target as Node | null)?.ownerDocument ?? document;
      if (M.recording.on || doc.querySelector('.picker-wrap')) return;
      if (e.key === 'Escape') {
        if (M.claim(e)) stopRef.current();
        return;
      }
      const i = M.slotForKey(listRef.current, K.chord(e), K.typingIn(e.target));
      if (i < 0) return;
      e.preventDefault();
      if (!e.repeat && M.claim(e)) sendRef.current(i);
    };
    const w = win ?? window;
    w.addEventListener('keydown', down, true);
    return () => w.removeEventListener('keydown', down, true);
  }, [active, win]);

  // Setting a key: the next press is it (Esc cancels, Backspace or Delete leaves the memory without one).
  useEffect(() => {
    if (rec === null) return;
    M.recording.on = true;
    const w = win ?? window;
    const down = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === 'Escape') return setRec(null);
      if (e.key === 'Backspace' || e.key === 'Delete') {
        update({ list: M.setKey(mem.list, rec, '').list });
        return setRec(null);
      }
      const c = K.chord(e);
      if (!c) return;
      if (K.RESERVED.includes(c)) return notify(`${K.label(c)} is kept for the app (Space is the PTT)`);
      const { list, took } = M.setKey(mem.list, rec, c);
      update({ list });
      const also = K.actionFor(useStore.getState().keymap, c);
      if (took >= 0) notify(`${K.label(c)} moved from “${mem.list[took]!.label || `M${took + 1}`}” (now without a key)`);
      else if (also) notify(`${K.label(c)} is also “${K.ACTIONS.find((a) => a.id === also)!.label}”: in CW it sends this memory`);
      setRec(null);
    };
    w.addEventListener('keydown', down, true);
    return () => {
      M.recording.on = false;
      w.removeEventListener('keydown', down, true);
    };
  }, [rec, win, mem.list]);

  return (
    <div className="cwmem">
      <div className="txrow">
        <input
          className="cwcall"
          value={call}
          placeholder="Their call"
          aria-label="Their call"
          spellCheck={false}
          autoCapitalize="characters"
          onChange={(e) => setCall(cleanCall(e.target.value))}
        />
        <button className="btn" disabled={!call} title={call ? `Look up ${call}` : 'Look up their call'} onClick={() => openLookup(call)}>
          Look up
        </button>
        <button className="btn" disabled={!call} title={call ? `Which bands are open to ${call}, and when` : 'Which bands are open to them, and when'} onClick={() => openFor(call)}>
          When?
        </button>
        {direct && (
          <>
            <input
              className="numin"
              value={rcv}
              placeholder="599"
              aria-label="Report received"
              title="The report received (empty: 599)"
              onChange={(e) => setRcv(M.cleanRst(e.target.value))}
              onKeyDown={(e) => e.key === 'Enter' && (e.preventDefault(), void logHere())}
            />
            {contestBook && (
              <input
                className="cwmem-exch"
                value={srx}
                placeholder="their exch"
                aria-label="Exchange received"
                spellCheck={false}
                onChange={(e) => setSrx(e.target.value.toUpperCase())}
                onKeyDown={(e) => e.key === 'Enter' && (e.preventDefault(), void logHere())}
              />
            )}
          </>
        )}
        <button
          className="btn"
          disabled={!call}
          title={
            !call
              ? 'Log the QSO (their call first)'
              : direct
                ? `Log ${call} into ${bookName} now (the reports, the exchange, ${logAs}, the frequency, the time)`
                : `Log ${call}: into the log window's entry (the report and serial sent, ${logAs}, the frequency), to finish there and log with Enter`
          }
          onClick={() => (direct ? void logHere() : LB.fromKeyer({ call, mode: logAs, rstSent: mem.rst, serial: sentNr.current }))}
        >
          Log
        </button>
        <input className="numin" value={mem.rst} aria-label="Report sent" title="The report ({RST})" onChange={(e) => update({ rst: M.cleanRst(e.target.value) })} />
        <button
          className="btn cwmem-heard"
          disabled={!heard}
          title={
            heard
              ? `Heard ${heard.rst} ({AUTORST}): the strongest on the transmitting receiver in the last ${report.HOLD_MS / 1000} s, S from ${heard.dbm.toFixed(0)} dBm, R from ${Number.isFinite(heard.snr) ? `an SNR of ${heard.snr.toFixed(0)} dB` : 'no SNR (5)'}. Click: into the report box`
              : `{AUTORST}: the report worked out from what the transmitting receiver hears (nothing in the last ${report.HOLD_MS / 1000} s)`
          }
          onClick={() => heard && update({ rst: heard.rst })}
        >
          Heard {heard ? (mem.cut ? heard.rst.replace(/0/g, 'T').replace(/9/g, 'N') : heard.rst) : '—'}
        </button>
        <label className="txn" title="The serial number ({NR}); {INC} in a message moves it on once sent">
          <span className="st-l">Nr</span>
          {bookSerial ? (
            <span className="st-v" title="The logbook's next serial: it moves on as QSOs are logged into it (on any page)">
              {String(bookSerial).padStart(3, '0')}
            </span>
          ) : (
            <NumberBox className="numin" min={1} max={99999} value={mem.nr} label="Serial number" onChange={(v) => update({ nr: v })} />
          )}
        </label>
        {!book.chat && <Toggle on={mem.cut} label="Cut" title="Cut numbers: 0 sent as T, 9 as N (5NN), in the report and serial" onChange={(v) => update({ cut: v })} />}
        <div className="cwmem-btns" role="group" aria-label={`${book.mode} memories`}>
          {mem.list.map((m, i) =>
            m.text.trim() ? (
              <button
                key={i}
                className={`btn ${cue?.i === i ? `cwcue-${cue.how}` : ''}`}
                disabled={!can}
                title={`${m.key ? `${K.label(m.key)}: ` : ''}${M.expand(m.text, ctx).text || m.text}`}
                onClick={() => send(i)}
              >
                {m.key && <span className="cwmem-k">{K.label(m.key)}</span>} {m.label || `M${i + 1}`}
              </button>
            ) : null,
          )}
        </div>
        <button className={`btn ${editing ? 'on' : ''}`} aria-expanded={editing} onClick={() => setEditing(!editing)}>
          Edit…
        </button>
      </div>
      {editing && (
        <fieldset className="cwmem-edit">
          <legend>Messages</legend>
          <div className="txrow">
            <button className="btn" title="The session's station (in the top bar): click to change" onClick={() => useStore.getState().set({ stationOpen: true })}>
              My call {station.call || '(not set)'}, locator {station.locator || '(not set)'}
            </button>
            <span className="st-v" title="{EXCH}: the exchange sent, as the logbook has it (Logbooks…, Edit): its serial, a zone, a state. {NR}: the serial alone. {INC}: the serial moves on once sent">
              {book.chat ? <>Macros: {'{MYCALL} {MYLOC} {MYNAME} {MYQTH} {MYRIG} {CALL} {NAME} {RST} {AUTORST} {NR} {EXCH} {INC} {NL}'} (a new line)</> : book.lines ? <>Macros: {'{MYCALL} {MYLOC} {CALL} {RST} {AUTORST} {EXCH} {NR} {INC} {NL}'} (a new line)</> : <>Macros: {'{MYCALL} {MYLOC} {CALL} {RST} {AUTORST} {EXCH} {NR} {INC}'}; prosigns {'<AR> <SK> <BT> <BK>'}</>}
            </span>
          </div>
          {mem.about && (
            <div className="txrow cwmem-about">
              {(
                [
                  ['name', 'My name', 'Ann'],
                  ['qth', 'My QTH', 'Leeds'],
                  ['rig', 'My station', 'HL2, 5 W to a dipole'],
                ] as const
              ).map(([k, label, eg]) => (
                <label key={k} className="txn">
                  <span className="st-l">{label}</span>
                  <input className={`cwmem-${k}`} value={mem.about![k]} placeholder={`e.g. ${eg}`} spellCheck={false} onChange={(e) => update({ about: { ...mem.about!, [k]: e.target.value } })} />
                </label>
              ))}
            </div>
          )}
          {mem.list.map((m, i) => (
            <div className="cwmem-row" key={i}>
              <button
                className={`btn cwmem-keyset ${rec === i ? 'on' : ''}`}
                title={rec === i ? 'Press a key for it (Esc: cancel; Backspace: none)' : 'Its key: click to set another'}
                aria-label={`Memory ${i + 1} key`}
                onClick={() => setRec(rec === i ? null : i)}
              >
                {rec === i ? 'Press…' : m.key ? K.label(m.key) : '—'}
              </button>
              <input className="cwmem-label" value={m.label} maxLength={12} aria-label={`Memory ${i + 1} label`} onChange={(e) => update({ list: mem.list.map((x, j) => (j === i ? { ...x, label: e.target.value } : x)) })} />
              <input
                className="cwmem-text"
                value={m.text}
                maxLength={book.lines ? 400 : 200}
                spellCheck={false}
                aria-label={`Memory ${i + 1} text`}
                onChange={(e) => update({ list: mem.list.map((x, j) => (j === i ? { ...x, text: book.chat ? e.target.value : e.target.value.toUpperCase() } : x)) })}
              />
            </div>
          ))}
          <div className="txrow">
            <label className="dec-check" title="On: the Log button logs straight into the logbook (with the report and exchange received, in boxes beside it), no log window. Off: it fills the log window's entry, to finish there">
              <input
                type="checkbox"
                checked={direct}
                onChange={(e) => {
                  P.put('keyerLogDirect', e.target.checked);
                  setDirect(e.target.checked);
                }}
              />
              Log here (no log window)
            </label>
          </div>
          <div className="txrow">
            <button className="btn" onClick={() => update({ list: M.empty(book).list })}>
              Default messages
            </button>
            <span className="st-v">A memory's key sends it from anywhere on the page; a key that types (a digit, a letter) not while typing in a box.</span>
          </div>
        </fieldset>
      )}
    </div>
  );
}

/** The report from what the transmitting receiver heard lately, or null. */
function heardNow(): report.Heard | null {
  const st = useStore.getState();
  const id = V.txReceiver(Object.keys(st.receivers).map(Number), st.selectedRx, st.txRx);
  return id === null ? null : report.heardReport(id, vfo.rxHz(st.receivers[id]?.params));
}
