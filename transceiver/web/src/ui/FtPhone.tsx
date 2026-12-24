// FT8, FT4, FT2 and FST4 on a phone: the waterfall, the decodes as rows for a finger, and what's transmitted at the foot, in reach
// of a thumb. A tap on a decode only shows its station, with Answer beside it: a finger scrolling the list can't put it
// on the air. CQ, Enable Tx and Halt stay where they are. Everything else the desktop's window has (DecoderWindow.tsx)
// is in the two sheets: ⋯ for the decoder's, Tx… for the messages and the sequencing (the same controls, FtTx.tsx).

import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import * as cty from '../engine/cty';
import * as D from '../engine/decoders/spec';
import type { FtDecode, FtState } from '../engine/decoders/ft';
import { withFox } from '../engine/decoders/sfox';
import * as G from '../engine/digi';
import * as ftfilter from '../engine/ftfilter';
import type { FtQso, TxLine } from '../engine/ftqso';
import { baseCallsign, senderOf } from '../engine/ftseq';
import * as grids from '../engine/grids';
import * as H from '../engine/hearing';
import * as LF from '../engine/logfields';
import { fromStation } from '../engine/maidenhead';
import { NO_PACE, paceText } from '../engine/pace';
import * as P from '../engine/prefs';
import { useStation } from '../engine/station';
import * as digilink from '../engine/digilink';
import { Marked } from './Marked';
import * as vfo from '../engine/vfo';
import { useStore } from '../store';
import { Mode } from '../wire/gen/control_pb';
import type * as cand from '../engine/candidates';
import { useCandidates } from './Candidates';
import { hhmmss, useInstance } from './DecoderWindow';
import * as decwin from './decwin';
import { DigiHead, Drawer } from './Digital';
import { agoText, FtMark, HearsMark, LotwMark, NeverButton, RowHears, stationMenu } from './FtCells';
import { openQsos } from './FtQsos';
import { FtTx, LogDialog, PROGRESS, useDataReady } from './FtTx';
import { FtWaterfall } from './FtWaterfall';
import { openLog } from './Logbook';
import { PlaceFilters } from './PlaceFilters';
import { openLookup } from './Qrz';
import { ReportChecks } from './ReportChecks';
import { FtFiles } from './FtFiles';
import { useRowMenu } from './RowMenu';
import { openRun } from './RunWindow';

const NONE: FtState = { status: 'loading', decodes: [], last: null, decoding: null, pace: NO_PACE, stamped: false };
const noSub = () => () => {};
const noGet = () => NONE;
/** At most this many decodes in the list (the newest). */
const ROWS = 200;

const LISTS: Record<G.FtList, string> = { all: 'All', cq: 'CQ', qso: 'QSO', who: 'Who’s free', hears: 'Hears me' };
/** Who hears me: over this long (receivers send PSK Reporter what they heard every few minutes). */
const HEARS_MS = 30 * 60_000;

