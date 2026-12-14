// The logbook's uploads (QRZ.com's logbook, Club Log, eQSL, LoTW): each service's settings, tried with Test, saved
// with Save; what it has been sent, what's waiting, what failed (each retried, marked sent, or dropped); and this
// session's own switch for each. The server keeps the secrets (keys, passwords) and never sends them back: a box
// left empty keeps what it has.

import { useEffect, useState } from 'react';
import { Confirm } from './Confirm';
import * as LB from '../engine/logbook';
import * as P from '../engine/prefs';
import * as U from '../engine/uploads';

const HINTS: Record<U.Svc, string> = {
  qrz: "QRZ.com's logbook API key is on QRZ.com, in the logbook's settings: one per logbook (callsign). QSOs edited here are sent again in place of the old; deleted here, deleted there.",
  clublog:
    'The Club Log account’s email and password (an application password, if the account has them), and an API key: Club Log gives one to each program, so ask its helpdesk for one. Club Log blocks an address that keeps failing, so a refused login stops the uploads at once, and requests go no faster than one in 11 s.',
  eqsl: "The eQSL account's user (its callsign) and password; a QTH nickname only if the account has several QTHs. eQSL can't take a QSO again: one edited after it's sent is marked, to put right on eQSL.",
  lotw: 'TQSL (the ARRL’s program) signs each upload with the callsign’s certificate: it must be installed where this server runs, with the certificate and a station location for this logbook’s callsign. A certificate password goes to TQSL on its command line (one without a password is better). The website login is only used by Test. LoTW can’t take a QSO again: one edited after it’s sent is marked.',
};

function when(ms: number): string {
  return new Date(ms).toISOString().slice(0, 16).replace('T', ' ') + ' UTC';
}

export function UploadsDialog({ book, onClose }: { book: LB.Book; onClose: () => void }) {
  const [view, setView] = useState<U.View | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const refresh = async () => {
    try {
      setView(await U.load(book.id));
      setErr(null);
    } catch (e) {
      setErr((e as Error).message);
    }
  };
  useEffect(() => {
    void refresh();
    return LB.onChange(() => void refresh());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [book.id]);
  return (
    <div
      className="picker-wrap"
      onClick={(e) => e.target === e.currentTarget && onClose()}
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.stopPropagation();
          onClose();
        }
      }}
    >
      <section className="picker log-uploads" role="dialog" aria-label="Uploads">
        <header>
          <h2>
            Uploads: {book.name}
            {book.station_call ? ` (${book.station_call})` : ''}
          </h2>
          <button className="btn" onClick={onClose} aria-label="Close">
            ×
          </button>
        </header>
        <div className="picker-section">
          <p className="picker-note">
            The server sends this logbook&apos;s QSOs to each service switched on here, a while after each is logged (time to put a mistake right first), and keeps trying while a service is
            unreachable. These settings are the logbook&apos;s, for every session; each session can still keep its own QSOs from a service (&ldquo;This session&rdquo;).
          </p>
          {err && <p className="log-bad">{err}</p>}
          {!view && !err && <p className="picker-note">Reading…</p>}
        </div>
        {view && U.SERVICES.map((s) => <Service key={`${book.id}-${s.key}`} book={book} meta={s} v={view.services[s.key]} view={view} refresh={refresh} />)}
      </section>
    </div>
  );
}

