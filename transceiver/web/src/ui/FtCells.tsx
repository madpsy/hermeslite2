// The cells an FT row shows of its sender, shared by the decoder window, the candidates and the Run window: its
// distance, bearing and country; its standing in the logbook; whether it hears me (PSK Reporter).

import * as cand from '../engine/candidates';
import * as cty from '../engine/cty';
import * as grids from '../engine/grids';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import { baseCallsign, senderOf } from '../engine/ftseq';
import * as LU from '../engine/lotwusers';
import * as never from '../engine/never';
import { openLookup } from './Qrz';
import type { MenuItem } from './RowMenu';

/** The sender's distance and bearing (blank: no locator heard from it, or none set for this station). */
export function PathCells({ message }: { message: string }) {
  const { call } = senderOf(message);
  const e = call ? cty.lookup(call) : null;
  const f = e ? cty.flag(e.iso2) : '';
  const p = call ? grids.pathTo(call) : null;
  const g = call ? grids.gridOf(call) : '';
  return (
    <>
      <td className="num" title={p ? `${call} in ${g}` : undefined}>
        {p ? Math.round(p.km) : ''}
      </td>
      <td className="num">{p ? Math.round(p.deg) % 360 : ''}</td>
      <td className="dec-cont" title={e ? cty.CONTINENTS[e.continent] : undefined}>
        {e?.continent ?? ''}
      </td>
      <td className="dec-cty" title={e ? `${e.name} (${e.prefix}) · ${e.continent} · CQ ${e.cq} · ITU ${e.itu}` : undefined}>
        {e ? (
          <>
            {f ? <span className="flag">{f}</span> : null}
            {e.name}
          </>
        ) : (
          ''
        )}
      </td>
    </>
  );
}


/** The sender's standing in the logbook (dupe, worked before...), as a badge. */
export function FtMark({ message, at }: { message: string; at: { band: string; mode: string } }) {
  const { call } = senderOf(message);
  const m = LB.useMark(call ?? '', at.band, at.mode);
  return (
    <>
      {m && (
        <span className={`wk wk-${m}`} title={`${call}: ${LF.MARK_TITLE[m]}`}>
          {LF.MARK_LABEL[m]}
        </span>
      )}
      {call && <NeverMark call={call} />}
    </>
  );
}

/** "NEVER": on the never-answer list. */
function NeverMark({ call }: { call: string }) {
  const n = never.matchIn(never.useNever((s) => s.list), call);
  return n ? (
    <span className="wk wk-other" title={`${n.p} is on your never-answer list: the run doesn't call or answer it (a double-click does)`}>
      NEVER
    </span>
  ) : null;
}

/** The never-answer choice for a call: onto the list, or off it (the entry it matches: its own, or a prefix's). */
export function neverItem(call: string): MenuItem {
  const n = never.matchIn(never.useNever.getState().list, call);
  const base = baseCallsign(call);
  return n
    ? { text: `Allow ${n.p} again`, title: 'Off the never-answer list: the run may call and answer it', run: () => never.remove([n.p]) }
    : { text: `Never answer ${base}`, title: 'The run never calls or answers it, until you allow it again here. A double-click on it still works', run: () => void never.add(base) };
}

/** A station's menu (right-click, or hold a finger on it), wherever its call is. */
export function stationMenu(call: string, answer?: () => void): MenuItem[] {
  if (!call || call === '...') return [];
  return [...(answer ? [{ text: `Answer ${call}`, run: answer }] : []), { text: `Look up ${call}`, run: () => openLookup(call) }, neverItem(call)];
}

/** The never-answer choice as a button (a phone's station card). */
export function NeverButton({ call }: { call: string }) {
  never.useNever((s) => s.list);
  const x = neverItem(call);
  return (
    <button type="button" className="btn" title={x.title} onClick={x.run}>
      {x.text}
    </button>
  );
}

/** Whether the sender hears me, as PSK Reporter says: "⇄ −12" (it spotted me lately, at that), "✗" (it reports, and
 *  hasn't spotted me in my last overs), nothing (not known). */
export function HearsMark({ ev, call }: { ev: cand.Evidence; call: string }) {
  if (ev.kind === 'hears')
    return (
      <span className="hm hm-yes" title={`${call} heard me ${agoText(ev.ageMs)} ago${ev.snr === null ? '' : ` at ${ev.snr} dB`} (PSK Reporter)`}>
        <span className="hm-g">⇄</span>
        {ev.snr === null ? '' : `${ev.snr > 0 ? '+' : ''}${ev.snr}`}
      </span>
    );
  if (ev.kind === 'not')
    return (
      <span className="hm hm-no" title={`${call} reports to PSK Reporter but hasn't reported me in my last ${ev.overs} overs: it likely can't hear me`}>
        ✗
      </span>
    );
  return null;
}

export const agoText = (ms: number) => (ms < 60_000 ? `${Math.max(1, Math.round(ms / 1000))} s` : `${Math.round(ms / 60_000)} min`);

/** A row's HearsMark, for its sender. */
export function RowHears({ message, evFor }: { message: string; evFor: (call: string) => cand.Evidence }) {
  const { call } = senderOf(message);
  return call ? <HearsMark ev={evFor(call)} call={call} /> : null;
}


/** "L" when the call uploads to LoTW, its colour by how long since it last did (green within a week; then amber,
 *  orange, red past a year). Nothing for a call that doesn't, or isn't known yet. */
export function LotwMark({ call, sup }: { call: string; sup?: boolean }) {
  const last = LU.useLotwUser(call);
  if (typeof last !== 'number') return null;
  const now = Date.now();
  const Tag = sup ? 'sup' : 'span';
  return (
    <Tag className={`wk lotw lotw-${LU.staleness(last, now)}`} title={LU.title(call, last, now)}>
      L
    </Tag>
  );
}

/** A row's LotwMark, for its sender. */
export function RowLotw({ message }: { message: string }) {
  const { call } = senderOf(message);
  return call ? <LotwMark call={call} /> : null;
}