export function FtPhone({ rx, spec }: { rx: number; spec: D.FtSpec }) {
  const mode = spec.opts.mode;
  const name = D.MODE_NAME[mode];
  const params = useStore((s) => s.receivers[rx]?.params);
  const dial = vfo.rxHz(params);
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const flt = useSyncExternalStore(ftfilter.onFilter, () => ftfilter.filterOf(rx));
  const me = useStation().call;
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const q = useMemo(() => decwin.ftQsoOf(rx), [rx, mode]);
  useSyncExternalStore(q?.subscribe ?? noSub, q?.getVersion ?? (() => 0));
  const [list, setList] = useState<G.FtList>(() => P.get('digiList'));
  const [picked, setPicked] = useState<FtDecode | null>(null);
  const [sheet, setSheet] = useState<'more' | 'tx' | 'files' | null>(null);
  const [tap, setTap] = useState<'rx' | 'tx'>('rx');
  const [ctyIn, setCtyIn] = useState(false);
  useEffect(() => {
    const stop = cty.onReady(() => setCtyIn(true));
    return () => void stop();
  }, []);
  // (what's shown ages: who was heard lately, and the badges' "ago")
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 5000);
    return () => window.clearInterval(t);
  }, []);

  const band = LF.bandOf(dial);
  // (Hound: a SuperFox's messages too, from the decoder beside)
  const foxDecodes = q?.fox?.get().decodes;
  const decodes = useMemo(() => withFox(st.decodes, foxDecodes), [st.decodes, foxDecodes]);
  const rows = useMemo(
    () =>
      decodes.filter((d) =>
        (!q || q.shows(d)) &&
        ftfilter.passes(flt, d.message, () => {
          const c = senderOf(d.message).call;
          return c ? cty.lookup(c) : null;
        }, me),
      ),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [decodes, flt, ctyIn, me, q?.hound, q?.seq.s.houndRxAll],
  );
  const cands = useCandidates(st.decodes, band, name, me, q, now, (call) => ftfilter.placePasses(flt, cty.lookup(call)), D.recentMs(mode));
  // Who hears me on this band, by PSK Reporter (my own reports left out), the newest first.
  const spots = H.useHearing((s) => s.spots);
  const myCall = H.useHearing((s) => s.call);
  const hearers = useMemo(
    () => H.hearers(spots, { band, modes: 'ft', sinceMs: now - HEARS_MS, ok: (call) => !H.isMine(call, myCall) }),
    [spots, band, now, myCall],
  );
  const show = (l: G.FtList) => {
    setList(l);
    P.put('digiList', l);
  };

  const warn: string[] = [];
  if (params && params.mode !== Mode.USB) warn.push('not USB');
  if (params && ((params.lowHz ?? 0) > D.SEARCH[0] + 100 || (params.highHz ?? 0) < D.SEARCH[1] - 200)) warn.push('a narrow filter');
  if (params?.nr?.enabled) warn.push('NR on');
  const slow = paceText(st.pace, name, D.PERIOD_MS[mode], spec.opts.depth);
  const at = { band, mode: name };
  const dx = q?.seq.dxCall ?? '';

  return (
    <>
      <DigiHead rx={rx} spec={spec} more={sheet === 'more'} onMore={() => setSheet(sheet === 'more' ? null : 'more')} tune={(hz) => (q ? q.whenOff(() => decwin.tuneToDial(rx, hz)) : decwin.tuneToDial(rx, hz))} />
      {warn.length > 0 && (
        <div className="dec-warn" role="status">
          <span>
            {name} doesn’t decode well with {warn.join(', ')}
          </span>
          <button type="button" className="btn" onClick={() => decwin.fixReceiver(rx)}>
            Fix
          </button>
        </div>
      )}
      {st.status === 'error' && <div className="dec-warn">The decoder failed: {st.error ?? 'unknown'}</div>}
      {slow && (
        <div className="dec-warn" role="status">
          <span>{slow}</span>
          {spec.opts.depth > 1 && (
            <button type="button" className="btn" onClick={() => setDepth(rx, spec.opts.depth - 1)}>
              Depth {spec.opts.depth - 1}
            </button>
          )}
        </div>
      )}
      {q && (
        <div className="ftp-wf">
          <FtWaterfall rx={rx} inst={inst} q={q} mode={mode} tap={tap} />
          <button type="button" className={`ftp-tap ${tap}`} aria-label={`A tap on the waterfall sets ${tap === 'rx' ? 'Rx' : 'Tx'}: change`} onClick={() => setTap(tap === 'rx' ? 'tx' : 'rx')}>
            Tap: {tap === 'rx' ? 'Rx' : 'Tx'}
          </button>
        </div>
      )}
      <div className="ftp-lists" role="tablist" aria-label="Decodes">
        {G.FT_LISTS.map((l) => (
          <button key={l} type="button" role="tab" aria-selected={l === list} className={l === list ? 'on' : ''} onClick={() => show(l)}>
            {LISTS[l]}
            {l === 'who' && cands.ready > 0 && <i>{cands.ready}</i>}
            {l === 'hears' && hearers.length > 0 && <i>{hearers.length}</i>}
          </button>
        ))}
      </div>
      {list === 'who' ? (
        <WhoList minutes={D.recentMs(mode) / 60_000} c={cands} at={at} picked={picked} onPick={setPicked} />
      ) : list === 'hears' ? (
        <HearsList
          list={hearers}
          band={band}
          now={now}
          feed={cands.feed}
          heard={G.latestBy(st.decodes, now - D.recentMs(mode))}
          picked={picked}
          onPick={setPicked}
          onMap={() => {
            P.put('ftQsoView', 'hearing');
            openQsos(rx);
          }}
        />
      ) : (
        <Decodes rows={rows} sent={q?.txLines ?? []} list={list} mine={q?.rxIds ?? new Set()} st={st} me={me} dx={dx} at={at} evFor={cands.evFor} picked={picked} onPick={setPicked} filtered={rows.length < decodes.length} />
      )}
      {picked && <Station d={picked} at={at} ev={cands.evFor(senderOf(picked.message).call ?? '')} q={q} onClose={() => setPicked(null)} />}
      {q && <TxDock q={q} onMore={() => setSheet('tx')} />}
      {q?.logAsk && (
        <div className="ftp-log">
          <LogDialog q={q} />
        </div>
      )}
      {sheet === 'tx' && q && (
        <Drawer title="Messages and sequencing" onClose={() => setSheet(null)}>
          <FtTx q={q} log={false} />
        </Drawer>
      )}
      {sheet === 'files' && (
        <Drawer title="Keep files" onClose={() => setSheet(null)}>
          <FtFiles />
        </Drawer>
      )}
      {sheet === 'more' && (
        <Drawer title={`${name} settings`} onClose={() => setSheet(null)}>
          <div className="digi-acts">
            {([['QSOs & map', () => openQsos(rx)], ['Run', () => openRun(rx)], ['Log', openLog], ['Keep files', () => setSheet('files')], ['Clear the list', () => digilink.clear(rx, inst)]] as const).map(([t, f]) => (
              <button
                key={t}
                type="button"
                className="btn"
                onClick={() => {
                  setSheet(null);
                  f();
                }}
              >
                {t}
              </button>
            ))}
          </div>
          {D.isFst4(mode) && (
            <div className="digi-set">
              <span>Period, seconds</span>
              <div className="seg" role="radiogroup" aria-label="Period, seconds">
                {D.FST4_PERIODS.map((p) => (
                  <button key={p} type="button" role="radio" aria-checked={D.fst4Period(mode) === p} className={D.fst4Period(mode) === p ? 'on' : ''} onClick={() => decwin.setPeriod(rx, p)}>
                    {p}
                  </button>
                ))}
              </div>
            </div>
          )}
          <div className="digi-set">
            <span>Decoding depth</span>
            <div className="seg" role="radiogroup" aria-label="Decoding depth">
              {[1, 2, 3].map((n) => (
                <button key={n} type="button" role="radio" aria-checked={spec.opts.depth === n} className={spec.opts.depth === n ? 'on' : ''} onClick={() => setDepth(rx, n)}>
                  {n === 1 ? '1 · fast' : n === 3 ? '3 · most' : n}
                </button>
              ))}
            </div>
          </div>
          <div className="digi-set">
            <span>Only show</span>
            <input type="search" placeholder="A call, a grid…" aria-label="Filter" value={flt.text} onChange={(e) => ftfilter.setFilter(rx, { ...ftfilter.filterOf(rx), text: e.target.value })} />
          </div>
          <div className="digi-set wrap">
            <PlaceFilters f={flt} onChange={(f) => ftfilter.setFilter(rx, f)} />
          </div>
          <div className="digi-set wrap">
            <label className="dec-check">
              <input type="checkbox" checked={spec.lossless} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
              Lossless audio (about 190 kb/s)
            </label>
            <ReportChecks rx={rx} spec={spec} />
          </div>
        </Drawer>
      )}
    </>
  );
}

