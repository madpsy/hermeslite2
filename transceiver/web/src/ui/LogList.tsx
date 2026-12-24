// The logbook's QSOs, latest first: searched as typed (a call, or any field: a name, a note), filtered by field, a
// page at a time; a click to edit one, a tick to choose it. Those chosen (a tick, Shift for all between, the box at
// the top for every one that matches) are changed, moved, copied, exported or deleted together. Read again at each
// change (any page's).

import { useEffect, useRef, useState } from 'react';
import * as B from '../engine/logbatch';
import type { Cond } from '../engine/logfilter';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as R from '../engine/recorder';
import { useStore } from '../store';
import { CallFlag } from './CallFlag';
import { LotwMark } from './FtCells';
import { BatchDialog, type BatchKind } from './LogBatch';
import { DuplicatesDialog } from './LogDuplicates';
import { FilterBar } from './LogFilter';
import { HistoryDialog } from './LogHistory';
import { UpMarks } from './Uploads';

const PAGE = 200;

export function QsoList({ book, contest }: { book: LB.Book; contest: boolean }) {
  const [search, setSearch] = useState('');
  const [conds, setConds] = useState<Cond[]>([]);
  const [rows, setRows] = useState<LB.QsoRow[]>([]);
  const [more, setMore] = useState(false);
  const [total, setTotal] = useState<number | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [chosen, setChosen] = useState<B.Chosen>(B.NONE);
  const [dialog, setDialog] = useState<BatchKind | 'duplicates' | 'history' | null>(null);
  const [saving, setSaving] = useState(false);
  const editing = LB.useLog((s) => s.draft.editing?.id ?? null);
  const asked = useRef(0);
  const box = useRef<HTMLElement>(null);
  /** The last one ticked: Shift chooses from it. */
  const anchor = useRef<number | null>(null);

  const load = async (append: boolean) => {
    const n = ++asked.current;
    try {
      const last = append ? rows[rows.length - 1] : undefined;
      const at = last ? LF.fromAdif(last.fields.QSO_DATE ?? '', last.fields.TIME_ON ?? '') : NaN;
      // (read again as far as was shown: the list doesn't jump back to its top)
      const limit = append ? PAGE : Math.min(5000, Math.max(PAGE, shownFor.current === where ? rows.length : 0));
      const r = await LB.qsosWhere(book.id, search, conds, limit, last && Number.isFinite(at) ? { at, id: last.id } : undefined);
      if (n !== asked.current) return;
      shownFor.current = where;
      setRows(append ? [...rows, ...r.qsos] : r.qsos);
      setMore(r.qsos.length === limit);
      if (!append) setTotal(r.total);
      setErr(null);
    } catch (e) {
      if (n === asked.current) setErr((e as Error).message);
    }
  };
  /** What's asked for, and what the rows shown are of. */
  const where = JSON.stringify([book.id, search, conds]);
  const shownFor = useRef('');
  const loadRef = useRef(load);
  loadRef.current = load;
  useEffect(() => {
    // (what's chosen is among what's shown: another list, another choice)
    setChosen(B.NONE);
    anchor.current = null;
    const t = setTimeout(() => void loadRef.current(false), search ? 200 : 0);
    return () => clearTimeout(t);
  }, [where]);
  useEffect(
    () =>
      LB.onChange(() => {
        // (one deleted or moved on another page isn't chosen any more)
        const idx = LB.useLog.getState().lookup.idx;
        const here = new Set(idx.id.filter((_, i) => idx.book[i] === book.id));
        setChosen((c) => (c.all ? c : { all: false, ids: new Set([...c.ids].filter((id) => here.has(id))) }));
        void loadRef.current(false);
      }),
    [book.id],
  );

  const match = total ?? rows.length;
  const n = B.howMany(chosen, match);
  const of = B.selectOf(chosen, book.id, search, conds);
  const narrowed = !!search || conds.length > 0;
  const pick = (id: number, on: boolean, range: boolean) => {
    const ids = range && anchor.current !== null ? B.between(rows, anchor.current, id) : [id];
    setChosen((c) => B.choose(c, ids, on));
    anchor.current = id;
  };
  const clear = () => (setChosen(B.NONE), (anchor.current = null));
  const save = async (format: 'adi' | 'adx') => {
    setSaving(true);
    try {
      const f = await B.exportChosen(of, format);
      const doc = box.current?.ownerDocument ?? document;
      const url = URL.createObjectURL(f.blob);
      const a = doc.createElement('a');
      a.href = url;
      a.download = f.name;
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
      B.say(`Exported ${B.nQsos(n)} to ${f.name}`);
    } catch (e) {
      B.say(`Not exported: ${(e as Error).message}`, null, true);
    } finally {
      setSaving(false);
    }
  };
  /** On a row's box: up and down the list, Shift to take them too, Enter to edit. */
  const keys = (e: React.KeyboardEvent<HTMLInputElement>, i: number) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      LB.edit(rows[i]!);
      return;
    }
    const to = e.key === 'ArrowDown' ? i + 1 : e.key === 'ArrowUp' ? i - 1 : -1;
    if (to < 0 || to >= rows.length) return;
    e.preventDefault();
    if (e.shiftKey) {
      anchor.current ??= rows[i]!.id;
      setChosen((c) => B.choose(c, [rows[i]!.id, rows[to]!.id], true));
      anchor.current = rows[to]!.id;
    }
    box.current?.querySelectorAll<HTMLInputElement>('tbody .log-pick input')[to]?.focus();
  };
  // (the recordings kept, for the ▶ by a QSO that's in one)
  const recVersion = useStore((s) => s.recListVersion);
  const [recs, setRecs] = useState<R.Rec[]>([]);
  useEffect(() => {
    let live = true;
    R.list().then(
      (l) => live && setRecs(l.filter((r) => r.qsos?.length)),
      () => {},
    );
    return () => void (live = false);
  }, [recVersion]);
  const cols = LF.COLUMNS.filter((c) => contest || !c.contest);
  const all = n > 0 && n === match;
  return (
    <section
      className="log-list"
      ref={box}
      onKeyDown={(e) => {
        if (e.key === 'Escape' && n > 0 && !dialog) {
          e.stopPropagation();
          clear();
        }
      }}
    >
      <div className="log-list-head">
        <input className="log-search" type="search" value={search} placeholder="Search this logbook (a call, a name, a note…)" onChange={(e) => setSearch(e.target.value)} aria-label="Search the logbook" />
        <FilterBar book={book} conds={conds} onChange={setConds} />
        <span className="st-v log-found" aria-live="polite">
          {narrowed ? `${total === null ? '…' : total.toLocaleString('en')} of ${B.nQsos(book.count)}` : B.nQsos(book.count)}
        </span>
        {err && <span className="log-bad">{err}</span>}
      </div>
      {/* (one row, its tools or what's done with those chosen: the list below doesn't move) */}
      <div className={`log-tools ${n ? 'on' : ''}`} role="toolbar" aria-label={n ? 'With the QSOs chosen' : 'The logbook'}>
        {n > 0 ? (
          <>
            <b className="log-chosen" aria-live="polite">
              {n.toLocaleString('en')} chosen
            </b>
            <button className="btn" onClick={() => setDialog('set')}>
              Change a field…
            </button>
            <button className="btn" onClick={() => setDialog('move')}>
              Move…
            </button>
            <button className="btn" onClick={() => setDialog('copy')}>
              Copy…
            </button>
            <button className="btn" disabled={saving} title="Save them as an ADIF file (.adi: what every logger reads)" onClick={() => void save('adi')}>
              Export ADI
            </button>
            <button className="btn" disabled={saving} title="Save them as ADX (ADIF's XML)" onClick={() => void save('adx')}>
              Export ADX
            </button>
            <button className="btn danger" onClick={() => setDialog('delete')}>
              Delete…
            </button>
            <button className="btn" title="Esc" onClick={clear}>
              Choose none
            </button>
          </>
        ) : (
          <>
            <button className="btn" disabled={!book.count} title="The same QSO logged or imported twice: found, side by side, merged" onClick={() => setDialog('duplicates')}>
              Duplicates…
            </button>
            <button className="btn" title="What was changed, each with its Undo; the QSOs deleted in the last 30 days, to bring back" onClick={() => setDialog('history')}>
              Changes…
            </button>
            {book.count > 0 && <span className="dim log-tools-hint">Tick QSOs to change, move, export or delete them together</span>}
          </>
        )}
      </div>
      <div className="log-table-wrap">
        <table className="log-table log-qsos">
          <thead>
            <tr>
              <th className="log-pick">
                <input
                  type="checkbox"
                  checked={all}
                  disabled={!rows.length}
                  ref={(el) => void (el && (el.indeterminate = n > 0 && !all))}
                  aria-label={narrowed ? `Choose all ${match} that match` : `Choose all ${match}`}
                  title={all ? 'Choose none' : narrowed ? `Choose all ${match.toLocaleString('en')} that match` : `Choose all ${match.toLocaleString('en')}`}
                  onChange={() => (all ? clear() : setChosen({ all: true, except: new Set() }))}
                />
              </th>
              {cols.map((c) => (
                <th key={c.key} className={c.num ? 'num' : ''}>
                  {c.label}
                </th>
              ))}
              <th title="Uploads: Q QRZ.com, C Club Log, E eQSL, L LoTW, and your other loggers (green sent, grey waiting, red failed, amber changed since sent, amber dashed: look whether it arrived)">Up</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r, i) => {
              const on = B.isChosen(chosen, r.id);
              return (
                <tr
                  key={r.id}
                  className={`${r.id === editing ? 'editing' : ''} ${on ? 'chosen' : ''}`}
                  onMouseDown={(e) => e.shiftKey && e.preventDefault()}
                  onClick={(e) => (e.shiftKey || e.ctrlKey || e.metaKey ? pick(r.id, e.shiftKey || !on, e.shiftKey) : LB.edit(r))}
                  title={r.fields.NOTES ? `Notes: ${r.fields.NOTES}` : 'Click to edit'}
                >
                  <td className="log-pick" onClick={(e) => e.stopPropagation()}>
                    <label>
                      <input
                        type="checkbox"
                        checked={on}
                        aria-label={`Choose ${r.fields.CALL ?? ''}`}
                        title="Choose it (Shift: all from the last one)"
                        onChange={(e) => pick(r.id, e.target.checked, (e.nativeEvent as MouseEvent).shiftKey)}
                        onKeyDown={(e) => keys(e, i)}
                      />
                    </label>
                  </td>
                  {cols.map((c) => (
                    <td key={c.key} className={c.num ? 'num' : ''}>
                      {c.key === 'CALL' && <CallFlag call={r.fields.CALL ?? ''} />}
                      {c.value(r.fields)}
                      {c.key === 'CALL' && <LotwMark call={r.fields.CALL ?? ''} />}
                      {c.key === 'CALL' && recs.length > 0 && <PlayQso recs={recs} call={r.fields.CALL ?? ''} atMs={LF.fromAdif(r.fields.QSO_DATE ?? '', r.fields.TIME_ON ?? '')} />}
                    </td>
                  ))}
                  <td>
                    <UpMarks row={r} />
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {!rows.length && total === 0 && (
          <p className="log-empty dim">
            {narrowed ? (
              <>
                No QSO matches.{' '}
                <button className="btn" onClick={() => (setSearch(''), setConds([]))}>
                  Show all
                </button>
              </>
            ) : (
              'No QSOs yet: log one above, or import an ADIF file (Logbooks… → Import…).'
            )}
          </p>
        )}
        {more && (
          <button className="btn log-more" onClick={() => void load(true)}>
            More
          </button>
        )}
      </div>
      {dialog === 'duplicates' && <DuplicatesDialog book={book} onClose={() => setDialog(null)} />}
      {dialog === 'history' && <HistoryDialog onClose={() => setDialog(null)} />}
      {dialog && dialog !== 'duplicates' && dialog !== 'history' && (
        <BatchDialog kind={dialog} start={of} n={n} book={book} onClose={() => setDialog(null)} onDone={() => (setDialog(null), clear())} />
      )}
    </section>
  );
}

