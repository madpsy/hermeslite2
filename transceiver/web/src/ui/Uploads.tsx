// The logbook's uploads (QRZ.com's logbook, Club Log, eQSL, LoTW, and the operator's other loggers): each one's
// settings, tried with Test, saved with Save; what it has been sent, what's waiting, what failed (each retried, marked
// sent, or dropped); and this session's own switch for each. The server keeps the secrets (keys, passwords) and never
// sends them back: a box left empty keeps what it has.

import { useEffect, useRef, useState } from 'react';
import { Confirm } from './Confirm';
import * as LB from '../engine/logbook';
import * as P from '../engine/prefs';
import * as U from '../engine/uploads';

const HINTS: Record<U.BookSvc, string> = {
  qrz: "QRZ.com's logbook API key is on QRZ.com, in the logbook's settings: one per logbook (callsign). QSOs edited here are sent again in place of the old; deleted here, deleted there.",
  clublog:
    'The Club Log account’s email and password (an application password, if the account has them), and an API key: Club Log gives one to each program, so ask its helpdesk for one. Club Log blocks an address that keeps failing, so a refused login stops the uploads at once, and requests go no faster than one in 11 s.',
  eqsl: "The eQSL account's user (its callsign) and password; a QTH nickname only if the account has several QTHs. eQSL can't take a QSO again: one edited after it's sent is marked, to put right on eQSL.",
  lotw: 'Each upload is signed here with the callsign’s certificate, kept by the server (TQSL isn’t needed): in TQSL, Callsign Certificates, choose it, then Save the Callsign Certificate File (.p12), and add that file to the account. A QSO goes with the certificate of its station’s callsign and DXCC entity (the entity, zones and state below, where the QSO doesn’t say). The website login downloads confirmations, every hour and when asked (and is used by Test). LoTW can’t take a QSO again: one edited after it’s sent is marked.',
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
            The server sends this logbook&apos;s QSOs to each service and logger switched on here, a while after each is logged (time to put a mistake right first), and keeps trying while a service is
            unreachable. These settings are the logbook&apos;s, for every session; each session can still keep its own QSOs from a service (&ldquo;This session&rdquo;).
          </p>
          {view && (
            <button
              className="btn"
              title="N3FJP, DXKeeper, N1MM+, Cloudlog, Wavelog, HRDLog.net and ADIF over the network"
              onClick={() => {
                const el = document.getElementById('other-loggers');
                el?.scrollIntoView({ block: 'start' });
                el?.querySelector('select')?.focus();
              }}
            >
              Other loggers (N3FJP, Cloudlog, DXKeeper…)
            </button>
          )}
          {err && <p className="log-bad">{err}</p>}
          {!view && !err && <p className="picker-note">Reading…</p>}
        </div>
        {view && U.SERVICES.map((s) => <Service key={`${book.id}-${s.key}`} book={book} meta={s} v={view.services[s.key]} view={view} refresh={refresh} />)}
        {view && <Loggers key={book.id} book={book} view={view} refresh={refresh} />}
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
  const { msg, busy, run } = useRun(JSON.stringify(v.counts));
  /** The account shown below the picker: one kept, a new one ('new'), or none. */
  const [editing, setEditing] = useState<number | 'new' | null>(() => cfg.account ?? (usable.length ? null : 'new'));
  const account = all.find((a) => a.id === cfg.account) ?? null;
  const shown = editing === 'new' ? null : (all.find((a) => a.id === editing) ?? null);
  const dirty = JSON.stringify(cfg) !== JSON.stringify(v.config);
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
  return (
    <div className="picker-section log-up">
      <div className="log-up-head">
        <h3>{meta.name}</h3>
        <span className={`log-up-state log-up-${state}`}>{state === 'on' ? 'On' : state === 'off' ? 'Off' : 'Stopped'}</span>
        <label className="dec-check" title="Switch this service on for the logbook (on Save)">
          <input type="checkbox" checked={cfg.enabled} disabled={cfg.account === null} onChange={(e) => setCfg({ ...cfg, enabled: e.target.checked })} />
          Upload this logbook
        </label>
        <ThisSession svc={svc} />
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
        {svc === 'lotw' &&
          U.LOTW_STATION.map((f) => (
            <label className="log-f" key={f.key} title={f.title}>
              <span className="st-l">{f.label}</span>
              <input
                className={f.key === 'cnty' || f.key === 'state' ? undefined : 'numin'}
                value={cfg[f.key] ?? ''}
                placeholder={f.hint}
                spellCheck={false}
                autoComplete="off"
                onChange={(e) => {
                  const t = e.target.value.trim() ? e.target.value : undefined;
                  const next = { ...cfg, [f.key]: t };
                  if (t === undefined) delete next[f.key];
                  setCfg(next);
                }}
              />
            </label>
          ))}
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
      <Confirmations svc={svc} account={account} />
      <p className="picker-note">{HINTS[svc]}</p>
      <Said msg={msg} />
      <Work book={book} svc={svc} v={v} account={account} on={enabled} busy={busy} run={run} />
    </div>
  );
}