const setDepth = (rx: number, depth: number) => decwin.update(rx, (s) => (s.kind === 'ft' ? { ...s, opts: { ...s.opts, depth } } : s));

type At = { band: string; mode: string };

/** The sender's flag and how far it is. */
function Far({ call }: { call: string | null | undefined }) {
  const e = call ? cty.lookup(call) : null;
  const p = call ? grids.pathTo(call) : null;
  return (
    <span className="ftp-far">
      {p && <i>{Math.round(p.km).toLocaleString('en')}</i>}
      {e && (cty.flag(e.iso2) || e.prefix)}
    </span>
  );
}

function Decodes({
  rows,
  sent,
  list,
  mine,
  st,
  me,
  dx,
  at,
  evFor,
  picked,
  onPick,
  filtered,
}: {
  rows: FtDecode[];
  sent: TxLine[];
  list: G.FtList;
  mine: ReadonlySet<number>;
  st: FtState;
  me: string;
  dx: string;
  at: At;
  evFor: (call: string) => cand.Evidence;
  picked: FtDecode | null;
  onPick: (d: FtDecode | null) => void;
  filtered: boolean;
}) {
  const rowMenu = useRowMenu();
  const cycles = G.cycles(rows, sent, list, mine, ROWS, me);
  const box = useRef<HTMLDivElement>(null);
  const height = useRef(0);
  const [follow, setFollow] = useState(true);
  const top = cycles.length ? `${cycles[0]!.periodMs}:${cycles[0]!.heard.length}:${cycles[0]!.sent.length}:${rows.length}` : '';
  // The newest stays in view at the top; scrolled down, what's in view stays put as more comes over it.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    if (follow) el.scrollTop = 0;
    else el.scrollTop += el.scrollHeight - height.current;
    height.current = el.scrollHeight;
  }, [top, follow, list]);
  return (
    <div className="ftp-listbox">
      <div
        className="ftp-list"
        ref={box}
        onScroll={(e) => {
          const t = e.currentTarget.scrollTop < 24;
          if (t !== follow) setFollow(t);
        }}
      >
        {cycles.map((c) => (
          <section key={c.periodMs}>
            <h4>
              {hhmmss(c.periodMs).replace(/(..)(..)(..)/, '$1:$2:$3')}
              <span>{c.heard.length || ''}</span>
            </h4>
            {c.sent.map((t) => (
              <div key={`t${t.periodMs}`} className="ftp-row tx">
                <span className="ftp-db">Tx</span>
                <span className="ftp-msg">{t.message}</span>
              </div>
            ))}
            {c.heard.map((d) => {
              const call = senderOf(d.message).call;
              return (
                <button key={d.id} type="button" className={`ftp-row ${G.kindOf(d.message, me, dx)} ${picked?.id === d.id ? 'picked' : ''}`} onClick={() => onPick(picked?.id === d.id ? null : d)} {...rowMenu.on(call, () => stationMenu(call))}>
                  <span className="ftp-db">{d.snr}</span>
                  <span className="ftp-msg">
                    <Marked d={d} />
                    {d.lowConfidence ? ' ?' : ''}
                  </span>
                  <FtMark message={d.message} at={at} />
                  <RowHears message={d.message} evFor={evFor} />
                  <Far call={call} />
                </button>
              );
            })}
          </section>
        ))}
        {rowMenu.menu}
        {!cycles.length && (
          <p className="ftp-none">
            {st.status === 'loading'
              ? 'Loading the decoder…'
              : list === 'qso'
                ? 'Your QSO shows here: what you send, and what comes back.'
                : !st.last
                  ? 'Listening for the first whole period…'
                  : list === 'cq'
                    ? 'Nobody is calling CQ yet.'
                    : filtered
                      ? 'Nothing passes the filter (⋯).'
                      : 'Nothing decoded yet.'}
          </p>
        )}
      </div>
      {!follow && (
        <button type="button" className="btn ftp-newest" onClick={() => setFollow(true)}>
          ↑ Newest
        </button>
      )}
    </div>
  );
}