/** Plays a QSO's recording from where the QSO is in it, if one was made. */
export function PlayQso({ recs, call, atMs }: { recs: readonly R.Rec[]; call: string; atMs: number }) {
  const at = R.forQso(recs, { call, atMs });
  if (!at) return null;
  return (
    <button
      type="button"
      className="log-play"
      aria-label={`Play the QSO with ${call}`}
      title={`Play this QSO (recorded, ${R.duration(at.rec.durationMs)})`}
      onClick={(e) => {
        e.stopPropagation();
        useStore.getState().set({ recOpen: true, recPlay: { id: at.rec.id, fromS: at.fromS } });
      }}
    >
      ▶
    </button>
  );
}

/** What was last done to the QSOs logged, with its Undo: over the window's foot until it's closed or the next. */
export function LogDone() {
  const done = LB.useLog((s) => s.done);
  const [undoing, setUndoing] = useState(false);
  useEffect(() => setUndoing(false), [done?.n]);
  // (it goes by itself: Changes… still has its undo. One that failed stays until closed)
  useEffect(() => {
    if (!done || done.bad) return;
    const t = setTimeout(() => LB.useLog.getState().done?.n === done.n && B.unsay(), done.batch === null ? 8000 : 30_000);
    return () => clearTimeout(t);
  }, [done]);
  if (!done) return null;
  const undo = async () => {
    setUndoing(true);
    try {
      await B.undo(done.batch!);
    } catch (e) {
      B.say(`Not undone: ${(e as Error).message}`, null, true);
    }
  };
  return (
    <div className={`log-done ${done.bad ? 'bad' : ''}`} role="status">
      <span>{done.text}</span>
      {done.batch !== null && (
        <button className="btn primary" disabled={undoing} onClick={() => void undo()}>
          {undoing ? 'Undoing…' : 'Undo'}
        </button>
      )}
      <button className="btn" aria-label="Close" onClick={B.unsay}>
        ×
      </button>
    </div>
  );
}
