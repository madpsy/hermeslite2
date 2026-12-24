// Activating a park, summit or nature area: started from the Log window with this station's reference and nothing
// else; its progress, a spot on POTA, its ADIF and Stop in a line there while it's on; and its count on the Log button,
// wherever the operator is, so it isn't left on unseen.

import { useEffect, useReducer, useState } from 'react';
import * as Act from '../engine/activation';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as RD from '../engine/refdir';
import { useStation } from '../engine/station';
import { useStore } from '../store';
import * as actctl from './actctl';

const day = (d: string) => `${d.slice(0, 4)}-${d.slice(4, 6)}-${d.slice(6)}`;
const FROM_ONE: Record<RD.Prog, string> = { pota: 'park to park', sota: 'summit to summit', wwff: 'area to area' };

/** A reference's count in words: "7 of 10 QSOs today", "3 of 4 stations today", "12 of 44 QSOs, 8 today". */
export function countText(t: Act.Tally): string {
  return `${t.count} of ${t.need} ${t.prog === 'sota' ? 'stations' : 'QSOs'}${t.prog === 'wwff' ? `, ${t.today} today` : ' today'}`;
}

/** Drawn again each minute (a day turns). */
function useMinute(): void {
  const [, redraw] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    const iv = setInterval(redraw, 60_000);
    return () => clearInterval(iv);
  }, []);
}

/** On the Log button: what's being activated and how far it is. */
export function ActChip() {
  const s = actctl.useAct();
  useMinute();
  if (!s.a.on) return null;
  const now = Date.now();
  // (the one furthest from valid)
  const t = actctl.tallies(s, now).sort((x, y) => x.count / x.need - y.count / y.need)[0];
  if (!t) return null;
  const late = Act.stale(s.a, now);
  return (
    <span className={`log-act ${late ? 'late' : ''}`}>
      {late ? 'Still on: ' : ''}
      {Act.PROG_NAME[t.prog]} {s.rows ? `${t.count}/${t.need}` : '…'}
    </span>
  );
}

/** What the Log button's tooltip says of it. */
export function useActTitle(): string {
  const s = actctl.useAct();
  return s.a.on ? `Activating: ${actctl.tallies(s, Date.now()).map((t) => `${t.ref}, ${countText(t)}`).join('; ')}. Your reference goes on each QSO logged` : '';
}

/** The Log window's line while one is on (`onDone`: back to the call to type). */
export function ActStrip({ book, onChange, onDone }: { book: LB.Book | null; onChange: () => void; onDone: () => void }) {
  const s = actctl.useAct();
  useMinute();
  const [spotting, setSpotting] = useState(false);
  if (!s.a.on) return null;
  const now = Date.now();
  const late = Act.stale(s.a, now);
  const files = book ? actctl.files(s, book.id) : [];
  return (
    <section className={`act ${late ? 'late' : ''}`} aria-label="Activation">
      <div className="act-row">
        <b>Activating</b>
        {actctl.tallies(s, now).map((t) => (
          <span key={t.ref} className={`act-ref ${t.count >= t.need ? 'done' : ''}`}>
            <span className="act-id">{t.ref}</span>
            <meter min={0} max={t.need} value={Math.min(t.count, t.need)} aria-label={`${t.ref}: ${countText(t)}`} />
            <span>
              {s.rows ? countText(t) : 'Counting…'}
              {t.count >= t.need ? ' ✓ valid' : ''}
              {t.p2p > 0 ? ` · ${t.p2p} ${FROM_ONE[t.prog]}` : ''}
            </span>
          </span>
        ))}
        <span className="act-btns">
          {s.a.pota.length > 0 && (
            <button className={`btn ${spotting ? 'on' : ''}`} aria-expanded={spotting} title="Put yourself on POTA’s spots: shown to you first, sent only when you say" onClick={() => setSpotting(!spotting)}>
              Spot me…
            </button>
          )}
          {files.map((f) => (
            <a key={f.url} className="btn" href={f.url} download title={`${f.count} QSOs at ${f.ref} on ${day(f.day)}, as an ADIF file to upload`}>
              ADIF{files.length > 1 ? ` ${f.ref}${files.some((x) => x.ref === f.ref && x.day !== f.day) ? ` ${day(f.day)}` : ''}` : ''}
            </a>
          ))}
          <button className="btn" title="Another reference, or one more" onClick={onChange}>
            Change…
          </button>
          <button className="btn" title="QSOs logged after this don’t carry your reference" onClick={() => (actctl.stop(), onDone())}>
            Stop
          </button>
        </span>
      </div>
      {late && (
        <div className="act-row" role="alert">
          <span className="act-late">On since {day(LF.adifTime(s.a.startedMs).date)} (UTC), and it’s another day now: today’s count starts again.</span>
          <button className="btn" onClick={() => (actctl.goOn(), onDone())}>
            Still here
          </button>
        </div>
      )}
      {s.err && <div className="act-row log-bad">The count couldn’t be read: {s.err}</div>}
      {spotting && s.a.pota.length > 0 && <SpotMe a={s.a} onClose={() => (setSpotting(false), onDone())} />}
    </section>
  );
}

/** A spot of this station: exactly what goes out, then sent by its button alone (not by Enter in the comment, nor one
 * held down since Spot me). */