const DOING: Record<cand.Doing, string> = { me: 'calls me', cq: 'CQ', free: 'free', busy: 'in a QSO' };

/** Who to call: heard lately, not worked here, the likeliest first. */
function WhoList({ c, at, minutes, picked, onPick }: { c: ReturnType<typeof useCandidates>; at: At; minutes: number; picked: FtDecode | null; onPick: (d: FtDecode | null) => void }) {
  return (
    <div className="ftp-listbox">
      <div className="ftp-list">
        <p className="ftp-note">
          Heard in the last {minutes} minutes, not worked on {at.band}
          {c.feed === 'off' ? '. Set your callsign to see who hears you.' : ''}
        </p>
        {c.list.map((x) => (
          <button key={x.call} type="button" className={`ftp-row ${x.doing === 'me' ? 'me' : x.doing === 'cq' ? 'cq' : ''} ${picked?.id === x.d.id ? 'picked' : ''}`} onClick={() => onPick(picked?.id === x.d.id ? null : x.d)}>
            <span className="ftp-db">{x.d.snr}</span>
            <span className="ftp-msg">
              {x.call} <em>{DOING[x.doing]}</em>
            </span>
            <HearsMark ev={x.ev} call={x.call} />
            <Far call={x.call} />
          </button>
        ))}
        {!c.list.length && <p className="ftp-none">Nobody new heard lately.</p>}
      </div>
    </div>
  );
}

