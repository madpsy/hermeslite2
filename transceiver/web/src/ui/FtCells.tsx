// The cells an FT row shows of its sender, shared by the decoder window, the candidates and the Run window: its
// distance, bearing and country; its standing in the logbook; whether it hears me (PSK Reporter).

import * as cand from '../engine/candidates';
import * as cty from '../engine/cty';
import * as grids from '../engine/grids';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import { senderOf } from '../engine/ftseq';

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
  return m ? (
    <span className={`wk wk-${m}`} title={`${call}: ${LF.MARK_TITLE[m]}`}>
      {LF.MARK_LABEL[m]}
    </span>
  ) : null;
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

