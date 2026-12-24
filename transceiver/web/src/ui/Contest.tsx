// What a contest logbook shows besides an everyday one: its score (a small readout in the top bar and the Log window; a
// click for the bands, multipliers, rate and what isn't counted), what the call being entered would be (a dupe, a new
// multiplier, a plain QSO), what it's expected to send, its call history file, and the calendar of contests.

import { useEffect, useRef, useState } from 'react';
import { create } from 'zustand';
import * as C from '../engine/contest';
import * as cal from '../engine/contestcal';
import * as CN from '../engine/contestnow';
import * as H from '../engine/callhist';
import * as cty from '../engine/cty';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import { useStation } from '../engine/station';

const n0 = (n: number) => n.toLocaleString('en-GB');

/** The windows it's shown in: its dialog opens in the one it was asked for in. */
type Place = 'top' | 'log';
const useOpen = create<{ open: Place | null }>(() => ({ open: null }));

/** The time, moved on every `ms`. */
function useNow(ms: number): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(t);
  }, [ms]);
  return now;
}

const timesOf = (idx: LF.Index, book: number) => idx.at.filter((_, i) => idx.book[i] === book);

/** The readout: the score and (in the top bar; the Log window has it beside) the rate. Only while the logbook in use is
 *  a contest's. */
export function ScoreChip({ at: place, short }: { at: Place; short?: boolean }) {
  const c = CN.useContest();
  const idx = LB.useLog((s) => s.lookup.idx);
  const now = useNow(10_000);
  if (!c) return null;
  const { book, score } = c;
  const at = timesOf(idx, book.id);
  const rate = C.rate(at, now, 60);
  const n = score ? score.qsos : at.length;
  return (
    <button
      type="button"
      className="btn score-chip"
      title={`${book.name}: ${score ? `${n0(score.total)} points, ` : ''}${n} QSOs, ${rate} in the last hour. Click for the bands and multipliers`}
      onClick={() => useOpen.setState({ open: place })}
    >
      {place === 'log' && <span>{score ? 'Score' : 'Score not known'}</span>}
      {(score || place === 'top') && <b>{score ? n0(score.total) : n0(n)}</b>}
      {place === 'top' && !short && <span>{score ? 'pts' : 'QSOs'} · {rate}/h</span>}
      {short && !score && <span>Q</span>}
      {score && score.unsure.length > 0 && <i title="Some QSOs' exchange is missing">!</i>}
    </button>
  );
}

/** Its dialog, in the window it was opened in. */
export function ScoreHost({ at }: { at: Place }) {
  const open = useOpen((s) => s.open);
  const c = CN.useContest();
  const close = () => useOpen.setState({ open: null });
  return open === at && c ? <ScoreDialog c={c} onClose={close} /> : null;
}

/** What the dialog's problem list can do: open the QSO in the entry (the Log window sets it: it opens, and edits). */
let editHook: ((id: number) => void) | null = null;
export function setEditHook(f: (id: number) => void): void {
  editHook = f;
}