function Service({ book, meta, v, view, refresh }: { book: LB.Book; meta: (typeof U.SERVICES)[number]; v: U.ServiceView; view: U.View; refresh: () => Promise<void> }) {
  const svc = meta.key;
  const all = view.accounts.filter((a) => a.service === svc);
  const usable = all.filter((a) => U.fits(a, book.station_call));
  // (no account chosen yet: this callsign's, if it has exactly one)
  const [cfg, setCfg] = useState<U.BookConfig>(() => ({ ...v.config, account: v.config.account ?? (usable.length === 1 ? usable[0]!.id : null) }));
  /** How the last action went. `counts`: the counts it was taken at, for a note about work (queued, retrying)
   *  that lasts only until they move (the counts below then tell how it went). */
  const [msg, setMsg] = useState<{ text: string; bad: boolean; counts?: string } | null>(null);
  const counts = JSON.stringify(v.counts);
  useEffect(() => {
    if (msg?.counts && msg.counts !== counts) setMsg(null);
  }, [msg, counts]);
  const [busy, setBusy] = useState(false);
  const [mine, setMine] = useState(() => !P.get('logUploadsOff').includes(svc));
  /** The account shown below the picker: one kept, a new one ('new'), or none. */
  const [editing, setEditing] = useState<number | 'new' | null>(() => cfg.account ?? (usable.length ? null : 'new'));
  const account = all.find((a) => a.id === cfg.account) ?? null;
  const shown = editing === 'new' ? null : (all.find((a) => a.id === editing) ?? null);
  const dirty = JSON.stringify(cfg) !== JSON.stringify(v.config);
  const run = async (f: () => Promise<string>, work = false) => {
    const at = counts;
    setBusy(true);
    try {
      const text = await f();
      setMsg(work ? { text, bad: false, counts: at } : { text, bad: false });
    } catch (e) {
      setMsg({ text: (e as Error).message, bad: true });
    } finally {
      setBusy(false);
    }
  };
  const saveBook = (next: U.BookConfig = cfg) =>
    run(async () => {
      const r = await U.save(book.id, svc, next);
      setCfg({ ...r.config });
      await refresh();
      return r.config.enabled ? 'Saved: on' : 'Saved: off';
    });
  const pick = (val: string) => {
    if (val === 'new') {
      setEditing('new');
      return;
    }
    const id = val === '' ? null : Number(val);
    setCfg({ ...cfg, account: id, enabled: id === null ? false : cfg.enabled });
    setEditing(id);
  };
  const enabled = v.config.enabled;
  const held = enabled ? (account?.held ?? '') : '';
  const state = !enabled ? 'off' : held ? 'stopped' : 'on';
  const c = v.counts;
  return (
    <div className="picker-section log-up">
      <div className="log-up-head">
        <h3>{meta.name}</h3>
        <span className={`log-up-state log-up-${state}`}>{state === 'on' ? 'On' : state === 'off' ? 'Off' : 'Stopped'}</span>
        <label className="dec-check" title="Switch this service on for the logbook (on Save)">
          <input type="checkbox" checked={cfg.enabled} disabled={cfg.account === null} onChange={(e) => setCfg({ ...cfg, enabled: e.target.checked })} />
          Upload this logbook
        </label>
        <label className="dec-check" title="This session's own QSOs: sent to this service (when the logbook is), or not. Kept for this session only.">
          <input
            type="checkbox"
            checked={mine}
            onChange={(e) => {
              const off = P.get('logUploadsOff').filter((x) => x !== svc);
              P.put('logUploadsOff', e.target.checked ? off : [...off, svc]);
              setMine(e.target.checked);
            }}
          />
          This session
        </label>
      </div>
      {held && (
        <p className="log-bad">
          Stopped: {U.heldText(svc, held)}{' '}
          <button className="btn" disabled={busy} onClick={() => void run(async () => (await U.retry(book.id, svc), await refresh(), 'Started again'), true)}>
            Start again
          </button>
        </p>
      )}
      <div className="log-up-fields">
        <label className="log-f">
          <span className="st-l">Account</span>
          <select value={editing === 'new' ? 'new' : String(cfg.account ?? '')} disabled={busy} onChange={(e) => pick(e.target.value)}>
            <option value="">None</option>
            {all.map((a) => (
              <option key={a.id} value={a.id} disabled={!U.fits(a, book.station_call)}>
                {U.accountName(a)}
                {U.fits(a, book.station_call) ? '' : ` (not ${book.station_call})`}
              </option>
            ))}
            <option value="new">New account…</option>
          </select>
        </label>
        <label className="log-f">
          <span className="st-l">After (s)</span>
          <input
            className="numin"
            inputMode="numeric"
            value={String(cfg.delay_s ?? '')}
            title="Seconds after a QSO is logged before it goes: time to put a mistake right"
            onChange={(e) => {
              const n = Number(e.target.value.replace(/[^0-9]/g, ''));
              setCfg({ ...cfg, delay_s: Number.isFinite(n) ? Math.min(86400, n) : 0 });
            }}
          />
        </label>
        {(svc === 'qrz' || svc === 'clublog') && (
          <label className="dec-check" title="A QSO deleted here is deleted there too">
            <input type="checkbox" checked={cfg.delete_remote !== false} onChange={(e) => setCfg({ ...cfg, delete_remote: e.target.checked })} />
            Delete there too
          </label>
        )}
        <button className="btn" disabled={busy || !dirty} onClick={() => void saveBook()} title="Save this logbook's settings for it: on or off, the account, the wait">
          Save
        </button>
      </div>
      {editing !== null && (
        <AccountEditor
          key={`${svc}-${editing}`}
          svc={svc}
          book={book}
          view={view}
          acc={shown}
          busy={busy}
          run={run}
          onCreated={async (a) => {
            setEditing(a.id);
            // (made for this logbook: chosen for it at once)
            await U.save(book.id, svc, { ...v.config, account: a.id });
            setCfg({ ...cfg, account: a.id });
            await refresh();
          }}
          onDeleted={async () => {
            setEditing(null);
            setCfg({ ...cfg, account: cfg.account === editing ? null : cfg.account, enabled: cfg.account === editing ? false : cfg.enabled });
            await refresh();
          }}
          onCancel={() => setEditing(cfg.account)}
        />
      )}
      <p className="picker-note">{HINTS[svc]}</p>
      {msg && (
        <div className="txrow">
          <span className={msg.bad ? 'log-bad' : 'log-ok'}>{msg.text}</span>
        </div>
      )}
      <div className="txrow log-up-counts">
        <span className="st-v">
          {c.sent} sent
          {c.pending ? ` · ${c.pending} waiting` : ''}
          {c.failed ? ` · ${c.failed} failed` : ''}
          {c.changed ? ` · ${c.changed} changed since sent (marked in the list)` : ''}
          {account?.last_ok_ms ? ` · last ${when(account.last_ok_ms)}` : ''}
        </span>
        {c.unsent > 0 && enabled && (
          <button
            className="btn"
            disabled={busy}
            title="Send the QSOs of this logbook not sent to it yet (logged before it was switched on, imported, or logged by a session with it off)"
            onClick={() => void run(async () => `${(await U.queue(book.id, svc)).queued} queued`, true)}
          >
            Send the {c.unsent} not sent
          </button>
        )}
        {c.failed > 1 && (
          <button className="btn" disabled={busy} onClick={() => void run(async () => `${(await U.retry(book.id, svc)).retried} retrying`, true)}>
            Retry all failed
          </button>
        )}
      </div>
      {!held && account?.last_error && <p className="picker-note">Last problem: {account.last_error}</p>}
      {v.failed.length > 0 && (
        <table className="log-table log-up-failed">
          <tbody>
            {v.failed.map((f) => (
              <tr key={f.id}>
                <td>{f.kind === 'delete' ? 'delete' : 'send'}</td>
                <td>{f.call}</td>
                <td>{f.start_ms ? when(f.start_ms) : ''}</td>
                <td>{f.band}</td>
                <td className="log-up-err">{f.error}</td>
                <td className="log-books-acts-td">
                  <div className="log-books-acts">
                    <button className="btn" disabled={busy} onClick={() => void run(async () => (await U.retry(book.id, svc, f.id), 'Retrying'), true)}>
                      Retry
                    </button>
                    {f.kind === 'send' && f.qso !== null && (
                      <button
                        className="btn"
                        disabled={busy}
                        title="It's there already (sent some other way): mark it sent"
                        onClick={() => void run(async () => (await U.mark(f.qso!, svc), 'Marked sent'))}
                      >
                        It&apos;s there
                      </button>
                    )}
                    <button className="btn" disabled={busy} title="Drop it (seen to some other way)" onClick={() => void run(async () => (await U.drop(book.id, svc, f.id), 'Dropped'))}>
                      Drop
                    </button>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

/** An account at a service: its callsign, a name, its settings and secrets (the server keeps those: a box left
 *  empty keeps what it has). Saved, tested, or deleted here; a new one made. */
function AccountEditor({
  svc,
  book,
  view,
  acc,
  busy,
  run,
  onCreated,
  onDeleted,
  onCancel,
}: {
  svc: U.Svc;
  book: LB.Book;
  view: U.View;
  acc: U.Account | null;
  busy: boolean;
  run: (f: () => Promise<string>) => Promise<void>;
  onCreated: (a: U.Account) => Promise<void>;
  onDeleted: () => Promise<void>;
  onCancel: () => void;
}) {
  const meta = U.SERVICES.find((s) => s.key === svc)!;
  const [call, setCall] = useState(acc?.callsign ?? book.station_call);
  const [label, setLabel] = useState(acc?.label ?? '');
  const [fields, setFields] = useState<Record<string, string>>(() => ({ ...(acc?.config ?? {}) }));
  const [sec, setSec] = useState<Record<string, string>>({});
  const [forget, setForget] = useState<string[]>([]);
  const [askDelete, setAskDelete] = useState(false);
  const body = () => ({ service: svc, callsign: call, label, ...fields, ...Object.fromEntries(Object.entries(sec).filter(([, x]) => x.trim())), clear: forget });
  const dirty =
    !acc || call.trim().toUpperCase() !== acc.callsign || label !== acc.label || JSON.stringify(fields) !== JSON.stringify(acc.config) || Object.values(sec).some((x) => x.trim()) || forget.length > 0;
  const others = (acc?.books ?? []).filter((b) => b !== book.id);
  const names = LB.useLog
    .getState()
    .books.filter((b) => others.includes(b.id))
    .map((b) => b.name);
  const hint = (k: string, h?: string) => {
    if (svc === 'lotw' && k === 'tqsl') return view.tqsl ? `found: ${view.tqsl}` : 'not found: the path to it';
    if (svc === 'lotw' && k === 'location') return view.locations?.length ? view.locations[0] : 'its name in TQSL';
    return h ?? '';
  };
  return (
    <div className="log-up-account">
      <div className="log-up-fields">
        <label className="log-f">
          <span className="st-l">Callsign</span>
          <input value={call} spellCheck={false} autoComplete="off" placeholder="the account's callsign" onChange={(e) => setCall(e.target.value.toUpperCase())} />
        </label>
        <label className="log-f">
          <span className="st-l">Name</span>
          <input value={label} spellCheck={false} autoComplete="off" placeholder="to tell two apart (optional)" onChange={(e) => setLabel(e.target.value)} />
        </label>
        {U.ACCOUNT_FIELDS[svc].map((f) => (
          <label className="log-f" key={f.key}>
            <span className="st-l">{f.label}</span>
            <input
              value={fields[f.key] ?? ''}
              placeholder={hint(f.key, f.hint)}
              list={svc === 'lotw' && f.key === 'location' ? 'log-up-locations' : undefined}
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => setFields({ ...fields, [f.key]: e.target.value })}
            />
          </label>
        ))}
        {svc === 'lotw' && (
          <datalist id="log-up-locations">
            {(view.locations ?? []).map((l) => (
              <option key={l} value={l} />
            ))}
          </datalist>
        )}
        {meta.secrets.map(({ key: k, label: l }) => {
          const kept = Boolean(acc?.secrets[k]) && !forget.includes(k);
          return (
            <label className="log-f" key={k}>
              <span className="st-l">{l}</span>
              <span className="log-up-secret">
                <input
                  type="password"
                  autoComplete="new-password"
                  value={sec[k] ?? ''}
                  placeholder={kept ? 'kept (type to replace)' : 'not set'}
                  onChange={(e) => setSec({ ...sec, [k]: e.target.value })}
                />
                {kept && (
                  <button className="btn" type="button" title={`Forget the ${l.toLowerCase()} (on Save)`} onClick={() => setForget([...forget, k])}>
                    Forget
                  </button>
                )}
              </span>
            </label>
          );
        })}
      </div>
      {names.length > 0 && <p className="picker-note">Also used by {names.join(', ')}: a change here is theirs too.</p>}
      <div className="txrow">
        {acc ? (
          <button className="btn" disabled={busy || !dirty} onClick={() => void run(async () => (await U.updateAccount(acc.id, body()), (setSec({}), setForget([])), 'Account saved'))}>
            Save account
          </button>
        ) : (
          <button className="btn" disabled={busy} onClick={() => void run(async () => (await onCreated(await U.createAccount(body())), 'Account made, and chosen for this logbook'))}>
            Make the account
          </button>
        )}
        <button
          className="btn"
          disabled={busy}
          title="Try the account as typed with the service (not saved)"
          onClick={() =>
            void run(async () => {
              const r = await U.testAccount(acc?.id ?? null, body());
              if (!r.ok) throw new Error(r.message);
              return r.message;
            })
          }
        >
          Test
        </button>
        {acc ? (
          <button
            className="btn"
            disabled={busy}
            title="Delete the account (its credentials with it): the logbooks using it stop uploading to this service"
            onClick={() => setAskDelete(true)}
          >
            Delete account
          </button>
        ) : (
          <button className="btn" disabled={busy} onClick={onCancel}>
            Cancel
          </button>
        )}
      </div>
      {askDelete && acc && (
        <Confirm
          title={`Delete the ${meta.name} account ${U.accountName(acc)}?`}
          yes="Delete account"
          danger
          onNo={() => setAskDelete(false)}
          onYes={() => {
            setAskDelete(false);
            void run(async () => (await U.deleteAccount(acc.id), await onDeleted(), 'Account deleted'));
          }}
        >
          <p>
            Its credentials go with it.
            {acc.books.length ? ` ${acc.books.length} logbook${acc.books.length > 1 ? 's' : ''} using it will stop uploading to ${meta.name}.` : ''}
          </p>
        </Confirm>
      )}
    </div>
  );
}

/** A QSO's uploads in the list: a letter per service, its colour how it went. A "changed" one clicked: cleared. */
export function UpMarks({ row }: { row: LB.QsoRow }) {
  const up = row.up ?? {};
  const [ask, setAsk] = useState<(typeof U.SERVICES)[number] | null>(null);
  return (
    <span className="log-up-marks">
      {U.SERVICES.filter((s) => up[s.key]).map((s) => {
        const u = up[s.key]!;
        return (
          <span
            key={s.key}
            className={`log-up-mark log-up-mark-${u.state}`}
            title={U.upTitle(s.key, u)}
            onClick={(e) => {
              if (u.state !== 'changed') return;
              e.stopPropagation();
              setAsk(s);
            }}
          >
            {U.SHORT[s.key]}
          </span>
        );
      })}
      {ask && (
        <Confirm
          title={`Clear the "changed" mark for ${row.fields.CALL} on ${ask.name}?`}
          yes="Clear the mark"
          onNo={() => setAsk(null)}
          onYes={() => {
            setAsk(null);
            void U.seen(row.id, ask.key);
          }}
        >
          <p>Do this once it's put right there.</p>
        </Confirm>
      )}
    </span>
  );
}
