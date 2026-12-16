// The net scheduler's window: the session's nets (on, name, repeats, next, frequency, mode), Add / Edit / Remove /
// Enable / Tune now / Import / Export, an editor with a live "Next:" line; and the reminder banner (Tune now, Dismiss).

import { useEffect, useMemo, useReducer, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as N from '../engine/nets';
import * as netsctl from './netsctl';
import { Confirm } from './Confirm';

export function NetsButton() {
  const set = useStore((s) => s.set);
  return (
    <button className="btn" title="Net scheduler: the nets you check into, a reminder before each with Tune now" aria-label="Net scheduler" onClick={() => set({ netsOpen: true })}>
      ◷
    </button>
  );
}

export function NetsDialog() {
  const open = useStore((s) => s.netsOpen);
  return open ? <Dialog /> : null;
}

const when = (ms: number | null) => (ms === null ? '—' : new Date(ms).toLocaleString(undefined, { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }));

function Dialog() {
  const set = useStore((s) => s.set);
  const nets = useStore((s) => s.nets);
  const [sel, setSel] = useState<string | null>(null);
  const [editing, setEditing] = useState<N.Net | null>(null);
  const [askRemove, setAskRemove] = useState(false);
  const [importing, setImporting] = useState<N.Net[] | null>(null);
  const [errors, setErrors] = useState<string[]>([]);
  const [now, setNow] = useState(Date.now());
  const file = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const iv = window.setInterval(() => setNow(Date.now()), 30_000);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && !editing && set({ netsOpen: false });
    window.addEventListener('keydown', esc);
    return () => {
      window.clearInterval(iv);
      window.removeEventListener('keydown', esc);
    };
  }, [set, editing]);
  const cur = nets.find((n) => n.id === sel) ?? null;
  const save = (n: N.Net) => {
    const i = nets.findIndex((x) => x.id === n.id);
    netsctl.setNets(i < 0 ? [...nets, n] : nets.map((x) => (x.id === n.id ? n : x)));
    setSel(n.id);
    setEditing(null);
  };
  const exportAll = () => {
    const blob = new Blob([N.serialize(nets, new Date().toISOString())], { type: 'application/json' });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = 'nets.json';
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  const importFile = async (f: File) => {
    const r = N.parse(await f.text());
    if (r.errors.length) return setErrors(r.errors);
    setErrors([]);
    if (!r.nets.length) return notify('The file has no nets');
    if (N.clashes(nets, r.nets)) return setImporting(r.nets);
    netsctl.setNets(N.merge(nets, r.nets, 'skip'));
    notify(`${r.nets.length} net${r.nets.length === 1 ? '' : 's'} imported`);
  };
  const doImport = (p: N.Policy) => {
    if (importing) netsctl.setNets(N.merge(nets, importing, p));
    setImporting(null);
  };

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ netsOpen: false })}>
      <section className="picker nets" role="dialog" aria-label="Net scheduler">
        <header>
          <h2>Net scheduler</h2>
          <span className="dim">{nets.length ? `${nets.length} net${nets.length === 1 ? '' : 's'}` : ''}</span>
          <button className="btn" aria-label="Close" onClick={() => set({ netsOpen: false })}>
            ✕
          </button>
        </header>
        <div className="nets-body">
          {errors.length > 0 && (
            <div className="devs-note warn-text" role="alert">
              Nothing imported:
              <ul>
                {errors.slice(0, 12).map((e, i) => (
                  <li key={i}>{e}</li>
                ))}
              </ul>
            </div>
          )}
          {nets.length === 0 ? (
            <p className="dim">No nets yet: Add one, or Import a schedule.</p>
          ) : (
            <table className="nets-table">
              <thead>
                <tr>
                  <th>On</th>
                  <th>Name</th>
                  <th>Repeats</th>
                  <th>Next</th>
                  <th>Frequency</th>
                  <th>Mode</th>
                </tr>
              </thead>
              <tbody>
                {nets.map((n) => (
                  <tr key={n.id} className={n.id === sel ? 'on' : ''} aria-selected={n.id === sel} onClick={() => setSel(n.id)} onDoubleClick={() => setEditing({ ...n })}>
                    <td>{n.enabled ? '✓' : ''}</td>
                    <td title={n.notes}>{n.name}</td>
                    <td>{N.describeRule(n.rrule)}</td>
                    <td>{when(N.nextOccurrence(n, now))}</td>
                    <td>{n.preset.freq.toFixed(4)} MHz</td>
                    <td>{n.preset.mode}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <div className="nets-btns">
            <button className="btn" onClick={() => setEditing(N.blank(Date.now(), N.systemZone(), netsctl.capture() ?? undefined))} disabled={nets.length >= N.MAX_NETS}>
              Add…
            </button>
            <button className="btn" disabled={!cur} onClick={() => cur && setEditing({ ...cur })}>
              Edit…
            </button>
            <button className="btn" disabled={!cur} onClick={() => setAskRemove(true)}>
              Remove
            </button>
            <button className="btn" disabled={!cur} onClick={() => cur && netsctl.setNets(nets.map((x) => (x.id === cur.id ? { ...x, enabled: !x.enabled } : x)))}>
              {cur && !cur.enabled ? 'Enable' : 'Disable'}
            </button>
            <button className="btn" disabled={!cur} title="Tune the selected receiver to this net" onClick={() => cur && netsctl.tuneNow(cur)}>
              Tune now
            </button>
            <span className="grow" />
            <button className="btn" onClick={() => file.current?.click()}>
              Import…
            </button>
            <button className="btn" disabled={!nets.length} onClick={exportAll}>
              Export…
            </button>
            <input
              ref={file}
              type="file"
              accept=".json,application/json"
              hidden
              onChange={(e) => {
                const f = e.target.files?.[0];
                e.target.value = '';
                if (f) void importFile(f);
              }}
            />
          </div>
        </div>
      </section>
      {editing && <Editor net={editing} onSave={save} onCancel={() => setEditing(null)} />}
      {askRemove && cur && (
        <Confirm
          title="Remove the net?"
          yes="Remove"
          danger
          onYes={() => {
            netsctl.setNets(nets.filter((x) => x.id !== cur.id));
            setSel(null);
            setAskRemove(false);
          }}
          onNo={() => setAskRemove(false)}
        >
          {cur.name} and its reminders.
        </Confirm>
      )}
      {importing && (
        <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && setImporting(null)}>
          <section className="picker confirm" role="alertdialog" aria-label="Nets already here">
            <header>
              <h2>Nets already here</h2>
            </header>
            <div className="confirm-body">
              {N.clashes(nets, importing)} of the {importing.length} imported nets are in the schedule already.
            </div>
            <div className="confirm-foot">
              <button className="btn" onClick={() => setImporting(null)}>
                Cancel
              </button>
              <button className="btn" title="Keep yours, add the new ones" onClick={() => doImport('skip')}>
                Skip existing
              </button>
              <button className="btn" title="Replace yours with the imported ones" onClick={() => doImport('overwrite')}>
                Overwrite
              </button>
              <button className="btn primary" title="Keep both" onClick={() => doImport('duplicate')}>
                Import as new
              </button>
            </div>
          </section>
        </div>
      )}
    </div>
  );
}

type Repeat = N.Freq | 'once';

function Editor({ net, onSave, onCancel }: { net: N.Net; onSave: (n: N.Net) => void; onCancel: () => void }) {
  const r0 = N.parseRule(net.rrule);
  const start0 = N.parseDate(net.startDate);
  const [n, setN] = useState<N.Net>(net);
  const [repeat, setRepeat] = useState<Repeat>(net.rrule.trim() ? (r0.freq ?? 'weekly') : 'once');
  const [interval, setIntervalN] = useState(r0.interval);
  const [days, setDays] = useState<number[]>(r0.weekdays.length ? r0.weekdays : start0 !== null ? [N.dow(start0)] : []);
  const [ordinal, setOrdinal] = useState(r0.monthlyOrdinal || 1);
  const [weekday, setWeekday] = useState(r0.monthlyWeekday || (start0 !== null ? N.dow(start0) : 1));
  const [freqText, setFreqText] = useState(net.preset.freq.toFixed(6));
  const rrule = N.makeRule(repeat, interval, days, ordinal, weekday);
  const out: N.Net = { ...n, rrule, name: n.name.trim(), preset: { ...n.preset, freq: Number(freqText) } };
  const next = useMemo(() => N.nextOccurrence(out, Date.now()), [out.rrule, out.timeOfDay, out.timezone, out.startDate]); // eslint-disable-line react-hooks/exhaustive-deps
  const zoneOk = N.validZone(n.timezone);
  const freqOk = Number.isFinite(out.preset.freq) && out.preset.freq > 0 && out.preset.freq < 10_000;
  const filterOk = Math.abs(n.preset.rxFilterLow) <= N.FILTER_LIMIT && Math.abs(n.preset.rxFilterHigh) <= N.FILTER_LIMIT;
  const ok = !!out.name && zoneOk && freqOk && filterOk && /^\d{2}:\d{2}$/.test(n.timeOfDay) && (repeat !== 'weekly' || days.length > 0) && (repeat !== 'once' || N.parseDate(n.startDate) !== null) && N.safeUrl(n.sourceUrl);
  const zones = useMemo(() => {
    const sys = N.systemZone();
    const all = (Intl as unknown as { supportedValuesOf?: (k: string) => string[] }).supportedValuesOf?.('timeZone') ?? [];
    return [...new Set([sys, 'Etc/UTC', ...all])];
  }, []);
  const modes = N.MODES.includes(n.preset.mode) || !n.preset.mode ? N.MODES : [...N.MODES, n.preset.mode];
  const p = (x: Partial<N.Preset>) => setN({ ...n, preset: { ...n.preset, ...x } });
  useEffect(() => {
    const esc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onCancel();
      }
    };
    window.addEventListener('keydown', esc, true);
    return () => window.removeEventListener('keydown', esc, true);
  }, [onCancel]);

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && onCancel()}>
      <section className="picker nets-edit" role="dialog" aria-label={net.name ? `Edit ${net.name}` : 'Add a net'}>
        <header>
          <h2>{net.name ? 'Edit net' : 'Add net'}</h2>
        </header>
        <div className="nets-form">
          <label>Name</label>
          <input value={n.name} autoFocus maxLength={120} placeholder="Tuesday 20 m net" onChange={(e) => setN({ ...n, name: e.target.value })} />

          <label>Repeats</label>
          <span className="nets-row">
            <select value={repeat} aria-label="Repeats" onChange={(e) => setRepeat(e.target.value as Repeat)}>
              <option value="once">Once (no repeat)</option>
              <option value="daily">Daily</option>
              <option value="weekly">Weekly</option>
              <option value="monthly">Monthly</option>
            </select>
            {repeat !== 'once' && (
              <>
                every
                <input type="number" min={1} max={52} value={interval} aria-label="Every" className="nets-num" onChange={(e) => setIntervalN(Math.max(1, Math.min(52, Math.round(Number(e.target.value) || 1))))} />
                {repeat === 'daily' ? 'day(s)' : repeat === 'weekly' ? 'week(s)' : 'month(s)'}
              </>
            )}
          </span>
          {repeat === 'weekly' && (
            <>
              <label>On</label>
              <span className="nets-row" role="group" aria-label="Days">
                {N.WEEKDAYS.map((d, i) => (
                  <button key={d} className={`btn nets-day ${days.includes(i + 1) ? 'on' : ''}`} aria-pressed={days.includes(i + 1)} title={d} onClick={() => setDays(days.includes(i + 1) ? days.filter((x) => x !== i + 1) : [...days, i + 1])}>
                    {d[0]}
                  </button>
                ))}
              </span>
            </>
          )}
          {repeat === 'monthly' && (
            <>
              <label>On the</label>
              <span className="nets-row">
                <select value={ordinal} aria-label="Which week" onChange={(e) => setOrdinal(Number(e.target.value))}>
                  {N.ORDINALS.map(([o, t]) => (
                    <option key={o} value={o}>
                      {t}
                    </option>
                  ))}
                </select>
                <select value={weekday} aria-label="Weekday" onChange={(e) => setWeekday(Number(e.target.value))}>
                  {N.WEEKDAYS.map((d, i) => (
                    <option key={d} value={i + 1}>
                      {d}
                    </option>
                  ))}
                </select>
              </span>
            </>
          )}
          <label>{repeat === 'once' ? 'On' : 'From'}</label>
          <input type="date" value={n.startDate} aria-label={repeat === 'once' ? 'Date' : 'Starting'} onChange={(e) => setN({ ...n, startDate: e.target.value })} />

          <label>At</label>
          <span className="nets-row">
            <input type="time" value={n.timeOfDay} aria-label="Time" onChange={(e) => setN({ ...n, timeOfDay: e.target.value })} />
            <input className={`nets-zone ${zoneOk ? '' : 'bad'}`} list="nets-zones" value={n.timezone} aria-label="Time zone" spellCheck={false} onChange={(e) => setN({ ...n, timezone: e.target.value })} />
            <datalist id="nets-zones">
              {zones.map((z) => (
                <option key={z} value={z} />
              ))}
            </datalist>
          </span>

          <label>Remind me</label>
          <select value={n.reminderLeadMinutes} aria-label="Remind me" onChange={(e) => setN({ ...n, reminderLeadMinutes: Number(e.target.value) })}>
            {[...new Set([...N.LEADS, n.reminderLeadMinutes])].map((m) => (
              <option key={m} value={m}>
                {m === 0 ? 'At start time' : m === 60 ? '1 hour before' : m === 1 ? '1 minute before' : `${m} minutes before`}
              </option>
            ))}
          </select>

          <label>Frequency</label>
          <span className="nets-row">
            <input className={`nets-freq ${freqOk ? '' : 'bad'}`} inputMode="decimal" value={freqText} aria-label="Frequency, MHz" onChange={(e) => setFreqText(e.target.value)} />
            MHz
            <select value={n.preset.mode} aria-label="Mode" onChange={(e) => p({ mode: e.target.value })}>
              {modes.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </select>
            <button
              className="btn"
              title="The selected receiver's frequency, mode and filter"
              onClick={() => {
                const c = netsctl.capture();
                if (!c) return notify('Open a receiver to capture its frequency');
                p(c);
                setFreqText((c.freq ?? 0).toFixed(6));
              }}
            >
              Capture receiver
            </button>
          </span>

          <label>Filter</label>
          <span className="nets-row">
            <input type="number" className="nets-hz" min={-N.FILTER_LIMIT} max={N.FILTER_LIMIT} value={n.preset.rxFilterLow} aria-label="Filter low, Hz" onChange={(e) => p({ rxFilterLow: Math.round(Number(e.target.value) || 0) })} />
            Hz to
            <input type="number" className="nets-hz" min={-N.FILTER_LIMIT} max={N.FILTER_LIMIT} value={n.preset.rxFilterHigh} aria-label="Filter high, Hz" onChange={(e) => p({ rxFilterHigh: Math.round(Number(e.target.value) || 0) })} />
            Hz
          </span>

          <label>Notes</label>
          <input value={n.notes} maxLength={2000} placeholder="Net control, NetLogger name, …" onChange={(e) => setN({ ...n, notes: e.target.value })} />
          {n.sourceUrl && (
            <>
              <label>Source</label>
              <a href={N.safeUrl(n.sourceUrl) ? n.sourceUrl : undefined} target="_blank" rel="noreferrer noopener">
                {n.sourceUrl}
              </a>
            </>
          )}
        </div>
        <p className={`nets-next ${next === null ? 'warn-text' : ''}`} role="status">
          {!zoneOk ? `No such time zone: ${n.timezone}` : next === null ? 'Next: never (check the date and the days)' : `Next: ${new Date(next).toLocaleString(undefined, { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric', hour: '2-digit', minute: '2-digit' })}`}
        </p>
        <div className="confirm-foot">
          <button className="btn" onClick={onCancel}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={() => onSave({ ...out, timezone: out.timezone.trim() })}>
            OK
          </button>
        </div>
      </section>
    </div>
  );
}

/** The reminder: the net's name and when, its frequency and mode, Tune now and Dismiss. */
export function NetBanner() {
  const rem = useStore((s) => s.netReminder);
  const nets = useStore((s) => s.nets);
  const [, tick] = useReducer((x: number) => x + 1, 0);
  useEffect(() => {
    if (!rem) return;
    const iv = window.setInterval(() => tick(), 15_000);
    return () => window.clearInterval(iv);
  }, [rem]);
  const n = rem ? nets.find((x) => x.id === rem.id) : undefined;
  if (!rem || !n) return null;
  const close = () => useStore.setState({ netReminder: null });
  return (
    <aside className="net-banner" role="alert" aria-label="Net reminder">
      <span className="net-banner-glyph" aria-hidden>
        ◷
      </span>
      <span className="net-banner-text">
        <b>{N.headline(n, rem.occurrence, Date.now())}</b>
        <span className="dim">{N.detail(n)}</span>
      </span>
      <span className="net-banner-btns">
        <button className="btn primary" aria-label="Tune to this net" onClick={() => netsctl.tuneNow(n) && close()}>
          Tune now
        </button>
        <button className="btn" aria-label="Dismiss the reminder" onClick={close}>
          Dismiss
        </button>
      </span>
    </aside>
  );
}