export function SpotMe({ a, onClose }: { a: Act.Activation; onClose: () => void }) {
  // (as the radio is tuned and the station set, while it's looked at)
  useStore((s) => `${LB.tuned(s).hz}|${LB.tuned(s).mode}|${s.xvtr}|${s.access}`);
  const { call } = useStation();
  const [words, setWords] = useState(() => Act.spotComment(a));
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState('');
  const r = actctl.mySpot(words);
  const send = async () => {
    if ('error' in r || busy) return;
    setBusy(true);
    const why = await actctl.sendSpot(r.spot);
    setBusy(false);
    if (why) setErr(why);
    else onClose();
  };
  return (
    <div className="act-spot" onKeyDown={(e) => e.key === 'Escape' && (e.stopPropagation(), onClose())}>
      {'error' in r ? (
        <div className="act-row">
          <span className="log-bad">{r.error}</span>
          {!call && (
            <button className="btn" onClick={() => useStore.getState().set({ stationOpen: true })}>
              Set it…
            </button>
          )}
          <button className="btn" autoFocus onClick={onClose}>
            Close
          </button>
        </div>
      ) : (
        <>
          <span>On pota.app, for everyone to see:</span>
          <b className="act-text">
            {r.spot.activator} at {r.spot.reference} on {r.spot.frequency} kHz {r.spot.mode}
            {r.spot.comments ? `: ${r.spot.comments}` : ''}
          </b>
          <div className="act-row">
            <input value={words} maxLength={200} autoFocus placeholder="Comment (optional)" aria-label="Comment" onChange={(e) => setWords(e.target.value)} />
            <button className="btn on" disabled={busy} onClick={() => void send()}>
              {busy ? 'Sending…' : 'Send this spot'}
            </button>
            <button className="btn" onClick={onClose}>
              Cancel
            </button>
          </div>
        </>
      )}
      {err && (
        <span className="log-bad" role="alert">
          {err}
        </span>
      )}
    </div>
  );
}

/** Where an activation is started, or its references changed: one box. */
export function ActDialog({ book, onClose }: { book: LB.Book | null; onClose: () => void }) {
  const s = actctl.useAct();
  const [text, setText] = useState(() => (s.a.on ? Act.refsText(s.a) : ''));
  const [err, setErr] = useState('');
  const files = !s.a.on && book ? actctl.files(s, book.id) : [];
  const go = (t: string) => {
    const why = actctl.start(t);
    if (why) setErr(why);
    else onClose();
  };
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
      <section className="picker act-dlg" role="dialog" aria-label="Activate a park, summit or nature area">
        <header>
          <h2>{s.a.on ? 'Change where you are' : 'Activate a park, summit or nature area'}</h2>
          <button className="btn" onClick={onClose} aria-label="Close">
            ×
          </button>
        </header>
        <form
          className="picker-section act-form"
          onSubmit={(e) => {
            e.preventDefault();
            go(text);
          }}
        >
          <label>
            <span className="st-l">Your reference</span>
            <RefsBox value={text} onChange={(v) => (setText(v), setErr(''))} />
          </label>
          <button className="btn on" type="submit" disabled={!text.trim()}>
            {s.a.on ? 'Save' : 'Start'}
          </button>
        </form>
        <div className="picker-section">
          {err ? (
            <p className="log-bad" role="alert">
              {err}
            </p>
          ) : (
            <p>
              POTA (US-0001), SOTA (G/LD-001) or WWFF (GFF-0001); several parks, or a park and a summit, with spaces between. It goes on every QSO you log until you stop, and they’re counted towards a valid activation.
            </p>
          )}
          {!s.a.on && s.a.startedMs > 0 && (
            <div className="act-row">
              <span>
                Last time: {Act.refsText(s.a)} on {day(LF.adifTime(s.a.startedMs).date)}
              </span>
              <button className="btn" onClick={() => go(Act.refsText(s.a))}>
                Activate it again
              </button>
              {files.map((f) => (
                <a key={f.url} className="btn" href={f.url} download title={`${f.count} QSOs at ${f.ref} on ${day(f.day)}, as an ADIF file to upload`}>
                  ADIF {f.ref} ({f.count} QSOs)
                </a>
              ))}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}

/** References typed one after another, each offered from its programme's list by its shape, and named once whole. */
function RefsBox({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [offer, setOffer] = useState<RD.Ref[]>([]);
  const last = value.split(/[\s,;]+/).pop() ?? '';
  const head = value.slice(0, value.length - last.length);
  useEffect(() => {
    let live = true;
    const progs: RD.Prog[] = last.includes('/') ? ['sota'] : /FF(-|$)/.test(last) ? ['wwff'] : ['pota'];
    const t = setTimeout(() => void Promise.all(progs.map((p) => RD.search(p, last).catch(() => []))).then((l) => live && setOffer(l.flat().slice(0, 30))), 150);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [last]);
  const whole = Act.parseRefs(value);
  return (
    <>
      <input value={value} list="act-refs" autoFocus spellCheck={false} autoComplete="off" autoCapitalize="characters" placeholder="US-0001" onChange={(e) => onChange(e.target.value.toUpperCase())} />
      <datalist id="act-refs">
        {offer.map((x) => (
          <option key={x.ref} value={`${head}${x.ref}`} label={RD.said(x)} />
        ))}
      </datalist>
      {'refs' in whole && Act.mine({ ...Act.NONE, ...whole.refs }).map((m) => <RefName key={m.ref} m={m} />)}
    </>
  );
}

function RefName({ m }: { m: Act.Mine }) {
  const x = RD.useRefs(m.prog, m.ref)[0];
  return (
    <span className="ref-name">
      {Act.PROG_NAME[m.prog]} {m.ref}
      {x ? `: ${RD.said(x)}` : x === null ? ': not in the programme’s list' : ''}
    </span>
  );
}
