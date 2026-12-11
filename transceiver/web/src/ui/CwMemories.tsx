import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import * as M from '../engine/cwmem';
import * as K from '../engine/keys';
import * as report from '../engine/report';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import { cleanCall, useStation } from '../engine/station';
import { notify, useStore } from '../store';
import { NumberBox, Toggle } from './controls';

/** CW (or RTTY) memories: the other station's call, the report and serial, the message buttons (each with its key:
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
  win,
  call: callIn,
  setCall: setCallIn,
}: {
  active: boolean;
  can: boolean;
  onSend: (text: string) => void;
  onStop: () => void;
  book?: M.Book;
  win?: Window | null;
  /** The call box, held by the caller (a click on a call fills it); else the book's own (M.getCall: the CW
   * decoder's clicked calls fill it). */
  call?: string;
  setCall?: (c: string) => void;
}) {
  const [mem, setMem] = useState<M.CwMemories>(() => M.load(book));
  const station = useStation();
  const shared = useSyncExternalStore(M.subscribeCall, () => M.getCall(book));
  const call = callIn ?? shared;
  const setCall = setCallIn ?? ((c: string) => M.setCall(c, book));
  const [editing, setEditing] = useState(false);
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
  const ctx = { myCall: station.call, myLoc: station.locator, heardRst: heard?.rst ?? '', call, rst: mem.rst, nr: mem.nr, cut: mem.cut, lines: book.lines };

  const send = (i: number) => {
    const m = mem.list[i];
    if (!m || !m.text.trim()) return;
    const e = M.expand(m.text, ctx);
    if (e.missing.length) {
      const what = e.missing.map((x) =>
        x === 'CALL'
          ? 'their call'
          : x === 'MYCALL'
            ? 'your call (Edit…)'
            : x === 'MYLOC'
              ? 'your locator (Edit…)'
              : x === 'AUTORST'
                ? `a report (nothing heard on the transmitting receiver in the last ${report.HOLD_MS / 1000} s)`
                : `{${x}}`,
      );
      notify(`${m.label}: nothing for ${what.join(', ')}`);
      return;
    }
    if (!can || !e.text) return;
    onSend(book.lines ? e.text : e.text + ' ');
    if (e.inc) update({ nr: mem.nr + 1 });
  };
  const sendRef = useRef(send);
  sendRef.current = send;
  const stopRef = useRef(onStop);
  stopRef.current = onStop;
  const listRef = useRef(mem.list);
  listRef.current = mem.list;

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
          <NumberBox className="numin" min={1} max={99999} value={mem.nr} label="Serial number" onChange={(v) => update({ nr: v })} />
        </label>
        <Toggle on={mem.cut} label="Cut" title="Cut numbers: 0 sent as T, 9 as N (5NN), in the report and serial" onChange={(v) => update({ cut: v })} />
        <div className="cwmem-btns" role="group" aria-label={book.lines ? 'RTTY memories' : 'CW memories'}>
          {mem.list.map((m, i) =>
            m.text.trim() ? (
              <button
                key={i}
                className="btn"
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
            <span className="st-v">
              {book.lines ? <>Macros: {'{MYCALL} {MYLOC} {CALL} {RST} {AUTORST} {NR} {INC} {NL}'} (a new line)</> : <>Macros: {'{MYCALL} {MYLOC} {CALL} {RST} {AUTORST} {NR} {INC}'}; prosigns {'<AR> <SK> <BT> <BK>'}</>}
            </span>
          </div>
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
                onChange={(e) => update({ list: mem.list.map((x, j) => (j === i ? { ...x, text: e.target.value.toUpperCase() } : x)) })}
              />
            </div>
          ))}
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
