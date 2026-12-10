import { useEffect, useRef, useState } from 'react';
import * as M from '../engine/cwmem';
import { cleanCall, cleanLocator, loadStation, saveStation, type Station } from '../engine/station';
import { notify } from '../store';
import { Toggle } from './controls';

/** CW memories: the other station's call, the report and serial, the message buttons (F1–F8 or Alt+1–8), and an
 * editor for the messages and the station's own call. */
export function CwMemories({ active, can, onSend, onStop }: { active: boolean; can: boolean; onSend: (text: string) => void; onStop: () => void }) {
  const [mem, setMem] = useState<M.CwMemories>(M.load);
  const [station, setStation] = useState<Station>(loadStation);
  const [call, setCall] = useState('');
  const [editing, setEditing] = useState(false);

  const update = (m: Partial<M.CwMemories>) =>
    setMem((cur) => {
      const n = M.clamp({ ...cur, ...m });
      M.save(n);
      return n;
    });
  const ctx = { myCall: station.call, call, rst: mem.rst, nr: mem.nr, cut: mem.cut };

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
    onSend(e.text + ' ');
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
    window.addEventListener('keydown', down);
    return () => window.removeEventListener('keydown', down);
  }, [active]);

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
        <div className="cwmem-btns" role="group" aria-label="CW memories">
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
            <label className="txn">
              <span className="st-l">My call</span>
              <input
                className="cwcall"
                value={station.call}
                aria-label="My call"
                spellCheck={false}
                onChange={(e) => {
                  const s = { ...station, call: cleanCall(e.target.value) };
                  setStation(s);
                  saveStation(s);
                }}
              />
            </label>
            <label className="txn" title="Maidenhead locator (for spots and reports)">
              <span className="st-l">Locator</span>
              <input
                className="cwcall"
                defaultValue={station.locator}
                aria-label="Locator"
                spellCheck={false}
                onBlur={(e) => {
                  const l = cleanLocator(e.target.value);
                  e.target.value = l;
                  const s = { ...station, locator: l };
                  setStation(s);
                  saveStation(s);
                }}
              />
            </label>
            <span className="st-v">Macros: {'{MYCALL} {CALL} {RST} {NR} {INC}'}; prosigns {'<AR> <SK> <BT> <BK>'}</span>
          </div>
          {mem.list.map((m, i) => (
            <div className="cwmem-row" key={i}>
              <span className="cwmem-k">F{i + 1}</span>
              <input className="cwmem-label" value={m.label} maxLength={12} aria-label={`Memory ${i + 1} label`} onChange={(e) => update({ list: mem.list.map((x, j) => (j === i ? { ...x, label: e.target.value } : x)) })} />
              <input
                className="cwmem-text"
                value={m.text}
                maxLength={200}
                spellCheck={false}
                aria-label={`Memory ${i + 1} text`}
                onChange={(e) => update({ list: mem.list.map((x, j) => (j === i ? { ...x, text: e.target.value.toUpperCase() } : x)) })}
              />
            </div>
          ))}
          <div className="txrow">
            <button className="btn" onClick={() => update({ list: M.empty().list })}>
              Default messages
            </button>
          </div>
        </fieldset>
      )}
    </div>
  );
}
