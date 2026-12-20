// Receivers on another of the station's HL2s, beside the session's radio: the new receiver window (AddRx.tsx) lists the
// station's other radios (how each is: available, in use, offline, receive only, the diversity partner) and starts a
// receiver on the one chosen; the receiver's badge says which radio, how it's doing, and what to know of it (its
// clock, a shared diversity hold), with "Hear while transmitting". The server holds that radio receive only.

import { useEffect, useRef, useState } from 'react';
import { useStore } from '../store';
import * as H from '../engine/hl2rx';
import type { ReceiverParams, ReceiverState, RadioRxState } from '../wire/gen/control_pb';
import { SourceMark } from './SourceLogo';

/** The source choice's list: the station's other radios, each with its address and how it is. */
export function Hl2Choice({ radios, bound, onPick }: { radios: H.RadioLike[]; bound: number | null; onPick: (radioId: number) => void }) {
  const list = bound === null ? [] : H.choices(radios, bound);
  const note = H.noneNote(radios, bound);
  return (
    <>
      <b className="kw-pop-head">New receiver on another HL2</b>
      {list.length > 0 && (
        <span className="kw-pop-list">
          {list.map((c) => (
            <button
              key={c.radioId}
              className="kw-pick"
              disabled={!c.ok}
              title={[c.name, c.address, c.state, ...c.marks].filter(Boolean).join('\n')}
              onClick={() => onPick(c.radioId)}
            >
              <SourceMark kind="hl2" size={12} />
              <span className="kw-pick-name">{c.name}</span>
              <span className="h2-pick-meta">
                <span className="dim">
                  {c.address || 'no address'} · {c.state}
                </span>
                {c.marks.length > 0 && <span className="dim">{c.marks.join(' · ')}</span>}
              </span>
            </button>
          ))}
        </span>
      )}
      {note && <span className={bound === null ? 'warn-text' : 'dim'}>{note}</span>}
      <span className="dim kw-fw">Held receive only beside your radio while it’s used (it never transmits), and let go with your radio.</span>
    </>
  );
}

/** The details' lines (what's beside it, its clock, a shared diversity hold, muted while transmitting). */
export function Hl2Details({ st }: { st: RadioRxState }) {
  return (
    <>
      {H.details(st).map((l) => (
        <span key={l.text} className={l.warn ? 'warn-text h2-warn' : 'dim'}>
          {l.text}
        </span>
      ))}
    </>
  );
}

/** The receiver's source, beside its dial: which radio, how it's doing, and its details (a click). */
export function Hl2Badge({ r, update }: { r: ReceiverState; update?: (p: Partial<ReceiverParams>) => void }) {
  const st = r.radioRx!;
  const send = useStore((s) => s.send);
  const address = useStore((s) => s.radios.find((x) => x.radioId === st.radioId)?.address ?? '');
  const [opts, setOpts] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  // (its details close on a click elsewhere, or Escape)
  useEffect(() => {
    if (!opts) return;
    const out = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpts(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpts(false);
    window.addEventListener('pointerdown', out, true);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', out, true);
      window.removeEventListener('keydown', esc);
    };
  }, [opts]);
  return (
    <span ref={box} className={`ub-badge ub-${H.phaseClass(st)}`} role="status" aria-label={`HL2 receiver ${st.name}`}>
      <button className="ub-name" title={H.badgeTitle(st)} onClick={() => setOpts(!opts)}>
        <SourceMark kind="hl2" size={12} /> {st.name}
      </button>
      <span className="ub-state" title={H.phaseText(st)}>
        {H.phaseText(st)}
      </span>
      {st.diversityPartner && (
        <span className="kw-time" title={H.details(st).find((l) => l.warn)?.text}>
          partner
        </span>
      )}
      {opts && (
        <span className="ub-opts">
          <span className="ub-opts-head">
            <b>
              <SourceMark kind="hl2" size={12} /> HL2 · {st.name}
            </b>
            {address && <span className="dim ub-url">{address}</span>}
          </span>
          <span className="dim">{H.phaseText(st)}</span>
          <Hl2Details st={st} />
          {update && (
            <label title="Hear it while your radio transmits: your own signal as this radio hears it. Off: muted while transmitting, as your radio’s receivers are.">
              <input type="checkbox" checked={!!r.params?.keepDuringTx} onChange={(e) => update({ keepDuringTx: e.target.checked })} /> Hear while transmitting
            </label>
          )}
          <span className="dim kw-opts-note">Every receiver control works here: this radio runs the receiver, held receive only (it never transmits).</span>
          <button className="btn" title="Remove this receiver (the radio is let go once nothing uses it)" onClick={() => send({ case: 'receiverDelete', value: { receiverId: r.receiverId } } as never)}>
            Remove receiver
          </button>
        </span>
      )}
    </span>
  );
}