/** Who hears me: those I hear too marked, and a tap on one shows it with Answer; on any other, looks it up. */
function HearsList({
  list,
  band,
  now,
  feed,
  heard,
  picked,
  onPick,
  onMap,
}: {
  list: H.Hearer[];
  band: string;
  now: number;
  feed: H.Status;
  heard: Map<string, FtDecode>;
  picked: FtDecode | null;
  onPick: (d: FtDecode | null) => void;
  onMap: () => void;
}) {
  return (
    <div className="ftp-listbox">
      <div className="ftp-list">
        <div className="ftp-note ftp-hears">
          <span>
            {feed === 'off'
              ? 'Set your callsign to see who hears you.'
              : `Hearing you on ${band || 'this band'} in the last ${HEARS_MS / 60_000} min, by PSK Reporter${feed === 'live' ? '' : ' (connecting…)'}`}
          </span>
          <button type="button" className="btn" onClick={onMap}>
            Map
          </button>
        </div>
        {list.map((h) => {
          const d = heard.get(baseCallsign(h.call));
          const e = cty.lookup(h.call);
          const p = h.grid ? fromStation(h.grid) : null;
          return (
            <button
              key={h.call}
              type="button"
              className={`ftp-row ${d ? 'cq' : ''} ${d && picked?.id === d.id ? 'picked' : ''}`}
              aria-label={`${h.call} heard you${h.last === null ? '' : ` at ${h.last} dB`}, ${agoText(Math.max(0, now - h.lastMs))} ago${d ? '; you hear it too' : ''}`}
              onClick={() => (d ? onPick(picked?.id === d.id ? null : d) : openLookup(h.call))}
            >
              <span className="ftp-db">{h.last ?? ''}</span>
              <span className="ftp-msg">
                {h.call} <em>{d ? 'you hear it too' : ''}</em>
              </span>
              <span className="ftp-ago">{agoText(Math.max(0, now - h.lastMs))}</span>
              <span className="ftp-far">
                {p && <i>{Math.round(p.km).toLocaleString('en')}</i>}
                {e && (cty.flag(e.iso2) || e.prefix)}
              </span>
            </button>
          );
        })}
        {!list.length && feed !== 'off' && <p className="ftp-none">Nobody has reported you yet. Reports come a few minutes after you transmit.</p>}
      </div>
    </div>
  );
}

