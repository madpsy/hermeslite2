// Many QSOs changed at once: what's to be done picked, what it will do said exactly before it does it (tried on the
// server and taken back: how many change and to what, which can't, what it means for the services), then done, with
// its Undo in the log window's notice.

import { useEffect, useRef, useState } from 'react';
import * as B from '../engine/logbatch';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import { ADIF_NAMES } from './adifnames';
import { LogDialog } from './LogDialog';

const when = (ms: number) => (ms ? new Date(ms).toISOString().slice(0, 16).replace('T', ' ') : '');

/** An action tried whenever it changes (a moment after the last keystroke): what it would do, or why it can't. */
export function useTried(of: B.Select, act: B.Action | null): { out: B.Outcome | null; err: string | null; busy: boolean; again: () => void } {
  const [out, setOut] = useState<B.Outcome | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [n, setN] = useState(0);
  const key = JSON.stringify([of, act]);
  useEffect(() => {
    if (!act) {
      setOut(null);
      setErr(null);
      setBusy(false);
      return;
    }
    let gone = false;
    setBusy(true);
    const t = setTimeout(() => {
      B.tryIt(of, act).then(
        (o) => !gone && (setOut(o), setErr(null), setBusy(false)),
        (e: Error) => !gone && (setOut(null), setErr(e.message), setBusy(false)),
      );
    }, 250);
    return () => {
      gone = true;
      clearTimeout(t);
    };
  }, [key, n]);
  return { out, err, busy, again: () => setN((x) => x + 1) };
}

