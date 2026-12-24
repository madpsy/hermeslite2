// The candidates (engine/candidates.ts): who to call, from what a decoder heard lately and what PSK Reporter says of my
// signal. A hook for the list, and its table: the decoder window's popup and the Run window show it.

import { useEffect, useState, useSyncExternalStore } from 'react';
import { NO_PACE } from '../engine/pace';
import * as cand from '../engine/candidates';
import * as never from '../engine/never';
import * as gridfill from '../engine/gridfill';
import * as grids from '../engine/grids';
import * as H from '../engine/hearing';
import * as host from '../engine/decoders/host';
import * as LB from '../engine/logbook';
import * as qrz from '../engine/qrz';
import type { FtDecode, FtState } from '../engine/decoders/ft';
import type * as ftqso from '../engine/ftqso';
import { baseCallsign, modsOf, senderOf } from '../engine/ftseq';
import { agoText, FtMark, HearsMark, LotwMark, PathCells, stationMenu } from './FtCells';
import { useRowMenu } from './RowMenu';

const NONE: FtState = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false };
const noSub = () => () => {};

/** A receiver's FT decoder's state (its decodes), following it as decoders come and go. */
export function useFtState(rx: number): FtState {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  const inst = host.instance(rx);
  return useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? (() => NONE));
}

export interface Candidates {
  /** Ranked (see candidatesOf). */
  list: cand.Cand<FtDecode>[];
  /** Calling CQ or free, hearing me, not ignored. */
  ready: number;
  evFor: (call: string) => cand.Evidence;
  newsFor: (call: string, message: string) => Set<cand.New>;
  prio: cand.New[];
  ignored: Record<string, cand.Ignored>;
  feed: H.Status;
}

/** The candidates in `decodes` (oldest first) on `band` in `mode` ("FT8"): not worked there, passing `place` (a
 * window's countries), heard in the last `listMs`; ranked by the hunt's priority (`q`'s). The stations in it are asked about at PSK Reporter
 * (whether they report) and, if set, their locators looked up. */
export function useCandidates(decodes: readonly FtDecode[], band: string, mode: string, me: string, q: ftqso.FtQso | null, now: number, place: (call: string) => boolean = () => true, listMs = cand.LIST_MS): Candidates {
  const spots = H.useHearing((x) => x.spots);
  const info = H.useHearing((x) => x.info);
  const feed = H.useHearing((x) => x.status);
  const ignored = cand.useIgnore((x) => x.ignored);
  const neverList = never.useNever((x) => x.list);
  const evFor = (call: string) => cand.evidenceOf(call, band, mode, Date.now(), spots, cand.reporterIn(call, info), cand.oversOn(band, mode));
  const mine = me ? [me, baseCallsign(me)] : [];
  const worked = cand.workedOn(band);
  const prio = cand.priorityOf(q?.seq.s.huntPriority ?? '');
  const newsFor = (call: string, message: string) => cand.newsOf(call, senderOf(message).grid, worked);
  const list = cand.candidatesOf(
    decodes,
    now - listMs,
    mine,
    evFor,
    (call) => {
      const m = LB.markNow(call, band, mode);
      return m === 'dupe' || m === 'b4' || !place(call);
    },
    (call, message) => cand.tierOf(newsFor(call, message), prio),
    (q?.seq.s.huntBy ?? 'hears') === 'hears',
  );
  const ready = list.filter((c) => cand.ready(c) && !(baseCallsign(c.call) in ignored) && !never.matchIn(neverList, c.call)).length;
  const n = decodes.length;
  const qrzGrids = !!q?.seq.s.qrzGrids;
  useEffect(() => {
    const since = Date.now() - listMs;
    const calls = new Set<string>();
    for (let i = decodes.length - 1; i >= 0 && decodes[i]!.periodMs >= since; i--) {
      const x = cand.doingOf(decodes[i]!.message, mine);
      if (x) calls.add(baseCallsign(x.call));
    }
    H.askAbout([...calls]);
    if (qrzGrids) gridfill.want([...calls].filter((c) => !grids.gridOf(c)));
  }, [n, qrzGrids]);
  return { list, ready, evFor, newsFor, prio, ignored, feed };
}

const DOING_TEXT: Record<cand.Doing, [string, string]> = {
  me: ['me', 'Calling me'],
  cq: ['CQ', 'Calling CQ'],
  free: ['73', 'Just finished a QSO: free next'],
  busy: ['QSO', 'In a QSO with another station'],
};
const NEW_SHORT: Record<cand.New, string> = { cont: 'CONT', dxcc: 'DXCC', grid: 'SQ' };

