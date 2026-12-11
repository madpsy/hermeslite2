import { useEffect, useRef, useState } from 'react';
import * as M from '../engine/cwmem';
import { cleanCall, useStation } from '../engine/station';
import { notify, useStore } from '../store';
import { Toggle } from './controls';

/** CW (or RTTY) memories: the other station's call, the report and serial, the message buttons (F1–F8 or Alt+1–8),
 * and an editor for the messages ({MYCALL} is the session's station). Keys are heard in `win` (a pop-out's own). */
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
  /** The call box, held by the caller (a click on a call fills it). */
  call?: string;
  setCall?: (c: string) => void;
}) {
  const [mem, setMem] = useState<M.CwMemories>(() => M.load(book));
  const station = useStation();
  const [ownCall, setOwnCall] = useState('');
  const call = callIn ?? ownCall;
  const setCall = setCallIn ?? setOwnCall;
  const [editing, setEditing] = useState(false);

  const update = (m: Partial<M.CwMemories>) =>
    setMem((cur) => {
      const n = M.clamp({ ...cur, ...m }, book);
      M.save(n, book);
      return n;
    });
  const ctx = { myCall: station.call, call, rst: mem.rst, nr: mem.nr, cut: mem.cut, lines: book.lines };

  const send = (i: number) => {
    const m = mem.list[i];
    if (!m || !m.text.trim()) return;
    const e = M.expand(m.text, ctx);
    if (e.missing.length) {
      const what = e.missing.map((x) => (x === 'CALL' ? 'their call' : x === 'MYCALL' ? 'your call (Edit…)' : `{${x}}`));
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

  // F1–F8 / Alt+1–8 send; Esc stops, anywhere on the page while in CW.
  useEffect(() => {
    if (!active) return;
    const down = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        stopRef.current();
        return;
      }
      const i = M.slotForKey(e);
      if (i < 0) return;
      e.preventDefault();
      if (!e.repeat) sendRef.current(i);
    };
    const w = win ?? window;
    w.addEventListener('keydown', down);
    return () => w.removeEventListener('keydown', down);
  }, [active, win]);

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
        <label className="txn" title="The serial number ({NR}); {INC} in a message moves it on once sent">
          <span className="st-l">Nr</span>
          <input className="numin" type="number" min={1} max={99999} value={mem.nr} aria-label="Serial number" onChange={(e) => update({ nr: Number(e.target.value) })} />
        </label>
        <Toggle on={mem.cut} label="Cut" title="Cut numbers: 0 sent as T, 9 as N (5NN), in the report and serial" onChange={(v) => update({ cut: v })} />
        <div className="cwmem-btns" role="group" aria-label={book.lines ? 'RTTY memories' : 'CW memories'}>
          {mem.list.map((m, i) =>
            m.text.trim() ? (
              <button
                key={i}
                className="btn"
                disabled={!can}
                title={`F${i + 1} or Alt+${i + 1}: ${M.expand(m.text, ctx).text || m.text}`}
                onClick={() => send(i)}
              >
                <span className="cwmem-k">F{i + 1}</span> {m.label || `M${i + 1}`}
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
              My call {station.call || '(not set)'}
            </button>
            <span className="st-v">{book.lines ? <>Macros: {'{MYCALL} {CALL} {RST} {NR} {INC} {NL}'} (a new line)</> : <>Macros: {'{MYCALL} {CALL} {RST} {NR} {INC}'}; prosigns {'<AR> <SK> <BT> <BK>'}</>}</span>
          </div>
          {mem.list.map((m, i) => (
            <div className="cwmem-row" key={i}>
              <span className="cwmem-k">F{i + 1}</span>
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
          </div>
        </fieldset>
      )}
    </div>
  );
}
