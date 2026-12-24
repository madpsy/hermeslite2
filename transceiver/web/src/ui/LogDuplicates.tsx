// The logbook's duplicates: the same call, band and mode within a few minutes, side by side, the one to keep
// suggested (a click for another). Merged into it: its empty fields filled from the others, every confirmation and
// what the services have kept; or the others only deleted.

import { useEffect, useMemo, useRef, useState } from 'react';
import * as B from '../engine/logbatch';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as P from '../engine/prefs';
import { Preview, useTried } from './LogBatch';
import { LogDialog } from './LogDialog';
import { UpMarks } from './Uploads';

const MINUTES = [1, 2, 5, 10, 30, 60];
const keyOf = (g: B.Duplicates) => g.qsos.map((q) => q.id).sort((a, b) => a - b).join(',');

export function DuplicatesDialog({ book, onClose }: { book: LB.Book; onClose: () => void }) {
  const [minutes, setMinutes] = useState(() => P.get('logDupeMin'));
  const [got, setGot] = useState<{ groups: B.Duplicates[]; total: number } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  /** Picked by hand: the one to keep, and whether a set is ticked. (Exact copies are, unless unticked.) */
  const [keep, setKeep] = useState<Record<string, number>>({});
  const [tick, setTick] = useState<Record<string, boolean>>({});
  const [how, setHow] = useState<'merge' | 'delete'>('merge');
  const [doing, setDoing] = useState(false);
  const asked = useRef(0);
  const read = async () => {
    const n = ++asked.current;
    try {
      const r = await B.duplicates(book.id, minutes);
      if (n === asked.current) (setGot(r), setErr(null));
    } catch (e) {
      if (n === asked.current) setErr((e as Error).message);
    }
  };
  const readRef = useRef(read);
  readRef.current = read;
  useEffect(() => void readRef.current(), [minutes, book.id]);
  useEffect(() => LB.onChange(() => void readRef.current()), []);
  const groups = got?.groups ?? [];
  const isOn = (g: B.Duplicates) => tick[keyOf(g)] ?? g.exact;
  const kept = (g: B.Duplicates) => keep[keyOf(g)] ?? g.keep;
  const on = useMemo(() => groups.filter(isOn), [groups, tick]);
  const chosen = on.map((g) => ({ qsos: g.qsos, keep: kept(g) }));
  const merged = B.mergeGroups(chosen);
  const act: B.Action | null = !on.length ? null : how === 'merge' ? { kind: 'merge', groups: merged } : { kind: 'delete' };
  const of: B.Select = { ids: how === 'merge' ? [] : merged.flatMap((g) => g.slice(1)) };
  const tried = useTried(of, act);
  const go = async () => {
    if (!act || !tried.out) return;
    setDoing(true);
    try {
      await B.doIt(of, act, tried.out);
      setTick({});
      setKeep({});
      await readRef.current();
    } catch (e) {
      setErr((e as Error).message);
      tried.again();
    } finally {
      setDoing(false);
    }
  };
  const exact = groups.filter((g) => g.exact).length;
  return (
    <LogDialog
      title={`Duplicates in ${book.name}`}
      onClose={onClose}
      wide
      foot={
        groups.length > 0 && (
          <div className="log-dups-foot">
            <Preview act={act} out={tried.out} err={tried.err} busy={tried.busy} empty="Tick the sets that are one QSO logged twice." />
            <span className="log-dups-go">
              <span className="seg" role="radiogroup" aria-label="How">
                <button type="button" role="radio" aria-checked={how === 'merge'} className={`btn ${how === 'merge' ? 'on' : ''}`} title="The one kept gets what only the others have (a name, a confirmation, what's been uploaded)" onClick={() => setHow('merge')}>
                  Merge
                </button>
                <button type="button" role="radio" aria-checked={how === 'delete'} className={`btn ${how === 'delete' ? 'on' : ''}`} title="The one kept stays as it is; the others go" onClick={() => setHow('delete')}>
                  Delete the others
                </button>
              </span>
              <button className={`btn ${how === 'merge' ? 'primary' : 'danger'}`} disabled={!act || !tried.out || tried.busy || doing || tried.out.refused > 0} onClick={() => void go()}>
                {doing ? 'Doing it…' : !act ? (how === 'merge' ? 'Merge' : 'Delete') : B.verb(act, how === 'delete' ? of.ids.length : 0)}
              </button>
            </span>
          </div>
        )
      }
    >
      <div className="log-dups-top">
        <label className="log-dups-min">
          Same call, band and mode within{' '}
          <select
            data-first=""
            value={minutes}
            onChange={(e) => {
              const m = Number(e.target.value);
              P.put('logDupeMin', m);
              setMinutes(m);
            }}
          >
            {MINUTES.map((m) => (
              <option key={m} value={m}>
                {m} minute{m === 1 ? '' : 's'}
              </option>
            ))}
          </select>
        </label>
        {got && groups.length > 0 && (
          <span className="dim">
            {got.total.toLocaleString('en')} set{got.total === 1 ? '' : 's'}
            {got.total > groups.length ? ` (the first ${groups.length} shown)` : ''}
            {exact ? `; ${exact} exact cop${exact === 1 ? 'y' : 'ies'}, ticked` : ''}
          </span>
        )}
        {groups.length > 1 && (
          <button className="btn" onClick={() => setTick(Object.fromEntries(groups.map((g) => [keyOf(g), !on.length || on.length < groups.length])))}>
            {on.length === groups.length ? 'Tick none' : 'Tick all'}
          </button>
        )}
      </div>
      {err && <p className="log-bad">{err}</p>}
      {!got && !err && <p className="dim">Looking…</p>}
      {got && !groups.length && <p className="log-ok">No duplicates: no two QSOs with one call, band and mode within {minutes} minute{minutes === 1 ? '' : 's'}.</p>}
      {groups.map((g) => (
        <Set key={keyOf(g)} g={g} on={isOn(g)} keep={kept(g)} onTick={(v) => setTick({ ...tick, [keyOf(g)]: v })} onKeep={(id) => (setKeep({ ...keep, [keyOf(g)]: id }), setTick({ ...tick, [keyOf(g)]: true }))} />
      ))}
    </LogDialog>
  );
}