/** The candidates as a table: double-click answers (as in the decoder's lists), a click looks the call up. */
export function CandidateTable({ c, q, at, now, hearsOnly }: { c: Candidates; q: ftqso.FtQso; at: { band: string; mode: string }; now: number; hearsOnly: boolean }) {
  const rowMenu = useRowMenu();
  const rows = hearsOnly ? c.list.filter((x) => x.ev.kind === 'hears') : c.list;
  return (
    <>
      <table className="cand-table">
        <thead>
          <tr>
            <th title="What it's doing, by its latest message">Now</th>
            <th>Call</th>
            <th title={`New on ${at.band} to the logbook: a continent, a country, a square (the hunt's priority: ${c.prio.map((p) => cand.NEW_TEXT[p]).join(', ') || 'none'})`}>New</th>
            <th className="num" title="My report of it, dB">I hear</th>
            <th title="Its report of me, dB (PSK Reporter, the last 20 min); ✗: it reports, and hasn't reported me">Hears me</th>
            <th className="num">km</th>
            <th className="num">°</th>
            <th></th>
            <th>Country</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((x) => {
            const news = c.newsFor(x.call, x.d.message);
            const top = (['cont', 'dxcc', 'grid'] as const).find((n) => news.has(n));
            const ign = c.ignored[baseCallsign(x.call)];
            return (
              <tr
                key={x.call}
                className={`dc-${x.doing} ev-${x.ev.kind} ${ign ? 'ign' : ''}`}
                {...rowMenu.on(x.call, () => stationMenu(x.call, () => void q.doubleClick(x.d, [])))}
                title={`Double-click: answer ${x.call} (Shift: Tx frequency too, Ctrl: both, Alt: without Enable Tx). Heard ${agoText(Math.max(0, now - x.d.periodMs))} ago: ${x.d.message}`}
                onClick={() => qrz.clicked(x.call)}
                onDoubleClick={(e) => {
                  e.preventDefault();
                  void q.doubleClick(x.d, modsOf(e));
                }}
              >
                <td>
                  <span className={`dc dc-${x.doing}`} title={DOING_TEXT[x.doing][1]}>
                    {DOING_TEXT[x.doing][0]}
                  </span>
                </td>
                <td className="dec-cand-call">
                  {x.call}
                  <FtMark message={x.d.message} at={at} />
                  <LotwMark call={x.call} />
                  {ign && (
                    <span className="wk wk-other" title={`Ignored by the hunt since ${new Date(ign.at).toISOString().slice(11, 16)} UTC: heard me, never answered (${ign.n} attempts). Take it off in the Run window`}>
                      IGN
                    </span>
                  )}
                </td>
                <td>
                  {top && (
                    <span className={`nw nw-${top}`} title={[...news].map((n) => cand.NEW_TEXT[n]).join(', ')}>
                      {NEW_SHORT[top]}
                    </span>
                  )}
                </td>
                <td className="num">{x.d.snr}</td>
                <td>
                  <HearsMark ev={x.ev} call={x.call} />
                </td>
                <PathCells message={x.d.message} />
              </tr>
            );
          })}
        </tbody>
      </table>
      {rowMenu.menu}
      {!rows.length && <div className="dec-cand-none">{hearsOnly ? 'Nobody heard lately has reported hearing me.' : 'Nobody heard lately who isn’t worked here.'}</div>}
    </>
  );
}

/** The decoder window's popup of them. */
export function CandidatesPopup({ c, q, at, now, onClose }: { c: Candidates; q: ftqso.FtQso; at: { band: string; mode: string }; now: number; onClose: () => void }) {
  const [hearsOnly, setHearsOnly] = useState(false);
  return (
    <div className="dec-cand" role="dialog" aria-label="Candidates">
      <div className="dec-cand-head">
        <b>Candidates</b>
        <span className="dec-cand-sub">
          {at.band} {at.mode} · heard in the last 2 min, not worked here{c.feed === 'live' ? '' : c.feed === 'off' ? ' · no callsign: who hears me not known' : ` · PSK Reporter ${c.feed}`}
        </span>
        <label className="dec-check">
          <input type="checkbox" checked={hearsOnly} onChange={(e) => setHearsOnly(e.target.checked)} />
          Hearing me only
        </label>
        <button className="btn" aria-label="Close" onClick={onClose}>
          ✕
        </button>
      </div>
      <div className="dec-cand-list">
        <CandidateTable c={c} q={q} at={at} now={now} hearsOnly={hearsOnly} />
      </div>
    </div>
  );
}
