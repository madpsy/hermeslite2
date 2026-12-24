// The Awards page of the log's analytics: what to have confirmed next (the QSOs that would add something, the
// likeliest way for each, and what stands in it), then how far along each award is; and, for a QSO being edited, why
// it isn't confirmed.

import { Fragment, useEffect, useMemo, useState } from 'react';
import * as A from '../engine/awards';
import * as B from '../engine/logbatch';
import * as LB from '../engine/logbook';
import type { Q } from '../engine/logstats';
import * as LU from '../engine/lotwusers';
import * as P from '../engine/prefs';
import * as U from '../engine/uploads';
import * as W from '../engine/whynot';
import { CallFlag } from './CallFlag';
import { Card, fmt, Meter } from './LogCharts';

const SHOWN = 12;
/** A sentence ended (one that ends in a button's name, “Uploads…”, is already). */
const stop = (s: string) => (s.endsWith('…') ? s : `${s}.`);

/** What's asked of the server for it: the confirmations that fitted nothing, and where this logbook sends. */
function useKnown(book: number, version: number): { unmatched: B.Unmatched[]; sends: Partial<Record<U.Svc, boolean>> | undefined } {
  const [unmatched, setUnmatched] = useState<B.Unmatched[]>([]);
  const [sends, setSends] = useState<Partial<Record<U.Svc, boolean>> | undefined>(undefined);
  useEffect(() => {
    let gone = false;
    void B.unmatched().then((u) => !gone && setUnmatched(u), () => {});
    void U.load(book).then(
      (v) => !gone && setSends(Object.fromEntries(U.SERVICES.map((s) => [s.key, !!v.services[s.key]?.config.enabled]))),
      () => {},
    );
    return () => void (gone = true);
  }, [book, version]);
  return { unmatched, sends };
}

export function NextToConfirm({ book, all, qs, rows, onUploads, onEdit }: { book: LB.Book; all: Q[]; qs: Q[]; rows: LB.QsoRow[]; onUploads: () => void; onEdit: (r: LB.QsoRow) => void }) {
  const [only, setOnly] = useState(() => P.get('awardNext'));
  const [more, setMore] = useState(SHOWN);
  const version = LB.useLog((s) => s.version);
  const known = useKnown(book.id, version);
  const users = LU.useLotwUsers((s) => s.users);
  const has = A.AWARDS.filter((d) => qs.some((q) => d.item(q) !== null));
  const award = has.some((d) => d.id === only) ? only : '';
  const by = A.AWARDS.find((d) => d.id === award)?.by ?? ['lotw', 'card'];
  // (who uses LoTW asked for those that would matter, whoever they are; then ordered by it)
  const wanted = useMemo(() => A.whatNext(all, qs, award || null, () => 0, 400), [all, qs, award]);
  useEffect(() => wanted.forEach((n) => LU.want(n.q.call)), [wanted]);
  const next = useMemo(() => A.whatNext(all, qs, award || null, (q) => W.likely(q.t, users[q.call])), [all, qs, award, users]);
  const byId = useMemo(() => new Map(rows.map((r) => [r.id, r])), [rows]);
  const put = (v: string) => (P.put('awardNext', v), setOnly(v), setMore(SHOWN));
  const list = next.flatMap((n) => {
    const row = byId.get(n.q.id);
    if (!row) return [];
    return [{ n, row, way: W.bestWay({ fields: row.fields, up: row.up, lotwLast: users[n.q.call], unmatched: known.unmatched, sends: known.sends }, by) }];
  });
  const what = (g: A.Gain[]) => {
    const s = g.map((x) => x.text);
    return s.length > 3 ? `${s.slice(0, 3).join(' · ')} +${s.length - 3}` : s.join(' · ');
  };
  return (
    <Card
      title="What to confirm next"
      note="QSOs that would add something new to an award if they were confirmed, the most first, and the likeliest way for each."
      wide
      png={false}
      table={{ head: ['Call', 'UTC', 'Band', 'Mode', 'Adds', 'Best by', 'Why it isn’t', 'What to do'], rows: list.map(({ n, way }) => [n.q.call, new Date(n.q.t).toISOString().slice(0, 16).replace('T', ' '), n.q.band, n.q.mode, n.gains.map((g) => g.text).join(' · '), way?.name ?? '', way?.why ?? '', way?.todo ?? '']) }}
      empty={!list.length && (all.length ? 'Nothing: every award’s items worked are confirmed.' : 'No QSOs yet.')}
      tools={
        <label className="ls-f ls-f-in">
          <span className="st-l">For</span>
          <select value={award} onChange={(e) => put(e.target.value)}>
            <option value="">Every award</option>
            {has.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name}
              </option>
            ))}
          </select>
        </label>
      }
    >
      <ul className="log-next">
        {list.slice(0, more).map(({ n, row, way }) => (
          <li key={n.q.id}>
            <button type="button" className="log-next-q" title="Open this QSO" onClick={() => onEdit(row)}>
              <span>
                <CallFlag call={n.q.call} />
                <b>{n.q.call}</b>
              </span>
              <span className="dim">
                {new Date(n.q.t).toISOString().slice(0, 10)} {n.q.band} {n.q.mode}
              </span>
            </button>
            <span className="log-next-adds" title={n.gains.map((g) => g.text).join('\n')}>
              {what(n.gains)}
            </span>
            {way && (
              <span className="log-next-way">
                <b>{way.name}</b> {way.why}. <span className="log-next-todo">{stop(way.todo)}</span>
              </span>
            )}
            {way?.uploads ? (
              <button type="button" className="btn" onClick={onUploads}>
                Uploads…
              </button>
            ) : way?.card ? (
              <button type="button" className="btn" onClick={() => void B.markCard(row.id, way.card!)}>
                {B.CARD[way.card]}
              </button>
            ) : (
              <button type="button" className="btn" onClick={() => onEdit(row)}>
                Open
              </button>
            )}
          </li>
        ))}
      </ul>
      {list.length > more && (
        <button type="button" className="btn log-more" onClick={() => setMore(more + 50)}>
          More ({fmt(list.length - more)})
        </button>
      )}
    </Card>
  );
}

