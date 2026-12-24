// What was changed in the logbooks, latest first, each with its Undo; and the QSOs deleted in the last 30 days, to
// bring back.

import { useEffect, useRef, useState } from 'react';
import * as B from '../engine/logbatch';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import { LogDialog } from './LogDialog';

const at = (ms: number) => new Date(ms).toISOString().slice(0, 16).replace('T', ' ');

export function HistoryDialog({ onClose }: { onClose: () => void }) {
  const [tab, setTab] = useState<'changes' | 'deleted'>('changes');
  return (
    <LogDialog title="Changes to the logbooks" onClose={onClose} wide>
      <div className="seg" role="tablist" aria-label="Show">
        <button type="button" role="tab" data-first="" aria-selected={tab === 'changes'} className={`btn ${tab === 'changes' ? 'on' : ''}`} onClick={() => setTab('changes')}>
          Changes
        </button>
        <button type="button" role="tab" aria-selected={tab === 'deleted'} className={`btn ${tab === 'deleted' ? 'on' : ''}`} onClick={() => setTab('deleted')}>
          Recently deleted
        </button>
      </div>
      {tab === 'changes' ? <Changes /> : <Deleted />}
    </LogDialog>
  );
}

/** Read now, and at each change of the logbooks. */
function useRead<T>(read: () => Promise<T>, deps: unknown[]): { v: T | null; err: string | null; read: () => Promise<void> } {
  const [v, setV] = useState<T | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const n = useRef(0);
  const go = async () => {
    const me = ++n.current;
    try {
      const x = await read();
      if (me === n.current) (setV(x), setErr(null));
    } catch (e) {
      if (me === n.current) setErr((e as Error).message);
    }
  };
  const goRef = useRef(go);
  goRef.current = go;
  useEffect(() => void goRef.current(), deps);
  useEffect(() => LB.onChange(() => void goRef.current()), []);
  return { v, err, read: () => goRef.current() };
}

function Changes() {
  const { v, err, read } = useRead(B.history, []);
  const books = LB.useLog((s) => s.books);
  const [busy, setBusy] = useState<number | null>(null);
  const [msg, setMsg] = useState<{ id: number; text: string; bad: boolean } | null>(null);
  const undo = async (id: number) => {
    setBusy(id);
    try {
      const r = await B.undo(id);
      setMsg({ id, text: B.undoneText(r), bad: r.refused > 0 });
    } catch (e) {
      setMsg({ id, text: (e as Error).message, bad: true });
    } finally {
      setBusy(null);
      void read();
    }
  };
  if (err) return <p className="log-bad">{err}</p>;
  if (!v) return <p className="dim">Reading…</p>;
  if (!v.length) return <p className="dim">Nothing changed in the last 30 days. Edits, moves, merges and deletes show here, each with its Undo.</p>;
  return (
    <ul className="log-hist">
      {v.map((c) => (
        <li key={c.id}>
          <span className="log-hist-at">{at(c.at_ms)}</span>
          <span className="log-hist-what">
            {c.what} <span className="dim">{books.find((b) => b.id === c.book)?.name ?? ''}</span>
            {msg?.id === c.id && <span className={msg.bad ? 'log-bad' : 'log-ok'}> {msg.text}</span>}
          </span>
          {c.left > 0 ? (
            <button className="btn" disabled={busy !== null} title={c.left < c.n ? `${c.left} of its ${c.n} QSOs are still as it left them` : 'Put back as it was before'} onClick={() => void undo(c.id)}>
              {busy === c.id ? 'Undoing…' : c.left < c.n ? `Undo (${c.left})` : 'Undo'}
            </button>
          ) : (
            <span className="dim">undone</span>
          )}
        </li>
      ))}
    </ul>
  );
}