/** What it would do, said and shown. */
export function Preview({ act, out, err, busy, onLeaveOut, empty }: { act: B.Action | null; out: B.Outcome | null; err: string | null; busy: boolean; onLeaveOut?: (ids: number[]) => void; empty: string }) {
  const shown = out?.sample.slice(0, 50) ?? [];
  const lines = out ? B.uploadLines(out.uploads) : [];
  const gone = (v: string | null | undefined) => (v === null || v === undefined || v === '' ? <i className="dim">empty</i> : v);
  return (
    <div className={`log-preview ${busy ? 'busy' : ''}`} aria-live="polite">
      {err ? (
        <p className="log-bad">{err}</p>
      ) : !act || !out ? (
        <p className="dim">{busy ? 'Looking…' : empty}</p>
      ) : (
        <>
          <p className="log-preview-sum">{B.summary(act, out)}</p>
          {lines.map((l) => (
            <p key={l.text} className="log-warn">
              ⚠ {l.text}
            </p>
          ))}
          {out.refused > 0 && (
            <div className="log-preview-no">
              <ul>
                {out.problems.slice(0, 5).map((p) => (
                  <li key={p.id}>
                    <b>{p.qso}</b> {when(p.start_ms)}: {p.why}
                  </li>
                ))}
              </ul>
              {onLeaveOut && (
                <button type="button" className="btn" onClick={() => onLeaveOut(out.problems.map((p) => p.id))}>
                  Leave {out.refused > out.problems.length ? `the first ${out.problems.length}` : out.refused === 1 ? 'it' : `these ${out.refused}`} out
                </button>
              )}
            </div>
          )}
          {out.skips.length > 0 && <p className="dim">Left out: {out.skips.slice(0, 5).map((s) => `${s.qso} ${when(s.start_ms)}`).join(', ')}{out.skipped > 5 ? ` and ${out.skipped - 5} more` : ''}</p>}
          {act.kind === 'set' && shown.length > 0 && (
            <div className="log-preview-table">
              <table className="log-table">
                <thead>
                  <tr>
                    <th>UTC</th>
                    <th>QSO</th>
                    <th>Now</th>
                    <th>Becomes</th>
                  </tr>
                </thead>
                <tbody>
                  {shown.map((c) => (
                    <tr key={c.id}>
                      <td>{when(c.start_ms)}</td>
                      <td>{c.qso}</td>
                      <td>{Object.keys(c.is).map((k, i) => <span key={k}>{i ? ' · ' : ''}{Object.keys(c.is).length > 1 && `${k} `}{gone(c.was[k])}</span>)}</td>
                      <td className="log-becomes">{Object.keys(c.is).map((k, i) => <span key={k}>{i ? ' · ' : ''}{Object.keys(c.is).length > 1 && `${k} `}{gone(c.is[k])}</span>)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {out.changed > shown.length && <p className="dim">and {(out.changed - shown.length).toLocaleString('en')} more</p>}
            </div>
          )}
        </>
      )}
    </div>
  );
}

/** The fields offered for many QSOs, by name. */
const OFTEN: { k: string; label: string; pick?: { v: string; label: string }[]; list?: readonly string[] }[] = [
  { k: 'COMMENT', label: 'Comment' },
  { k: 'NOTES', label: 'Notes' },
  { k: 'MODE', label: 'Mode', list: LF.MODES },
  { k: 'BAND', label: 'Band', list: LF.STRIP },
  { k: 'NAME', label: 'Name' },
  { k: 'QTH', label: 'QTH' },
  { k: 'GRIDSQUARE', label: 'Grid' },
  { k: 'STATE', label: 'State' },
  { k: 'MY_GRIDSQUARE', label: 'My locator' },
  { k: 'MY_RIG', label: 'My radio' },
  { k: 'MY_ANTENNA', label: 'My antenna' },
  { k: 'TX_PWR', label: 'My power, W' },
  { k: 'OPERATOR', label: 'Operator' },
  { k: 'STATION_CALLSIGN', label: 'Station call' },
  { k: 'CONTEST_ID', label: 'Contest' },
  {
    k: 'QSL_SENT',
    label: 'QSL card sent',
    pick: [
      { v: 'Y', label: 'Yes' },
      { v: 'N', label: 'No' },
      { v: 'R', label: 'Asked for' },
      { v: 'Q', label: 'To be sent' },
      { v: 'I', label: 'Not wanted' },
    ],
  },
  {
    k: 'QSL_RCVD',
    label: 'QSL card received',
    pick: [
      { v: 'Y', label: 'Yes' },
      { v: 'N', label: 'No' },
      { v: 'R', label: 'Asked for' },
      { v: 'I', label: 'Not wanted' },
    ],
  },
  { k: 'QSL_VIA', label: 'QSL via' },
  { k: 'MY_POTA_REF', label: 'My park (POTA)' },
  { k: 'MY_SOTA_REF', label: 'My summit (SOTA)' },
  { k: 'PROP_MODE', label: 'Propagation' },
  { k: 'SAT_NAME', label: 'Satellite' },
];

export type BatchKind = 'set' | 'move' | 'copy' | 'delete';

/** `start`: the QSOs chosen, `n` how many; `onDone`: done (the selection to be let go). */
export function BatchDialog({ kind, start, n, book, onClose, onDone }: { kind: BatchKind; start: B.Select; n: number; book: LB.Book; onClose: () => void; onDone: () => void }) {
  const books = LB.useLog((s) => s.books);
  const others = books.filter((b) => b.id !== book.id);
  const [of, setOf] = useState(start);
  const [field, setField] = useState('COMMENT');
  const [other, setOther] = useState('');
  const [value, setValue] = useState('');
  const [off, setOff] = useState(false);
  const [onlyEmpty, setOnlyEmpty] = useState(false);
  const [to, setTo] = useState<number | null>(others.length === 1 ? others[0]!.id : null);
  const [doing, setDoing] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const k = field === '' ? other.trim().toUpperCase().replace(/\s+/g, '_') : field;
  const known = OFTEN.find((f) => f.k === field);
  const fieldOk = /^[A-Z0-9_]{1,64}$/.test(k);
  const act: B.Action | null =
    kind === 'delete'
      ? { kind: 'delete' }
      : kind === 'set'
        ? fieldOk && (off || value.trim())
          ? { kind: 'set', set: { [k]: off ? '' : value.trim() }, only_empty: onlyEmpty && !off }
          : null
        : to !== null
          ? { kind, to }
          : null;
  const { out, err, busy, again } = useTried(of, act);
  const ready = !!act && !!out && !busy && !doing && out.changed > 0 && out.refused === 0;
  const go = async () => {
    if (!ready || !act || !out) return;
    setDoing(true);
    setFailed(null);
    try {
      await B.doIt(of, act, out);
      onDone();
    } catch (e) {
      setFailed((e as Error).message);
      setDoing(false);
      again();
    }
  };
  const valueRef = useRef<HTMLInputElement>(null);
  const title = kind === 'set' ? `Change a field of ${B.nQsos(n)}` : kind === 'move' ? `Move ${B.nQsos(n)} to another logbook` : kind === 'copy' ? `Copy ${B.nQsos(n)} to another logbook` : `Delete ${B.nQsos(n)}`;
  return (
    <LogDialog
      title={title}
      onClose={onClose}
      wide={kind === 'set'}
      foot={
        <>
          {failed && (
            <span className="log-bad log-dlg-why" role="alert">
              {failed}
            </span>
          )}
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className={`btn ${kind === 'delete' ? 'danger' : 'primary'}`} data-first={kind === 'delete' ? '' : undefined} disabled={!ready} onClick={() => void go()}>
            {doing ? 'Doing it…' : act && out && out.changed > 0 ? B.verb(act, out.changed) : kind === 'set' ? 'Change' : kind === 'move' ? 'Move' : kind === 'copy' ? 'Copy' : 'Delete'}
          </button>
        </>
      }
    >
      {kind === 'set' && (
        <div className="log-batch-set" onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLElement).matches('input:not([type=checkbox])') && void go()}>
          <label className="log-f">
            <span className="st-l">Field</span>
            <select data-first="" value={field} onChange={(e) => (setField(e.target.value), setValue(''), setTimeout(() => valueRef.current?.focus(), 0))}>
              {OFTEN.map((f) => (
                <option key={f.k} value={f.k}>
                  {f.label}
                </option>
              ))}
              <option value="">Another ADIF field…</option>
            </select>
          </label>
          {field === '' && (
            <label className="log-f">
              <span className="st-l">Its ADIF name</span>
              <input value={other} size={16} autoFocus list="log-batch-names" spellCheck={false} onChange={(e) => setOther(e.target.value.toUpperCase())} />
              <datalist id="log-batch-names">
                {ADIF_NAMES.map((x) => (
                  <option key={x} value={x} />
                ))}
              </datalist>
            </label>
          )}
          <label className="log-f log-batch-v">
            <span className="st-l">Set to</span>
            {known?.pick ? (
              <select value={value} disabled={off} onChange={(e) => setValue(e.target.value)}>
                <option value="">Choose…</option>
                {known.pick.map((p) => (
                  <option key={p.v} value={p.v}>
                    {p.label}
                  </option>
                ))}
              </select>
            ) : (
              <input ref={valueRef} value={value} size={26} disabled={off} list={known?.list ? 'log-batch-values' : undefined} onChange={(e) => setValue(e.target.value)} />
            )}
            {known?.list && (
              <datalist id="log-batch-values">
                {known.list.map((x) => (
                  <option key={x} value={x} />
                ))}
              </datalist>
            )}
          </label>
          <label className="dec-check">
            <input type="checkbox" checked={onlyEmpty && !off} disabled={off} onChange={(e) => setOnlyEmpty(e.target.checked)} /> Only where it’s empty
          </label>
          <label className="dec-check">
            <input type="checkbox" checked={off} onChange={(e) => setOff(e.target.checked)} /> Take the field off
          </label>
        </div>
      )}
      {(kind === 'move' || kind === 'copy') &&
        (others.length ? (
          <fieldset className="log-batch-to">
            <legend className="st-l">To</legend>
            {others.map((b, i) => (
              <label key={b.id} className="log-batch-book">
                <input type="radio" name="log-batch-to" data-first={i === 0 ? '' : undefined} checked={to === b.id} onChange={() => setTo(b.id)} />
                <span>{b.name}</span>
                <span className="dim">
                  {b.station_call || 'any call'} · {B.nQsos(b.count)}
                </span>
              </label>
            ))}
          </fieldset>
        ) : (
          <p>There is no other logbook yet: make one first (Logbooks… → New logbook…).</p>
        ))}
      {(kind === 'set' || others.length > 0 || kind === 'delete') && (
        <Preview
          act={act}
          out={out}
          err={err}
          busy={busy}
          onLeaveOut={(ids) => setOf(B.leaveOut(of, ids))}
          empty={kind === 'set' ? 'Give the value: what will change shows here before anything does.' : 'Choose the logbook: what will happen shows here first.'}
        />
      )}
      {kind === 'copy' && others.length > 0 && <p className="dim">The copies aren’t uploaded again: the services have these QSOs once.</p>}
      {kind === 'delete' && <p className="dim">Kept for 30 days: Undo, or Changes… → Recently deleted, brings them back.</p>}
    </LogDialog>
  );
}