type Run = (f: () => Promise<string>, work?: boolean) => Promise<void>;

/** What a service has been sent, what's waiting and when it last was; what failed, each to retry or see to. */
function Work({ book, svc, v, account, on, busy, run }: { book: LB.Book; svc: U.Svc; v: U.ServiceView; account: U.Account | null; on: boolean; busy: boolean; run: Run }) {
  const [ask, setAsk] = useState<'all' | U.Failed | null>(null);
  const c = v.counts;
  const name = U.NAME[svc]!;
  const oneWay = U.oneWay(svc);
  const unsure = v.failed.filter((f) => f.unsure).length;
  const failed = c.failed - unsure;
  const sendAll = () => run(async () => `${(await U.queue(book.id, svc)).queued} queued`, true);
  const retry = (f: U.Failed) => run(async () => (await U.retry(book.id, svc, f.id), 'Retrying'), true);
  return (
    <>
      <div className="txrow log-up-counts">
        <span className="st-v">
          {c.sent} {U.LOGGERS.some((l) => l.key === svc) && !oneWay ? 'accepted' : 'sent'}
          {c.pending ? ` · ${c.pending} waiting` : ''}
          {unsure ? ` · ${unsure} to check` : ''}
          {failed ? ` · ${failed} failed` : ''}
          {c.changed ? ` · ${c.changed} changed since sent (marked in the list)` : ''}
          {account?.last_ok_ms && c.sent ? ` · last ${when(account.last_ok_ms)}` : ''}
        </span>
        {c.unsent > 0 && on && (
          <button
            className="btn"
            disabled={busy}
            title="Send the QSOs of this logbook not sent to it yet (logged before it was switched on, imported, or logged by a session with it off)"
            onClick={() => (oneWay ? setAsk('all') : void sendAll())}
          >
            Send the {c.unsent} not sent
          </button>
        )}
        {c.pending > 0 && on && account?.last_error && !account.held && (
          <button className="btn" disabled={busy} title="Not wait for the next try, which comes by itself" onClick={() => void run(async () => (await U.retry(book.id, svc), 'Trying…'), true)}>
            Try now
          </button>
        )}
        {failed > 1 && (
          <button className="btn" disabled={busy} onClick={() => void run(async () => `${(await U.retry(book.id, svc)).retried} retrying`, true)}>
            Retry all failed
          </button>
        )}
      </div>
      {!account?.held && account?.last_error && <p className="picker-note">Last problem: {account.last_error}</p>}
      {v.failed.length > 0 && (
        <table className="log-table log-up-failed">
          <tbody>
            {v.failed.map((f) => (
              <tr key={f.id}>
                <td>{f.unsure ? 'check' : f.kind === 'delete' ? 'delete' : 'send'}</td>
                <td>{f.call}</td>
                <td>{f.start_ms ? when(f.start_ms) : ''}</td>
                <td>{f.band}</td>
                <td className="log-up-err">{f.error}</td>
                <td className="log-books-acts-td">
                  <div className="log-books-acts">
                    <button className="btn" disabled={busy} title={f.unsure ? `It isn't in ${name}: send it again` : undefined} onClick={() => (f.unsure ? setAsk(f) : void retry(f))}>
                      {f.unsure ? 'Send again' : 'Retry'}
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
      {ask && (
        <Confirm
          title={ask === 'all' ? `Send ${c.unsent} QSO${c.unsent === 1 ? '' : 's'} to ${name}?` : `Send ${ask.call} again?`}
          yes={ask === 'all' ? 'Send them' : 'Send it again'}
          onNo={() => setAsk(null)}
          onYes={() => {
            setAsk(null);
            void (ask === 'all' ? sendAll() : retry(ask));
          }}
        >
          <p>It can&apos;t say what it has already: {ask === 'all' ? 'any of these it has will be there twice.' : 'if it did arrive, it will be there twice.'}</p>
        </Confirm>
      )}
    </>
  );
}

/** This session's own switch for a service: its QSOs sent there (when the logbook is), or not. */
function ThisSession({ svc }: { svc: U.Svc }) {
  const [mine, setMine] = useState(() => !P.get('logUploadsOff').includes(svc));
  return (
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
  );
}

/** An action's outcome beside what it was about, and whether one is running. */
function useRun(counts: string): { msg: { text: string; bad: boolean } | null; busy: boolean; run: Run } {
  /** `counts`: the counts it was taken at, for a note about work (queued, retrying) that lasts only until they move
   *  (the counts below then tell how it went). */
  const [msg, setMsg] = useState<{ text: string; bad: boolean; counts?: string } | null>(null);
  useEffect(() => {
    if (msg?.counts && msg.counts !== counts) setMsg(null);
  }, [msg, counts]);
  const [busy, setBusy] = useState(false);
  const run: Run = async (f, work = false) => {
    const at = counts;
    setBusy(true);
    try {
      const text = await f();
      setMsg(text ? (work ? { text, bad: false, counts: at } : { text, bad: false }) : null);
    } catch (e) {
      setMsg({ text: (e as Error).message, bad: true });
    } finally {
      setBusy(false);
    }
  };
  return { msg, busy, run };
}

const Said = ({ msg }: { msg: { text: string; bad: boolean } | null }) =>
  msg && (
    <div className="txrow" role="status">
      <span className={msg.bad ? 'log-bad' : 'log-ok'}>{msg.text}</span>
    </div>
  );

/** The operator's other loggers: those set up, and one to add from the list. */
export function Loggers({ book, view, refresh }: { book: LB.Book; view: U.View; refresh: () => Promise<void> }) {
  const [adding, setAdding] = useState<U.LoggerSvc | ''>('');
  const [added, setAdded] = useState<string | null>(null);
  const isSet = (l: (typeof U.LOGGERS)[number]) => view.services[l.key]?.config.account != null;
  const left = U.LOGGERS.filter((l) => !isSet(l));
  const l = left.find((x) => x.key === adding);
  return (
    <>
      <div className="picker-section log-up-loggers" id="other-loggers">
        <h3>Other loggers</h3>
        <p className="picker-note">Each QSO logged here sent on to your other logging programs and sites too.</p>
        {left.length > 0 && (
          <label className="log-f">
            <span className="st-l">Add a logger</span>
            <select
              value={adding}
              onChange={(e) => {
                setAdded(null);
                setAdding(e.target.value as U.LoggerSvc | '');
              }}
            >
              <option value="">Choose…</option>
              <optgroup label="On your computers">{left.filter((x) => !x.web).map(option)}</optgroup>
              <optgroup label="On the web">{left.filter((x) => x.web).map(option)}</optgroup>
            </select>
          </label>
        )}
        {l && (
          <LoggerForm
            key={l.key}
            book={book}
            l={l}
            view={view}
            v={null}
            acc={null}
            onDone={async (text) => {
              setAdding('');
              setAdded(text);
              await refresh();
            }}
            onCancel={() => setAdding('')}
          />
        )}
        {added && <Said msg={{ text: added, bad: false }} />}
      </div>
      {U.LOGGERS.filter(isSet).map((x) => (
        <Logger key={`${book.id}-${x.key}`} book={book} l={x} v={view.services[x.key]} view={view} refresh={refresh} />
      ))}
    </>
  );
}

const option = (l: { key: string; name: string }) => (
  <option key={l.key} value={l.key}>
    {l.name}
  </option>
);

/** One set up: whether it's sent this logbook's QSOs (at once, as it's ticked), how that goes, its settings. */
export function Logger({ book, l, v, view, refresh }: { book: LB.Book; l: (typeof U.LOGGERS)[number]; v: U.ServiceView; view: U.View; refresh: () => Promise<void> }) {
  const { msg, busy, run } = useRun(JSON.stringify(v.counts));
  const [edit, setEdit] = useState(false);
  const [remove, setRemove] = useState(false);
  const account = view.accounts.find((a) => a.id === v.config.account) ?? null;
  const on = v.config.enabled;
  const held = on ? (account?.held ?? '') : '';
  const state = !on ? 'off' : held ? 'stopped' : 'on';
  return (
    <div className="picker-section log-up">
      <div className="log-up-head">
        <h3>{l.name}</h3>
        <span className={`log-up-state log-up-${state}`}>{state === 'on' ? 'On' : state === 'off' ? 'Off' : 'Stopped'}</span>
        <label className="dec-check" title="Every QSO logged in this logbook sent there">
          <input
            type="checkbox"
            checked={on}
            disabled={busy}
            onChange={(e) => {
              const enabled = e.target.checked;
              void run(async () => (await U.save(book.id, l.key, { ...v.config, enabled }), await refresh(), enabled ? 'On: QSOs logged from now are sent' : 'Off: nothing is sent'));
            }}
          />
          Send this logbook
        </label>
        <ThisSession svc={l.key} />
        <button className="btn" disabled={busy} aria-expanded={edit} onClick={() => setEdit(!edit)}>
          Settings
        </button>
        <button className="btn" disabled={busy} onClick={() => setRemove(true)}>
          Remove
        </button>
      </div>
      {account && <p className="picker-note log-up-to">To {U.whereTo(l.key, account.config, account.callsign)}</p>}
      {held && (
        <p className="log-bad">
          Stopped: {U.heldText(l.key, held)}{' '}
          <button className="btn" disabled={busy} onClick={() => void run(async () => (await U.retry(book.id, l.key), await refresh(), 'Started again'), true)}>
            Start again
          </button>
        </p>
      )}
      {edit && account && (
        <LoggerForm
          book={book}
          l={l}
          view={view}
          v={v}
          acc={account}
          onDone={async (text) => {
            setEdit(false);
            await run(async () => (await refresh(), text));
          }}
          onCancel={() => setEdit(false)}
        />
      )}
      <Said msg={msg} />
      <Work book={book} svc={l.key} v={v} account={account} on={on} busy={busy} run={run} />
      {remove && (
        <Confirm
          title={`Remove ${l.name}?`}
          yes="Remove"
          danger
          onNo={() => setRemove(false)}
          onYes={() => {
            setRemove(false);
            void run(async () => {
              // (its settings with it, unless another logbook uses them)
              if (account && account.books.every((b) => b === book.id)) await U.deleteAccount(account.id);
              else await U.save(book.id, l.key, { ...v.config, enabled: false, account: null });
              await refresh();
              return '';
            });
          }}
        >
          <p>No more of this logbook&apos;s QSOs go to it. What it has already stays there. To stop for a while, untick “Send this logbook” instead.</p>
        </Confirm>
      )}
    </div>
  );
}

/** A logger's settings: a new one's (`acc` null), or one's changed. Only what it needs, filled in where it can be. */
export function LoggerForm({
  book,
  l,
  view,
  v,
  acc,
  onDone,
  onCancel,
}: {
  book: LB.Book;
  l: (typeof U.LOGGERS)[number];
  view: U.View;
  v: U.ServiceView | null;
  acc: U.Account | null;
  onDone: (text: string) => Promise<void>;
  onCancel: () => void;
}) {
  const { msg, busy, run } = useRun('');
  /** Another logbook's settings for it, to use as they are ('' not). */
  const kept = acc ? [] : view.accounts.filter((a) => a.service === l.key && (!a.callsign || U.fits(a, book.station_call)));
  const [use, setUse] = useState(() => (kept[0] ? String(kept[0].id) : ''));
  const [f, setF] = useState<Record<string, string>>(() => ({ ...U.starting(l, view.here ?? '', book.station_call), ...(acc ? { ...acc.config, callsign: acc.callsign } : {}) }));
  const [delay, setDelay] = useState(() => String(v?.config.delay_s ?? view.services[l.key].config.delay_s));
  const [places, setPlaces] = useState<U.Location[]>([]);
  const cloud = l.key === 'cloudlog' || l.key === 'wavelog';
  const set = (k: string, x: string) => setF({ ...f, [k]: x });
  const body = (extra: Record<string, string> = {}) => ({ service: l.key, callsign: l.key === 'hrdlog' ? '' : (acc?.callsign ?? ''), ...f, ...extra });
  const others = (acc?.books ?? []).filter((b) => b !== book.id);
  const names = (ids: number[]) =>
    LB.useLog
      .getState()
      .books.filter((b) => ids.includes(b.id))
      .map((b) => b.name)
      .join(', ');
  /** The station location Test chose. */
  const picked = useRef('');
  const test = async (): Promise<string> => {
    picked.current = '';
    const r = await U.testAccount(acc?.id ?? null, body());
    const list = r.locations ?? [];
    setPlaces(list);
    // (nothing chosen, and one is this callsign's: that one)
    const own = list.filter((x) => x.call.toUpperCase() === book.station_call.trim().toUpperCase());
    const only = f.station_id ? null : own.length === 1 ? own[0]! : list.length === 1 ? list[0]! : null;
    if (r.ok && only) {
      picked.current = only.id;
      set('station_id', only.id);
      return `Reached ${l.name}: QSOs will go to ${only.name}${only.call ? ` (${only.call})` : ''}.`;
    }
    const said = r.message.charAt(0).toUpperCase() + r.message.slice(1);
    if (!r.ok) throw new Error(said);
    return said;
  };
  const save = async (): Promise<string> => {
    const delay_s = Math.min(86400, Number(delay) || 0);
    const empty = use ? undefined : l.fields.find((x) => !f[x.key]?.trim() && !x.options && !(x.secret && acc?.secrets[x.key]));
    if (empty) throw new Error(`${empty.label} is needed`);
    // (a station location not chosen yet: found as Test finds it)
    let extra: Record<string, string> = {};
    if (!use && cloud && !f.station_id) {
      const r = await test();
      if (!picked.current) throw new Error(r);
      extra = { station_id: picked.current };
    }
    if (acc) {
      await U.updateAccount(acc.id, body(extra));
      await U.save(book.id, l.key, { ...v!.config, delay_s });
      await onDone('Saved');
      return '';
    }
    const id = use ? Number(use) : (await U.createAccount(body(extra))).id;
    try {
      await U.save(book.id, l.key, { enabled: true, delay_s, account: id });
    } catch (e) {
      if (!use) await U.deleteAccount(id).catch(() => {});
      throw e;
    }
    await onDone(`${l.name} added: each QSO logged from now goes there${delay_s ? `, ${delay_s} s after it's logged` : ''}`);
    return '';
  };
  const boxes = useRef<HTMLFormElement>(null);
  // (the first box still to fill in, or the first)
  useEffect(() => {
    const all = [...(boxes.current?.querySelectorAll<HTMLInputElement>('input') ?? [])];
    (all.find((x) => !x.value) ?? all[0])?.focus();
  }, []);
  return (
    <form
      ref={boxes}
      className="log-up-account"
      onSubmit={(e) => {
        e.preventDefault();
        void run(save);
      }}
      onKeyDown={(e) => {
        if (e.key !== 'Escape') return;
        e.stopPropagation();
        onCancel();
      }}
    >
      <div className="log-up-fields">
        {kept.length > 0 && (
          <label className="log-f">
            <span className="st-l">Settings</span>
            <select value={use} onChange={(e) => setUse(e.target.value)}>
              {kept.map((a) => (
                <option key={a.id} value={a.id}>
                  {U.whereTo(a.service, a.config, a.callsign)}
                  {a.books.length ? ` (as ${names(a.books)})` : ''}
                </option>
              ))}
              <option value="">New ones…</option>
            </select>
          </label>
        )}
        {!use &&
          l.fields.map((x) => (
            <label className="log-f" key={x.key}>
              <span className="st-l">{x.label}</span>
              {x.options ? (
                <select value={f[x.key] || x.start} onChange={(e) => set(x.key, e.target.value)}>
                  {x.options.map(([k, t]) => (
                    <option key={k} value={k}>
                      {t}
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  type={x.secret ? 'password' : 'text'}
                  className={x.num ? 'numin' : undefined}
                  inputMode={x.num ? 'numeric' : undefined}
                  autoComplete={x.secret ? 'new-password' : 'off'}
                  spellCheck={false}
                  value={f[x.key] ?? ''}
                  placeholder={x.secret && acc?.secrets[x.key] ? 'kept (type to replace)' : (x.hint ?? '')}
                  onChange={(e) => set(x.key, x.num ? e.target.value.replace(/\D/g, '') : e.target.value)}
                />
              )}
            </label>
          ))}
        {!use && cloud && (places.length > 0 || f.station_id) && (
          <label className="log-f">
            <span className="st-l">Station location</span>
            {places.length > 0 ? (
              <select value={f.station_id ?? ''} onChange={(e) => set('station_id', e.target.value)}>
                <option value="">Choose…</option>
                {places.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                    {p.call ? ` (${p.call})` : ''}
                  </option>
                ))}
              </select>
            ) : (
              <input className="numin" value={f.station_id} title="Press Test to choose it by name" onChange={(e) => set('station_id', e.target.value.replace(/\D/g, ''))} />
            )}
          </label>
        )}
        <label className="log-f">
          <span className="st-l">After (s)</span>
          <input className="numin" inputMode="numeric" value={delay} title="Seconds after a QSO is logged before it goes: time to put a mistake right" onChange={(e) => setDelay(e.target.value.replace(/\D/g, ''))} />
        </label>
      </div>
      {!use && !l.web && (
        <p className="picker-note">
          The computer the program runs on.{view.here && view.here !== '127.0.0.1' ? ` ${view.here} is the one you're at;` : ''} 127.0.0.1 is the one hl2trx&apos;s server is on.
        </p>
      )}
      {!use && <p className="picker-note">{l.about}</p>}
      {others.length > 0 && <p className="picker-note">Also used by {names(others)}: a change here is theirs too.</p>}
      <Said msg={busy ? { text: 'Trying…', bad: false } : msg} />
      <div className="txrow">
        {!use && (
          <button className="btn" type="button" disabled={busy} title="Try these settings now, logging nothing" onClick={() => void run(test)}>
            Test
          </button>
        )}
        <button className="btn primary" type="submit" disabled={busy}>
          {acc ? 'Save' : `Add ${l.name}`}
        </button>
        <button className="btn" type="button" disabled={busy} onClick={onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}

/** A service's confirmations for the logbook's account: downloaded on the service's schedule (QRZ.com's only
 *  when asked), or now (from a date, for a log's history); how the last went. */
function Confirmations({ svc, account }: { svc: U.BookSvc; account: U.Account | null }) {
  const [dl, setDl] = useState<U.Download | null | undefined>(undefined);
  const [since, setSince] = useState('');
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const id = account?.id ?? null;
  useEffect(() => {
    let gone = false;
    const read = async () => {
      try {
        const r = await U.downloads();
        if (!gone) setDl(r.logins.find((l) => l.service === svc && id !== null && l.accounts.includes(id)) ?? null);
      } catch (e) {
        if (!gone) setErr((e as Error).message);
      }
    };
    void read();
    const off = LB.onChange(() => void read());
    // (a download running: its end said by a change too, but read now and then while it runs)
    const t = window.setInterval(() => void read(), 5000);
    return () => {
      gone = true;
      off();
      window.clearInterval(t);
    };
  }, [id, svc]);
  if (!account || dl === undefined) return null;
  if (dl === null)
    return (
      <p className="picker-note">
        <b>Confirmations:</b> {U.DOWNLOAD_NEEDS[svc]}. {U.DOWNLOAD_NOTE[svc]}
      </p>
    );
  const start = async () => {
    setBusy(true);
    setErr(null);
    try {
      await U.downloadNow(svc, account.id, since || undefined);
      setDl({ ...dl, running: true });
    } catch (e) {
      setErr((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  const fromDate = svc !== 'qrz';
  return (
    <div className="log-up-confirm">
      <div className="txrow">
        <span className="st-l">Confirmations</span>
        <span className="st-v" title={`${dl.login ? `Website login ${dl.login}: ` : ''}${dl.calls.join(', ')}`}>
          {dl.running
            ? `Downloading from ${U.NAME[svc]}…${svc === 'lotw' ? ' (LoTW takes a while to make a report)' : ''}`
            : dl.held
              ? 'Stopped'
              : dl.last_run_ms
                ? `Last ${when(dl.last_run_ms)}${dl.next_ms ? ` · next ${when(dl.next_ms)}` : ''}`
                : dl.next_ms
                  ? 'The first soon'
                  : 'Not downloaded yet'}
        </span>
        {fromDate && (
          <label className="log-f" title="Download the confirmations since this date (a log's history: it may take minutes). Empty: since where the last left off.">
            <span className="st-l">From</span>
            <input type="date" value={since} max={new Date().toISOString().slice(0, 10)} onChange={(e) => setSince(e.target.value)} />
          </label>
        )}
        <button className="btn" disabled={busy || dl.running} onClick={() => void start()} title={`Download ${U.NAME[svc]}'s confirmations now and mark them in the log`}>
          Download now
        </button>
      </div>
      <p className="picker-note">{U.DOWNLOAD_NOTE[svc]}</p>
      {dl.held && <p className="log-bad">{dl.held}</p>}
      {!dl.held && dl.result && !dl.running && <p className="picker-note">{dl.result}</p>}
      {!dl.held && dl.error && !dl.running && <p className="log-bad">Last problem: {dl.error}</p>}
      {err && <p className="log-bad">{err}</p>}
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
  svc: U.BookSvc;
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
  const hint = (_k: string, h?: string) => h ?? '';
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
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => setFields({ ...fields, [f.key]: e.target.value })}
            />
          </label>
        ))}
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
      {svc === 'lotw' && (acc ? <LotwCerts acc={acc} busy={busy} run={run} /> : <p className="picker-note">Its callsign certificate (.p12) is added once the account’s made.</p>)}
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

/** A LoTW account's callsign certificates: each with its dates (the key stays on the server); one added from the
 *  .p12 TQSL saves (its password, if it has one), one removed. */
function LotwCerts({ acc, busy, run }: { acc: U.Account; busy: boolean; run: (f: () => Promise<string>) => Promise<void> }) {
  const [file, setFile] = useState<File | null>(null);
  const [password, setPassword] = useState('');
  const [remove, setRemove] = useState<U.LotwCert | null>(null);
  const [input, setInput] = useState(0);
  const now = Date.now();
  const day = (ms: number) => new Date(ms).toISOString().slice(0, 10);
  const certs = acc.certs ?? [];
  return (
    <div className="log-up-certs">
      <span className="st-l">Callsign certificates</span>
      {certs.length === 0 ? (
        <p className="picker-note">None yet: nothing can be signed until one is added.</p>
      ) : (
        <table className="log-table">
          <tbody>
            {certs.map((c) => {
              const st = U.certState(c, now);
              return (
                <tr key={c.id}>
                  <td>{c.callsign}</td>
                  <td title="DXCC entity">DXCC {c.dxcc}</td>
                  <td title="The QSO dates it signs">
                    QSOs {c.qso_first} to {c.qso_end}
                  </td>
                  <td className={st === 'valid' ? 'log-ok' : 'log-bad'} title={st === 'expiring' ? 'Renew it in TQSL, then add the new .p12 here' : undefined}>
                    {st === 'valid'
                      ? `valid to ${day(c.valid_to_ms)}`
                      : st === 'expiring'
                        ? `expires ${day(c.valid_to_ms)}: renew it`
                        : st === 'expired'
                          ? `expired ${day(c.valid_to_ms)}`
                          : `valid from ${day(c.valid_from_ms)}`}
                  </td>
                  <td>{c.last_upload_ms ? `last used ${when(c.last_upload_ms)}` : 'not used yet'}</td>
                  <td className="log-books-acts-td">
                    <button className="btn" disabled={busy} title="Remove this certificate (and its key) from the server" onClick={() => setRemove(c)}>
                      Remove
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
      <div className="log-up-fields">
        <label className="log-f">
          <span className="st-l">Certificate file</span>
          <input key={input} type="file" accept=".p12,application/x-pkcs12" disabled={busy} onChange={(e) => setFile(e.target.files?.[0] ?? null)} />
        </label>
        <label className="log-f">
          <span className="st-l">Its password</span>
          <input type="password" autoComplete="new-password" value={password} placeholder="if it has one" onChange={(e) => setPassword(e.target.value)} />
        </label>
        <button
          className="btn"
          disabled={busy || !file}
          title="Read the certificate and keep it on the server, with its key (one of the same callsign and DXCC entity replaced)"
          onClick={() =>
            void run(async () => {
              const r = await U.addCert(acc.id, file!, password);
              setFile(null);
              setPassword('');
              setInput(input + 1);
              return `${r.replaced ? 'Replaced the certificate for' : 'Added the certificate for'} ${r.cert.callsign} (DXCC ${r.cert.dxcc}), valid to ${day(r.cert.valid_to_ms)}`;
            })
          }
        >
          Add certificate
        </button>
      </div>
      {remove && (
        <Confirm
          title={`Remove the certificate for ${remove.callsign} (DXCC ${remove.dxcc})?`}
          yes="Remove"
          danger
          onNo={() => setRemove(null)}
          onYes={() => {
            const c = remove;
            setRemove(null);
            void run(async () => (await U.deleteCert(acc.id, c.id), `Removed the certificate for ${c.callsign}`));
          }}
        >
          <p>Its key goes with it: QSOs of {remove.callsign} can’t be signed until the .p12 is added again.</p>
        </Confirm>
      )}
    </div>
  );
}

/** A QSO's uploads in the list: a letter per service, its colour how it went. A "changed" one clicked: cleared. */
export function UpMarks({ row }: { row: LB.QsoRow }) {
  const up = row.up ?? {};
  const [ask, setAsk] = useState<(typeof U.ALL)[number] | null>(null);
  return (
    <span className="log-up-marks">
      {U.ALL.filter((s) => up[s.key]).map((s) => {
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
      {U.CONFIRMS.filter((c) => U.confirmed(row.fields[c.rcvd])).map((c) => (
        <span key={c.rcvd} className="log-up-mark log-up-mark-confirmed" title={`${c.name}: confirmed${row.fields[c.date] ? ` ${U.adifDate(row.fields[c.date])}` : ''}`}>
          {c.short}
        </span>
      ))}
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