export function ScoreDialog({ c, onClose }: { c: NonNullable<ReturnType<typeof CN.useContest>>; onClose: () => void }) {
  const { book, score: s } = c;
  const idx = LB.useLog((x) => x.lookup.idx);
  const now = useNow(10_000);
  const at = timesOf(idx, book.id);
  const ref = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    const was = document.activeElement as HTMLElement | null;
    ref.current?.focus();
    return () => was?.focus?.();
  }, []);
  const why = new Map<string, number>();
  for (const x of s?.none ?? []) why.set(x.why, (why.get(x.why) ?? 0) + 1);
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && onClose()} onKeyDown={(e) => e.key === 'Escape' && (e.stopPropagation(), onClose())}>
      <section className="picker score" role="dialog" aria-label="Contest score">
        <header>
          <h2>{s ? s.rules.name : book.contest}</h2>
          <button ref={ref} className="btn" onClick={onClose} aria-label="Close">
            ×
          </button>
        </header>
        <div className="picker-section">
          <p className="score-total">
            {s ? (
              <>
                <b>{n0(s.total)}</b>
                <span>
                  {s.rules.pointsOnly ? `${s.qsos} QSOs, no multipliers in this one` : `${n0(s.points)} QSO points × ${n0(s.mults)} multiplier${s.mults === 1 ? '' : 's'}`}
                </span>
              </>
            ) : (
              <>
                <b>Score not known</b>
                <span>{!C.rulesOf(book.contest) || CN.ctyReady() ? `${book.contest}’s rules aren’t in this program, so nothing is guessed at: the QSOs and the rate only` : 'The country table is still loading'}</span>
              </>
            )}
          </p>
          <p className="score-rate">
            <span title="The last 10 minutes' QSOs, as an hour's">
              <b>{C.rate(at, now, 10)}</b>/h over 10 min
            </span>
            <span title="The last hour's QSOs">
              <b>{C.rate(at, now, 60)}</b>/h over 60 min
            </span>
            {s && <span>{s.dupes} dupe{s.dupes === 1 ? '' : 's'}</span>}
          </p>
          {s ? <Lines s={s} /> : <Bands rows={LF.bandCounts(idx, book.id)} />}
          {at.length === 0 && <p className="dim">No QSOs yet: each one logged into {book.name} counts here at once.</p>}
        </div>
        {s && s.unsure.length > 0 && (
          <div className="picker-section">
            <h3>To put right ({s.unsure.length})</h3>
            <p className="dim">Counted for what’s certain. What’s missing may be worth more.</p>
            <ul className="score-list">
              {s.unsure.slice(-50).reverse().map((x) => (
                <li key={x.id}>
                  <button type="button" disabled={!editHook} title="Open this QSO in the Log window to fill it in" onClick={() => (onClose(), editHook?.(x.id))}>
                    <b>{x.call}</b> {x.band} <span>{new Date(x.at).toISOString().slice(11, 16)}</span> <span>{missing(x.why)}</span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
        {why.size > 0 && (
          <div className="picker-section">
            <h3>Not counted ({s!.none.length})</h3>
            <ul className="score-why">
              {[...why].map(([w, k]) => (
                <li key={w}>
                  {k} QSO{k === 1 ? '' : 's'}: {w}
                </li>
              ))}
            </ul>
          </div>
        )}
        {s && (
          <div className="picker-section dim score-notes">
            {s.since !== null && <p>QSOs from {new Date(s.since).toISOString().slice(0, 10)} on; earlier ones in this logbook are another year’s.</p>}
            {s.rules.notes?.map((x) => <p key={x}>{x}</p>)}
            <p>
              By{' '}
              <a href={s.rules.source} target="_blank" rel="noopener noreferrer">
                the sponsor’s rules
              </a>
              . The sponsor’s own checking of the logs decides the final score.
            </p>
          </div>
        )}
      </section>
    </div>
  );
}

const missing = (why: string) => (/^(its|your) /.test(why) && !/isn’t known$/.test(why) ? `${why} is missing` : why);

/** The score a band a line (or a mode's, where multipliers count by mode). */
function Lines({ s }: { s: C.Score }) {
  if (!s.lines.length) return null;
  const kinds = s.rules.kinds;
  return (
    <div className="score-table">
      <table className="log-table">
        <thead>
          <tr>
            <th>{s.rules.per === 'mode' ? 'Mode' : 'Band'}</th>
            <th className="num">QSOs</th>
            <th className="num">Points</th>
            {kinds.map((k) => (
              <th key={k.id} className="num">
                {k.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {s.lines.map((l) => (
            <tr key={l.name}>
              <td>{l.name}</td>
              <td className="num">{l.qsos}</td>
              <td className="num">{n0(l.points)}</td>
              {kinds.map((k) => (
                <td key={k.id} className="num">
                  {l.mults[k.id] ?? 0}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
        <tfoot>
          <tr>
            <td>All</td>
            <td className="num">{s.qsos}</td>
            <td className="num">{n0(s.points)}</td>
            {kinds.map((k) => (
              <td key={k.id} className="num">
                {s.lines.reduce((a, l) => a + (l.mults[k.id] ?? 0), 0)}
              </td>
            ))}
          </tr>
        </tfoot>
      </table>
    </div>
  );
}

function Bands({ rows }: { rows: [string, number][] }) {
  return rows.length ? (
    <p className="score-bands">
      {rows.map(([b, n]) => (
        <span key={b}>
          {b} <b>{n}</b>
        </span>
      ))}
    </p>
  ) : null;
}

/** What working the call in the entry would be, in words. */
export function VerdictText({ v }: { v: C.Verdict }) {
  if (v.kind === 'dupe') return null; // (the entry says it, with when)
  if (v.kind === 'none') return <span className="log-bad">No credit: {v.why}</span>;
  const pts = `${v.points} point${v.points === 1 ? '' : 's'}`;
  if (v.kind === 'qso')
    return (
      <span>
        {v.points || !v.missing ? pts : 'Points not known yet'}, no new multiplier{v.missing ? ` that’s certain (${v.missing} would say)` : ''}
      </span>
    );
  const sure = v.mults.filter((m) => !m.guess);
  const maybe = v.mults.filter((m) => m.guess);
  return (
    <span className="score-mult">
      {sure.length > 0 && <b>NEW MULT: {sure.map((m) => m.text).join(', ')}</b>}
      {maybe.length > 0 && `${sure.length ? ', and' : 'New mult'} ${maybe.map((m) => m.text).join(', ')} if as expected`} · {pts}
    </span>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// A call history file

/** A logbook's call history: the file it has, another dropped or chosen (shown first: how many calls, and what the
 *  first of them would be expected to send), taken away. `given`: one dropped elsewhere. */
export function HistoryDialog({ book, given, onClose }: { book: LB.Book; given: File | null; onClose: () => void }) {
  const [file, setFile] = useState<{ name: string; text: string; h: H.History } | null>(null);
  const [over, setOver] = useState(false);
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ text: string; bad: boolean } | null>(null);
  const input = useRef<HTMLInputElement | null>(null);
  const has = CN.histOf(book);
  const readError = CN.useHist((s) => s.error);

  const take = async (f: File | null | undefined) => {
    if (!f) return;
    setMsg(null);
    const text = await f.text().catch(() => '');
    const h = H.parse(text);
    if (!h.calls.size) {
      setFile(null);
      setMsg({ text: `${f.name}: no calls in it. A call history file has a line a call, as K1ABC,Bob,,,05`, bad: true });
    } else setFile({ name: f.name, text, h });
  };
  useEffect(() => void take(given), [given]);
  const act = async (f: () => Promise<string>) => {
    setBusy(true);
    try {
      const text = await f();
      setFile(null);
      setMsg({ text, bad: false });
    } catch (e) {
      setMsg({ text: (e as Error).message, bad: true });
    } finally {
      setBusy(false);
    }
  };

  const rows = file ? preview(file.h, book.contest) : [];
  const withOne = file ? [...file.h.calls].filter(([c, r]) => H.expected(book.contest, r, cty.lookup(c))).length : 0;
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && onClose()} onKeyDown={(e) => e.key === 'Escape' && (e.stopPropagation(), onClose())}>
      <section className="picker hist" role="dialog" aria-label="Call history">
        <header>
          <h2>Call history of {book.name}</h2>
          <button className="btn" autoFocus onClick={onClose} aria-label="Close">
            ×
          </button>
        </header>
        <div className="picker-section">
          <p className="dim">What stations have sent before, so the entry can suggest it. N1MM Logger+’s text files; it stays a suggestion until you take it.</p>
          <div
            className={`hist-drop ${over ? 'over' : ''}`}
            onDragOver={(e) => (e.preventDefault(), setOver(true))}
            onDragLeave={() => setOver(false)}
            onDrop={(e) => {
              e.preventDefault();
              e.stopPropagation();
              setOver(false);
              void take(e.dataTransfer.files[0]);
            }}
          >
            {file ? (
              <>
                <p>
                  <b>{file.name}</b>: {n0(file.h.calls.size)} calls{file.h.skipped ? `, ${n0(file.h.skipped)} line${file.h.skipped === 1 ? '' : 's'} not read` : ''}
                </p>
                <p className={withOne ? '' : 'log-bad'}>{withOne ? `${n0(withOne)} of them with what ${book.contest || 'this contest'} sends, as:` : `None has what ${book.contest || 'this contest'} sends: is it another contest’s file?`}</p>
                {rows.length > 0 && (
                  <table className="log-table">
                    <tbody>
                      {rows.map((r) => (
                        <tr key={r.call}>
                          <td>{r.call}</td>
                          <td>{r.text}</td>
                          <td className="dim">{r.name}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
                <div className="picker-line">
                  <button
                    className="btn primary"
                    disabled={busy}
                    onClick={() => void act(async () => (await CN.putHistory(book, { name: file.name, text: file.text, calls: file.h.calls.size }), `${file.name} is in use: type a call and its exchange is suggested`))}
                  >
                    {has ? 'Use it instead' : 'Use it'}
                  </button>
                  <button className="btn" onClick={() => setFile(null)}>
                    Not this one
                  </button>
                </div>
              </>
            ) : (
              <>
                <p>{has ? `${has.file}: ${n0(has.calls)} calls, since ${new Date(has.at).toISOString().slice(0, 10)}` : 'None yet: drop a file here, or choose one'}</p>
                {has && readError && <p className="log-bad">It couldn’t be read: {readError}</p>}
                <div className="picker-line">
                  <button className="btn" onClick={() => input.current?.click()}>
                    {has ? 'Another file…' : 'Choose a file…'}
                  </button>
                  {has && (
                    <button className="btn" disabled={busy} onClick={() => void act(async () => (await CN.putHistory(book, null), 'No call history now'))}>
                      Take it away
                    </button>
                  )}
                </div>
              </>
            )}
            <input ref={input} type="file" accept=".txt,.csv,.ch,text/plain,text/csv" hidden onChange={(e) => (void take(e.target.files?.[0]), (e.target.value = ''))} />
          </div>
          <span role="status">{msg && <span className={msg.bad ? 'log-bad' : 'log-ok'}>{msg.text}</span>}</span>
        </div>
      </section>
    </div>
  );
}

/** The first few of a file that say something, as they'd be suggested. */
function preview(h: H.History, contest: string): { call: string; text: string; name: string }[] {
  const out = [];
  for (const [call, r] of h.calls) {
    const text = H.expected(contest, r, cty.lookup(call));
    if (text) out.push({ call, text, name: r.name ?? '' });
    if (out.length === 6) break;
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// The calendar

const two = (n: number) => String(n).padStart(2, '0');
const DAY = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
/** "Sat 26 Dec 15:00", in UTC or as this computer's clock has it; `day` false: the time alone. */
function clock(ms: number, local: boolean, day = true): string {
  const d = new Date(ms);
  const [w, dd, m, h, mi] = local ? [d.getDay(), d.getDate(), d.getMonth(), d.getHours(), d.getMinutes()] : [d.getUTCDay(), d.getUTCDate(), d.getUTCMonth(), d.getUTCHours(), d.getUTCMinutes()];
  return `${day ? `${DAY[w!]} ${dd} ${MON[m!]} ` : ''}${two(h!)}:${two(mi!)}`;
}
/** A span: its end's day only where it's another. */
export function spanText([a, b]: [number, number], local: boolean): string {
  const sameDay = clock(a, local).slice(0, -5) === clock(b, local).slice(0, -5);
  return `${clock(a, local)} – ${clock(b, local, !sameDay)}`;
}

function until(ms: number): string {
  const m = Math.max(1, Math.round(ms / 60_000));
  return m < 60 ? `${m} min` : m < 48 * 60 ? `${Math.round(m / 60)} h` : `${Math.round(m / 1440)} days`;
}

/** The contests on now and coming, a click from a logbook for one. */
export function CalendarDialog({ onSetUp, onClose }: { onSetUp: (b: LB.BookIn) => void; onClose: () => void }) {
  const [c, setC] = useState<cal.Calendar | null>(null);
  const [err, setErr] = useState('');
  const [ctyReady, setCtyReady] = useState(false);
  const now = useNow(30_000);
  const station = useStation();
  const books = LB.useLog((s) => s.books);
  const load = () => {
    setErr('');
    cal.load().then(setC, (e) => setErr((e as Error).message));
  };
  useEffect(() => {
    load();
    return cty.onReady(() => setCtyReady(true));
  }, []);
  const me = ctyReady && station.call ? C.meOf(station.call, station.locator, '', cty.lookup) : null;
  // (one whose times can't be read goes last, as the calendar wrote them)
  const rows = (c?.items ?? [])
    .map((i) => ({ i, spans: cal.spans(i.when, now) }))
    .filter((r) => !r.spans.length || r.spans.at(-1)![1] > now)
    .sort((a, b) => (a.spans[0]?.[0] ?? Infinity) - (b.spans[0]?.[0] ?? Infinity));
  const on = rows.filter((r) => r.spans.some(([a, b]) => a <= now && now < b));
  const next = rows.filter((r) => !on.includes(r));
  const row = ({ i, spans }: (typeof rows)[number]) => {
    const { id } = cal.idOf(i.name);
    const start = spans[0]?.[0] ?? now;
    const b = cal.bookFor(i.name, start, me);
    const mine = books.find((x) => x.name === b.name && LB.forSession(x, station.call));
    const here = spans.find(([, e]) => e > now);
    return (
      <li key={i.link + i.when}>
        <div className="cal-what">
          <b>{i.name}</b>
          {C.rulesOf(id) && (
            <span className="cal-score" title="Its score is counted as you log">
              scored
            </span>
          )}
          {here && <span className="cal-when">{here[0] <= now ? `ends in ${until(here[1] - now)}` : `in ${until(here[0] - now)}`}</span>}
        </div>
        <div className="cal-times">
          {spans.length ? (
            spans.map((s) => (
              <span key={s[0]}>
                {spanText(s, false)} UTC
                {/* (where the clocks here are UTC's, once will do) */}
                {spanText(s, true) !== spanText(s, false) && <span className="dim"> ({spanText(s, true)} local)</span>}
              </span>
            ))
          ) : (
            <span>{i.when}</span>
          )}
        </div>
        <div className="cal-acts">
          {mine ? (
            <button className="btn" title={`Log into ${mine.name}`} onClick={() => (LB.setActive(mine.id), onClose())}>
              Log into it
            </button>
          ) : (
            <button className="btn" title="A logbook for this contest, its settings filled in for you to check" onClick={() => onSetUp(b)}>
              Set up a log
            </button>
          )}
          <a className="btn" href={i.link} target="_blank" rel="noopener noreferrer" title="Its details in the calendar: exchange, rules, where to send the log">
            Details
          </a>
        </div>
      </li>
    );
  };
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && onClose()} onKeyDown={(e) => e.key === 'Escape' && (e.stopPropagation(), onClose())}>
      <section className="picker cal" role="dialog" aria-label="Contests">
        <header>
          <h2>Contests this week</h2>
          <button className="btn" autoFocus onClick={onClose} aria-label="Close">
            ×
          </button>
        </header>
        {!c && !err && <p className="picker-empty">Fetching the calendar…</p>}
        {(err || (c && !c.items.length)) && (
          <div className="picker-error">
            <p>The calendar couldn’t be fetched: {err || c?.error || 'it’s empty'}.</p>
            <button className="btn" onClick={load}>
              Try again
            </button>
          </div>
        )}
        {on.length > 0 && (
          <div className="picker-section">
            <h3>On now</h3>
            <ul className="cal-list">{on.map(row)}</ul>
          </div>
        )}
        {next.length > 0 && (
          <div className="picker-section">
            <h3>Coming</h3>
            <ul className="cal-list">{next.map(row)}</ul>
          </div>
        )}
        {c && c.items.length > 0 && !rows.length && <p className="picker-empty">Nothing more in the calendar as it was fetched.</p>}
        <p className="cal-src dim">
          From the{' '}
          <a href={cal.SITE} target="_blank" rel="noopener noreferrer">
            {cal.SOURCE}
          </a>
          {c?.at_ms ? `, fetched ${clock(c.at_ms, false)} UTC` : ''}
          {c?.error && c.items.length ? ` (not since: ${c.error})` : ''}. Check the times on the sponsor’s page.
        </p>
      </section>
    </div>
  );
}