/** The station tapped: who and where it is, and Answer. */
function Station({ d, at, ev, q, onClose }: { d: FtDecode; at: At; ev: cand.Evidence; q: FtQso | null; onClose: () => void }) {
  const call = senderOf(d.message).call;
  const e = call ? cty.lookup(call) : null;
  const p = call ? grids.pathTo(call) : null;
  return (
    <div className="ftp-station" role="group" aria-label={call || 'The decode'}>
      <div className="ftp-who">
        <b>
          {call || d.message} {call && <LotwMark call={call} />} <FtMark message={d.message} at={at} /> {call && <HearsMark ev={ev} call={call} />}
        </b>
        <span>
          {[e?.name, p && `${Math.round(p.km).toLocaleString('en')} km, ${Math.round(p.deg) % 360}°`, `${Math.round(d.freq)} Hz`].filter(Boolean).join(' · ')}
        </span>
        {/* (the marks in words: a phone has no tooltips) */}
        {ev.kind === 'hears' && <span className="ftp-ev yes">⇄ Heard you {agoText(ev.ageMs)} ago{ev.snr === null ? '' : ` at ${ev.snr} dB`}</span>}
        {ev.kind === 'not' && <span className="ftp-ev">✗ Probably can’t hear you: hasn’t reported your last {ev.overs} overs</span>}
      </div>
      {call && (
        <button type="button" className="btn" onClick={() => openLookup(call)}>
          Look up
        </button>
      )}
      {q && call && <NeverButton call={call} />}
      {q && call && (
        <button
          type="button"
          className="btn primary ftp-answer"
          onClick={() => {
            void q.doubleClick(d, []);
            onClose();
          }}
        >
          Answer
        </button>
      )}
    </div>
  );
}

/** What's going out, and the three buttons it needs. */
function TxDock({ q, onMore }: { q: FtQso; onMore: () => void }) {
  const ready = useDataReady();
  const s = q.seq;
  const cur = q.cur;
  const onAir = cur?.state === 'on';
  const text = onAir
    ? cur!.sent || cur!.text
    : cur
      ? `Next: ${cur.text}`
      : s.auto
        ? `Tx on, ${PROGRESS[s.progress]}${s.dxCall ? ` ${s.dxCall}` : ''}`
        : !ready
          ? 'This receiver can’t transmit now'
          : s.dxCall
            ? `Ready for ${s.dxCall}`
            : 'Tap a station to answer it, or call CQ';
  return (
    <div className={`ftp-dock ${onAir ? 'live' : ''}`} role="group" aria-label="Transmit">
      <button type="button" className="ftp-now" onClick={onMore} aria-label={`${onAir ? 'On air: ' : ''}${text}. The messages`}>
        {onAir && <b>ON AIR</b>}
        <span role="status">{text}</span>
        {q.note && <em>{q.note}</em>}
      </button>
      <div className="ftp-keys">
        <button type="button" className={`btn ${s.auto && s.ntx === 6 ? 'on' : ''}`} disabled={!ready} onClick={() => q.act((x) => x.backToCq())}>
          CQ
        </button>
        <button type="button" className={`btn ftx-enable ${s.auto ? 'on' : ''}`} aria-pressed={s.auto} disabled={!ready && !s.auto} onClick={() => q.enableTx(!s.auto)}>
          {s.auto ? 'Tx enabled' : 'Enable Tx'}
        </button>
        <button type="button" className={`btn ftp-halt ${onAir ? 'live' : ''}`} onClick={() => q.act((x) => x.haltTx())}>
          Halt
        </button>
        <button type="button" className="btn" aria-label="Messages and sequencing" onClick={onMore}>
          Tx…
        </button>
      </div>
    </div>
  );
}