export function Progress({ qs }: { qs: Q[] }) {
  const [open, setOpen] = useState<string | null>(null);
  const aw = useMemo(() => A.awards(qs), [qs]);
  const anyConf = qs.some((q) => q.confirmed || q.clublog);
  const left = useMemo(() => (open ? A.notWorked(open, qs) : null), [open, qs]);
  return (
    <Card
      title="Progress"
      note={`${anyConf ? 'Worked (the bar), and confirmed as each award takes it (the darker part).' : 'Worked. Confirmations show here when the QSOs record them.'} Choose one for its rule and what’s left.`}
      wide
      png={false}
      table={{ head: ['Award', 'What', 'Worked', 'Confirmed', 'Of'], rows: aw.map((a) => [a.name, a.what, a.worked, a.confirmed, a.of || '']), num: [2, 3, 4] }}
    >
      <div className="ls-meters">
        {aw.map((a) => (
          <Fragment key={a.id}>
            <button type="button" className={`log-award ${open === a.id ? 'on' : ''}`} aria-expanded={open === a.id} onClick={() => setOpen(open === a.id ? null : a.id)}>
              <Meter {...a} showConfirmed={anyConf} />
            </button>
            {open === a.id && (
              <div className="log-award-more">
                <p>
                  {a.rule}
                  {a.id === 'wae' && ` Band points: ${fmt(A.waePoints(qs))} worked, ${fmt(A.waePoints(qs, true))} confirmed.`}
                </p>
                {left && <p>{left.length ? `Not worked: ${left.join(', ')}` : 'All worked.'}</p>}
              </div>
            )}
          </Fragment>
        ))}
      </div>
    </Card>
  );
}

/** A card marked in the entry, with the rest of the edit (saved with it). */
function MarkCard({ which }: { which: 'sent' | 'received' }) {
  const f = LB.useLog((s) => s.draft.f);
  const set = B.cardFields(which);
  if (Object.keys(set).every((k) => f[k])) return <span className="log-ok"> Marked: Save keeps it</span>;
  return (
    <button type="button" className="btn" onClick={() => Object.entries(set).forEach(([k, v]) => LB.setField(k, v))}>
      {B.CARD[which]}
    </button>
  );
}

/** Why the QSO being edited isn't confirmed, and what to do: under the entry. */
export function WhyNot({ row, onUploads }: { row: LB.QsoRow; onUploads: () => void }) {
  const version = LB.useLog((s) => s.version);
  const known = useKnown(row.book, version);
  const user = LU.useLotwUser(row.fields.CALL ?? '');
  const by = U.CONFIRMS.filter((c) => U.confirmed(row.fields[c.rcvd]));
  const why = W.whyNot({ fields: row.fields, up: row.up, lotwLast: user, unmatched: known.unmatched, sends: known.sends });
  const done = by.length ? `Confirmed: ${by.map((c) => `${c.name}${row.fields[c.date] ? ` ${U.adifDate(row.fields[c.date])}` : ''}`).join(', ')}` : '';
  // (confirmed as the awards take it: the rest is of no matter)
  if (by.some((c) => c.name === 'LoTW' || c.name === 'QSL card')) return <div className="log-why log-ok">✓ {done}</div>;
  return (
    <details className="log-why" open>
      <summary>{done ? `${done}; not by LoTW or a card, which most awards take` : 'Not confirmed'}</summary>
      <ul>
        {why.map((r) => (
          <li key={r.service}>
            <b>{r.name}</b> {r.why}. <span className="log-next-todo">{stop(r.todo)}</span>
            {r.uploads && (
              <button type="button" className="btn" onClick={onUploads}>
                Uploads…
              </button>
            )}
            {r.card && <MarkCard which={r.card} />}
          </li>
        ))}
      </ul>
    </details>
  );
}