/** One set side by side: a column a QSO, the fields that differ marked. */
function Set({ g, on, keep, onTick, onKeep }: { g: B.Duplicates; on: boolean; keep: number; onTick: (v: boolean) => void; onKeep: (id: number) => void }) {
  const rows = B.sideBySide(g.qsos);
  const f = g.qsos[0]!.fields;
  const name = `${f.CALL ?? ''} ${f.BAND ?? ''} ${LF.modeOf(f)}`;
  return (
    <section className={`log-dup ${on ? 'on' : ''}`} aria-label={name}>
      <label className="log-dup-h">
        <input type="checkbox" checked={on} onChange={(e) => onTick(e.target.checked)} />
        <b>{name}</b>
        <span className="dim">{g.exact ? 'exact copies' : `${g.qsos.length} QSOs`}</span>
      </label>
      <div className="log-dup-table">
        <table className="log-table">
          <thead>
            <tr>
              <th />
              {g.qsos.map((q) => (
                <th key={q.id} className={q.id === keep ? 'keep' : ''}>
                  <label>
                    <input type="radio" name={`keep-${keyOf(g)}`} checked={q.id === keep} onChange={() => onKeep(q.id)} /> {q.id === keep ? 'Keep' : 'Keep this instead'}
                    {q.id === g.keep && <span className="dim"> (suggested)</span>}
                  </label>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.k} className={r.differ ? 'differ' : ''}>
                <th scope="row">
                  {LF.ENTRY.find((e) => e.adif === r.k)?.label ?? r.k}
                  {r.differ && <span aria-label="(they differ)"> ≠</span>}
                </th>
                {r.v.map((v, i) => (
                  <td key={g.qsos[i]!.id}>{v || <span className="dim">—</span>}</td>
                ))}
              </tr>
            ))}
            <tr>
              <th scope="row">Uploads</th>
              {g.qsos.map((q) => (
                <td key={q.id}>
                  <UpMarks row={q} />
                </td>
              ))}
            </tr>
          </tbody>
        </table>
      </div>
    </section>
  );
}