function Deleted() {
  const [search, setSearch] = useState('');
  const [q, setQ] = useState('');
  const { v, err, read } = useRead(() => B.deleted(q), [q]);
  const books = LB.useLog((s) => s.books);
  const active = LB.useLog((s) => LB.activeBook(s)?.id ?? null);
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  const [into, setInto] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ text: string; bad: boolean } | null>(null);
  useEffect(() => {
    const t = setTimeout(() => setQ(search), 200);
    return () => clearTimeout(t);
  }, [search]);
  const rows = v?.qsos ?? [];
  const on = rows.filter((r) => picked.has(r.id));
  // (its logbook deleted since: another to put it in)
  const homeless = on.some((r) => !r.book_there);
  const target = homeless ? (into ?? active) : null;
  const flip = (ids: number[], yes: boolean) => {
    const s = new Set(picked);
    for (const id of ids) yes ? s.add(id) : s.delete(id);
    setPicked(s);
  };
  const restore = async (ids: number[], to: number | null) => {
    setBusy(true);
    try {
      const r = await B.restore(ids, to);
      setMsg({ text: B.undoneText(r, 'Restored'), bad: r.refused > 0 });
      setPicked(new Set());
    } catch (e) {
      setMsg({ text: (e as Error).message, bad: true });
    } finally {
      setBusy(false);
      void read();
    }
  };
  const days = (r: B.Trashed) => Math.max(0, Math.ceil((r.deleted_ms + (v?.kept_ms ?? 0) - Date.now()) / 86_400_000));
  return (
    <div className="log-trash">
      <div className="picker-line">
        <input className="log-search" type="search" value={search} placeholder="Find a deleted QSO (a call…)" aria-label="Find a deleted QSO" onChange={(e) => setSearch(e.target.value)} />
        <button className="btn primary" disabled={!on.length || busy} onClick={() => void restore(on.map((r) => r.id), target)}>
          {on.length ? `Restore ${B.nQsos(on.length)}` : 'Restore'}
        </button>
      </div>
      {homeless && (
        <label className="picker-line">
          <span className="st-l">Their logbook is gone: into</span>
          <select value={target ?? ''} onChange={(e) => setInto(Number(e.target.value))}>
            {books.map((b) => (
              <option key={b.id} value={b.id}>
                {b.name}
              </option>
            ))}
          </select>
        </label>
      )}
      {msg && <p className={msg.bad ? 'log-bad' : 'log-ok'}>{msg.text}</p>}
      {err && <p className="log-bad">{err}</p>}
      {v && !rows.length ? (
        <p className="dim">{q ? 'No deleted QSO has that in it.' : 'Nothing deleted in the last 30 days.'}</p>
      ) : (
        <div className="log-table-wrap">
          <table className="log-table log-trash-table">
            <thead>
              <tr>
                <th className="log-pick">
                  <input type="checkbox" aria-label="Choose all of these" checked={rows.length > 0 && on.length === rows.length} onChange={(e) => flip(rows.map((r) => r.id), e.target.checked)} />
                </th>
                <th>UTC</th>
                <th>Call</th>
                <th>Band</th>
                <th>Mode</th>
                <th>Logbook</th>
                <th>Kept for</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.id} className={picked.has(r.id) ? 'chosen' : ''} onClick={() => flip([r.id], !picked.has(r.id))}>
                  <td className="log-pick" onClick={(e) => e.stopPropagation()}>
                    <input type="checkbox" aria-label={`Choose ${r.fields.CALL ?? ''}`} checked={picked.has(r.id)} onChange={(e) => flip([r.id], e.target.checked)} />
                  </td>
                  <td>{at(LF.fromAdif(r.fields.QSO_DATE ?? '', r.fields.TIME_ON ?? '') || 0)}</td>
                  <td>{r.fields.CALL}</td>
                  <td>{r.fields.BAND}</td>
                  <td>{LF.modeOf(r.fields)}</td>
                  <td>
                    {r.book_name}
                    {!r.book_there && <span className="dim"> (gone)</span>}
                  </td>
                  <td>
                    {days(r)} day{days(r) === 1 ? '' : 's'}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {v && v.total > rows.length && <p className="dim">The latest {rows.length} of {v.total.toLocaleString('en')}: type a call to find others.</p>}
        </div>
      )}
    </div>
  );
}
