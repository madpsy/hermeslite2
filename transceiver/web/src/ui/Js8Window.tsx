// A JS8 decoder's window (rendered into its pop-out by App, or into a phone's Digital view): the receiver's letter and
// frequency, the band, Stop; the speed sent at, the speeds listened to, where it sends; a waterfall with that place
// and the stations heard (a click on one: talk to it; elsewhere: send there); the stations heard, by when, beside
// either everything on the band, a line a frequency, or the conversation with the one chosen; and one box to type in,
// what it will take said as it's typed, with the usual questions and answers a click each. The receiver runs in the
// main window (engine/decoders/js8.ts), so it and what's being sent go on with this window closed.

import { entitle } from '../engine/windows';
import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { create } from '@bufbuild/protobuf';
import { useRadioName, useStore } from '../store';
import { serverNow } from '../engine/clock';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import type { Js8Instance, Js8LogAsk, Js8State } from '../engine/decoders/js8';
import * as J from '../engine/js8';
import type { Plan } from '../engine/js8tx';
import * as P from '../engine/prefs';
import * as LB from '../engine/logbook';
import { fromStation } from '../engine/maidenhead';
import { RxTuning } from './PopoutBar';
import { Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import { openQsos } from './FtQsos';
import * as tunectl from './tunectl';
import { FtWfLines, PLAIN } from '../engine/ftwf';
import { useLut } from './Colours';
import { useWaterfall } from './wfcanvas';
import { placeLabels, roomOf } from './wflabels';
import { Toggle } from './controls';
import { agoText } from './FtCells';

const NONE: Js8State = { status: 'loading', making: false, behind: false, msgs: [], stations: [], rows: [], lines: [], note: '', auto: { on: false, untilMs: 0, sent: 0, paused: '', note: '' } };
const noSub = () => () => {};
const noGet = () => NONE;
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
const khz = (hz: number) => (hz / 1e3).toFixed(2);

const LO_HZ = 200;
const HI_HZ = 3000;
const WF_HEIGHT = 90;
const TICKS = [500, 1000, 1500, 2000, 2500];
/** A station not heard for this long is dimmed. */
const STALE_MS = 10 * 60_000;

function useInstance(rx: number): Js8Instance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.js8Instance(rx);
}

/** The time, a second at a time (ages, and what's about to start). */
function useClock(): number {
  const [now, setNow] = useState(serverNow);
  useEffect(() => {
    const t = setInterval(() => setNow(serverNow()), 1000);
    return () => clearInterval(t);
  }, []);
  return now;
}

export function Js8Window({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'js8' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const now = useClock();
  const rootRef = useRef<HTMLDivElement>(null);
  const boxRef = useRef<HTMLInputElement>(null);
  // The station talked to ('': nobody, the band shown), and when each was last looked at.
  const [to, setTo] = useState('');
  const [seen, setSeen] = useState<Record<string, number>>({});
  const [setup, setSetup] = useState(false);

  const L = r ? V.letter(Object.keys(receivers).map(Number), rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const p = r?.params;
  const usb = p?.mode === Mode.USB;
  const onDial = D.JS8_DIALS.find((hz) => Math.abs(hz - dial) < 1);

  const radio = useRadioName();
  useEffect(() => {
    entitle(rootRef.current?.ownerDocument, `JS8 · ${L} ${khz(dial)} kHz · ${radio}`);
  }, [L, dial, radio]);

  if (!spec) return <div className="decwin" ref={rootRef} />;
  const o = spec.opts;
  const set = (ch: Partial<D.Js8Opts>) => decwin.update(rx, (s) => (s.kind === 'js8' ? { ...s, opts: D.cleanJs8({ ...s.opts, ...ch }) } : s));
  const sending = st.lines.length > 0;

  const fix = () => {
    if (p?.mode === Mode.LSB) tunectl.tuneTo(rx, tunectl.dialOf(rx) - 3000, { mode: Mode.USB });
    else useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: rx, params: create(ReceiverParamsSchema, { mode: Mode.USB, lowHz: D.SEARCH[0], highHz: D.SEARCH[1] }) } } as never);
  };

  const talkTo = (call: string) => {
    setSeen((s) => ({ ...s, ...(to ? { [to]: serverNow() } : {}), ...(call ? { [call]: serverNow() } : {}) }));
    setTo(call);
    // (a finger's keyboard comes up only when the box is touched)
    if (call && !rootRef.current?.ownerDocument.defaultView?.matchMedia('(pointer: coarse)').matches) boxRef.current?.focus();
  };

  let status = '';
  if (st.status === 'error') status = `The JS8 decoder failed: ${st.error ?? 'unknown'}${/fetch|404|wasm|import/i.test(st.error ?? '') ? ' (this build has no JS8 decoder: npm run fetch-ft)' : ''}`;
  else if (st.status === 'loading') status = 'Loading the JS8 decoder…';
  else if (st.making) status = 'Getting the JS8 decoder ready: some seconds, the first time…';
  else if (st.behind) status = 'This computer isn’t keeping up, so some of what’s sent goes unread: listen to fewer speeds';

  return (
    <div className="decwin js8" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`JS8 on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <RxTuning rx={rx} />
        <select
          aria-label="Dial"
          title={sending ? 'Not while sending' : 'Tune to a band’s JS8 frequency (USB, set for the decoder)'}
          value={onDial ?? ''}
          disabled={sending}
          onChange={(e) => {
            const hz = Number(e.target.value);
            if (hz) decwin.tuneToDial(rx, hz);
          }}
        >
          {onDial === undefined && <option value="">Band…</option>}
          {D.JS8_DIALS.map((hz) => (
            <option key={hz} value={hz}>
              {hz >= 144e6 ? '2 m' : hz >= 50e6 ? '6 m' : D.bandOf(hz)} {(hz / 1e6).toFixed(4).replace(/0$/, '')}
            </option>
          ))}
        </select>
        <button className="btn" title="The contacts heard going on (a table or a map), the stations heard and who hears me (on a map): their own window, as FT8's" onClick={() => openQsos(rx)}>
          QSOs &amp; map
        </button>
        <label className="dec-check" title="The receiver's audio uncompressed (PCM, 12 kHz, ~190 kb/s) while it decodes: Opus loses weak signals">
          <input type="checkbox" checked={spec.lossless} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
          Lossless
        </label>
        <label className="dec-check" title="Stations heard here go to PSK Reporter, if the session reports (Station settings)">
          <input
            type="checkbox"
            checked={!spec.noPsk}
            onChange={(e) =>
              decwin.update(rx, (s) => {
                const { noPsk: _, ...rest } = s;
                return (e.target.checked ? rest : { ...rest, noPsk: true as const }) as D.DecoderSpec;
              })
            }
          />
          PSK Reporter
        </label>
        <button className="btn dec-stop" title={`Stop decoding ${L} (closes this window)`} onClick={() => decwin.detach(rx)}>
          Stop
        </button>
      </div>
      {p && !usb && (
        <div className="dec-warn" role="status">
          <span>
            {L} is in {(p.mode !== undefined && Mode[p.mode]) || 'another mode'}: JS8 is read and sent on USB
          </span>
          <button className="btn" title={`Set ${L} to USB${p.mode === Mode.LSB ? ', the dial 3 kHz down' : ''}`} onClick={fix}>
            Fix
          </button>
        </div>
      )}
      <div className="txrow rtty-opts js8-opts">
        <label className="txn" title="The speed you send at. Slower gets through weaker: Slow is read 3 dB below Normal, JS8 40 needs 6 dB more">
          Send at
          <select value={o.speed} disabled={sending} onChange={(e) => set({ speed: e.target.value as J.Speed })}>
            {J.SPEED_IDS.map((s) => (
              <option key={s} value={s}>
                {J.SPEEDS[s].name} ({J.SPEEDS[s].periodMs / 1000} s)
              </option>
            ))}
          </select>
        </label>
        <label className="txn" title="Where you send: the lowest tone, Hz above the dial. Or click a clear place on the waterfall">
          on
          <input type="number" min={D.JS8_HZ[0]} max={D.JS8_HZ[1]} step={10} value={o.txHz} disabled={sending} onChange={(e) => Number.isFinite(e.target.valueAsNumber) && set({ txHz: e.target.valueAsNumber })} />
          Hz
        </label>
        <span className="js8-listen" role="group" aria-label="Speeds listened to">
          Listen to
          {J.SPEED_IDS.map((s) => (
            <label key={s} className="dec-check" title={s === o.speed ? 'The speed you send at is always listened to' : s === 'ultra' ? 'JS8 60: only JS8Call from version 3 has it, as an experiment' : `Read what's sent at ${J.SPEEDS[s].name}`}>
              <input type="checkbox" checked={o.listen.includes(s)} disabled={s === o.speed} onChange={(e) => set({ listen: e.target.checked ? [...o.listen, s] : o.listen.filter((x) => x !== s) })} />
              {J.SPEEDS[s].name}
            </label>
          ))}
        </span>
        <Toggle on={setup} label="Settings" title="Your level, what the automatic answers say, your own messages" onChange={setSetup} />
      </div>
      {setup && <Setup onClose={() => setSetup(false)} />}
      {status && (
        <div className={`dec-status ${st.status === 'error' || st.behind ? 'dec-err' : ''}`} role="status">
          {status}
        </div>
      )}
      <Waterfall inst={inst} o={o} st={st} now={now} locked={sending} onTx={(hz) => set({ txHz: hz })} onCall={talkTo} />
      <div className={`js8-main ${to ? 'talk' : ''}`}>
        <Heard st={st} now={now} to={to} seen={seen} onPick={talkTo} />
        <div className="js8-side">
          {to ? <Talk inst={inst} st={st} now={now} call={to} onClose={() => talkTo('')} /> : <Band st={st} now={now} onPick={talkTo} onTx={(hz) => !sending && set({ txHz: hz })} />}
        </div>
      </div>
      {inst && <Compose inst={inst} st={st} o={o} now={now} to={to} boxRef={boxRef} onNobody={() => talkTo('')} />}
    </div>
  );
}

function Setup({ onClose }: { onClose: () => void }) {
  const [level, setLevel] = useState(() => P.get('js8Level'));
  const [info, setInfo] = useState(() => P.get('js8Info'));
  const [status, setStatus] = useState(() => P.get('js8Status'));
  const [mems, setMems] = useState(() => P.get('js8Memories'));
  const keep = (m: J.Memory[]) => {
    setMems(m);
    // (a row still empty isn't one yet)
    P.put('js8Memories', J.cleanMemories(m) ?? []);
  };
  return (
    <div className="js8-setup" role="group" aria-label="JS8 settings" onKeyDown={(e) => e.key === 'Escape' && onClose()}>
      <label title="Your level, below the drive set on the Transmit panel">
        Level
        <span>
          <input
            type="range"
            min={-30}
            max={0}
            value={level}
            onChange={(e) => {
              setLevel(e.target.valueAsNumber);
              P.put('js8Level', e.target.valueAsNumber);
            }}
          />
          {level} dB
        </span>
      </label>
      <label title="What a station that sends you INFO? is told">
        Your INFO
        <input
          value={info}
          maxLength={60}
          placeholder="Your rig and antenna, as in HL2 5W DIPOLE"
          onChange={(e) => {
            setInfo(e.target.value);
            P.put('js8Info', e.target.value);
          }}
        />
      </label>
      <label title="What a station that sends you STATUS? is told">
        Your STATUS
        <input
          value={status}
          maxLength={60}
          placeholder="What you’re doing, as in ON THE AIR TILL 20Z"
          onChange={(e) => {
            setStatus(e.target.value);
            P.put('js8Status', e.target.value);
          }}
        />
      </label>
      <div className="js8-mems">
        <span>
          Your messages: a button each by the box. {'{CALL}'}, {'{MYCALL}'}, {'{GRID}'} and {'{SNR}'} are filled in
        </span>
        {mems.map((m, i) => (
          <div key={i} className="js8-mem">
            <input aria-label={`Message ${i + 1}: its name`} value={m.label} maxLength={16} placeholder="Name" onChange={(e) => keep(mems.map((x, k) => (k === i ? { ...x, label: e.target.value } : x)))} />
            <input aria-label={`Message ${i + 1}`} value={m.text} maxLength={400} placeholder="Text" onChange={(e) => keep(mems.map((x, k) => (k === i ? { ...x, text: e.target.value } : x)))} />
            <button className="btn" aria-label={`Remove ${m.label || 'message'}`} onClick={() => keep(mems.filter((_, k) => k !== i))}>
              ✕
            </button>
          </div>
        ))}
        {mems.length < J.MAX_MEMORIES && (
          <button className="btn" onClick={() => setMems([...mems, { label: '', text: '' }])}>
            Add a message
          </button>
        )}
      </div>
      <button className="btn js8-setup-done" onClick={onClose}>
        Done
      </button>
    </div>
  );
}

function Waterfall({ inst, o, st, now, locked, onTx, onCall }: { inst: Js8Instance | undefined; o: D.Js8Opts; st: Js8State; now: number; locked: boolean; onTx: (hz: number) => void; onCall: (c: string) => void }) {
  const lines = useMemo(() => () => new FtWfLines(60_000, 480, { n: 4096, loHz: LO_HZ, hiHz: HI_HZ }, PLAIN), []);
  const { wrapRef, cvRef } = useWaterfall(inst, lines, WF_HEIGHT, useLut());
  const [hover, setHover] = useState<number | null>(null);
  const width = J.SPEEDS[o.speed].widthHz;
  const hzAt = (clientX: number) => {
    const b = wrapRef.current!.getBoundingClientRect();
    return Math.round(LO_HZ + Math.max(0, Math.min(1, (clientX - b.left) / b.width)) * (HI_HZ - LO_HZ));
  };
  const pct = (hz: number) => `${((hz - LO_HZ) / (HI_HZ - LO_HZ)) * 100}%`;
  // (those heard in the last two minutes, the newest first)
  const heard = st.stations.filter((s) => now - s.lastMs < 120_000).slice(0, 12);
  const labels = placeLabels(heard, (s) => (s.freq - LO_HZ) / (HI_HZ - LO_HZ), (s) => s.call, ...roomOf(wrapRef.current));
  return (
    <div
      className="ftwf js8wf"
      ref={wrapRef}
      title={locked ? 'Not while sending' : 'Click a clear place to send there; a station to talk to it'}
      onPointerDown={(e) => {
        if (e.button !== 0 || locked || (e.target as HTMLElement).closest('.jttywf-label')) return;
        // (the middle of the signal where it was clicked)
        onTx(Math.round(hzAt(e.clientX) - width / 2));
      }}
      onPointerMove={(e) => setHover(hzAt(e.clientX))}
      onPointerLeave={() => setHover(null)}
    >
      <div className="ftwf-scale">
        {TICKS.map((t) => (
          <span key={t} style={{ left: pct(t) }}>
            {t}
          </span>
        ))}
        {hover !== null && (
          <span className="ftwf-hover" style={{ left: pct(hover) }}>
            {hover}
          </span>
        )}
      </div>
      <div className="ftwf-body" style={{ height: WF_HEIGHT }}>
        <canvas ref={cvRef} />
        <div className="ftwf-mark js8wf-tx" style={{ left: pct(o.txHz), width: `${(width / (HI_HZ - LO_HZ)) * 100}%` }}>
          <span>You</span>
        </div>
        {labels.map(({ item: s, left, top }) => (
          <button key={s.call} className="jttywf-label" style={{ left, top }} title={`${s.call}, ${s.snr} dB: talk to it`} onClick={() => onCall(s.call)}>
            {s.call}
          </button>
        ))}
      </div>
    </div>
  );
}

/** What a station is up to, as the list marks it. */
function badge(s: J.Station, now: number): string {
  if (now - s.cqMs < J.CALLING_MS) return 'CQ';
  return now - s.hbMs < J.CALLING_MS ? 'HB' : '';
}

function Heard({ st, now, to, seen, onPick }: { st: Js8State; now: number; to: string; seen: Record<string, number>; onPick: (c: string) => void }) {
  // (messages to us not looked at yet)
  const fresh = useMemo(() => {
    const n = new Map<string, number>();
    for (const m of st.msgs) if (!m.tx && m.toMe && m.from !== to && m.atMs + J.SPEEDS[m.speed].periodMs > (seen[m.from] ?? 0)) n.set(m.from, (n.get(m.from) ?? 0) + 1);
    return n;
  }, [st.msgs, seen, to]);
  // (one chosen, or that has written to us, stays in the list though it's gone from the band)
  const gone = [...new Set([to, ...fresh.keys()])].filter((c) => c && !st.stations.some((s) => s.call === c));
  // (the last heard first; but nothing moves under the pointer, or from under the keyboard's focus)
  const [held, setHeld] = useState<string[] | null>(null);
  const hold = () => setHeld((h) => h ?? st.stations.map((s) => s.call));
  return (
    <div
      className="js8-heard"
      role="listbox"
      aria-label="Stations heard"
      onPointerEnter={hold}
      onPointerLeave={(e) => !e.currentTarget.contains(e.currentTarget.ownerDocument.activeElement) && setHeld(null)}
      onFocus={hold}
      onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && setHeld(null)}
    >
      <button className={`js8-st js8-all ${to ? '' : 'on'}`} role="option" aria-selected={!to} onClick={() => onPick('')}>
        <b>Everyone</b>
        <span>{st.stations.length ? `${st.stations.length} heard` : 'nobody heard yet'}</span>
      </button>
      {gone.map((c) => (
        <button key={c} className={`js8-st stale ${to === c ? 'on' : ''}`} role="option" aria-selected={to === c} onClick={() => onPick(c)}>
          <b>{c}</b>
          {fresh.has(c) && <i className="js8-new">{fresh.get(c)} to you</i>}
          <span>not heard on this frequency</span>
        </button>
      ))}
      {J.inOrder(st.stations, held).map((s) => {
        const km = s.grid ? fromStation(s.grid)?.km : undefined;
        const b = badge(s, now);
        return (
          <button key={s.call} className={`js8-st ${to === s.call ? 'on' : ''} ${now - s.lastMs > STALE_MS ? 'stale' : ''}`} role="option" aria-selected={to === s.call} title={`Talk to ${s.call}: ${J.SPEEDS[s.speed].name}, ${s.freq} Hz`} onClick={() => onPick(s.call)}>
            <b>{s.call}</b>
            {fresh.has(s.call) ? <i className="js8-new">{fresh.get(s.call)} to you</i> : b && <i className={`js8-badge ${b === 'CQ' ? 'cq' : ''}`}>{b === 'CQ' ? 'CQ' : 'Heartbeat'}</i>}
            <span>
              {J.report(s.snr)} dB · {agoText(now - s.lastMs)} · {s.freq} Hz{s.grid ? ` · ${s.grid.slice(0, 4)}` : ''}
              {km !== undefined ? ` ${Math.round(km)} km` : ''}
            </span>
          </button>
        );
      })}
    </div>
  );
}

/** Everything on the band: a line a frequency, its text as it grows. */
function Band({ st, now, onPick, onTx }: { st: Js8State; now: number; onPick: (c: string) => void; onTx: (hz: number) => void }) {
  return (
    <div className="js8-band" role="log" aria-label="Everything on the band">
      {st.rows.length === 0 && (
        <p className="cw-hint">
          What stations send appears here, a line for each, as it comes in: at Normal a few words every 15 seconds. Click a station to talk to it, or call CQ below. Nothing for some minutes? Try another band.
        </p>
      )}
      {st.rows.map((r) => {
        const s = J.stationAt(st.stations, r.freq);
        return (
          <button key={r.freq} className={`js8-row ${r.toMe ? 'me' : ''} ${r.end ? '' : 'growing'}`} title={s ? `Talk to ${s.call}` : `Send on ${r.freq} Hz too`} onClick={() => (s ? onPick(s.call) : onTx(r.freq))}>
            <span className="jtty-num">
              {String(r.freq).padStart(4)} {r.snr.replace(' dB', '').padStart(3)}
            </span>
            <span className="jtty-text">
              {r.text.slice(-400)}
              {!r.end && now - r.utc < 60_000 && <i className="js8-more"> …</i>}
            </span>
            <span className="jtty-at">{agoText(now - r.utc)}</span>
          </button>
        );
      })}
    </div>
  );
}

const SPACES = /\s+/g;
/** How one of ours is doing. */
function txSays(m: J.Msg, first: boolean, now: number): string {
  const t = m.tx!;
  const by = t.auto ? 'answered by itself · ' : '';
  if (t.state === 'done') return `${by}sent`;
  if (t.state === 'stopped') return `${by}${t.sent ? `cut off at part ${t.sent} of ${t.frames} · ` : 'not sent · '}${t.why}`;
  if (t.state === 'sending') return `${by}sending part ${t.sent} of ${t.frames}`;
  if (!first) return `${by}waiting its turn`;
  const p = J.SPEEDS[m.speed].periodMs;
  return `${by}starts in ${Math.ceil((p - (now % p)) / 1000)} s`;
}

function Talk({ inst, st, now, call, onClose }: { inst: Js8Instance | undefined; st: Js8State; now: number; call: string; onClose: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  const [follow, setFollow] = useState(true);
  const [ask, setAsk] = useState<Js8LogAsk | null>(null);
  const s = st.stations.find((x) => x.call === call);
  const msgs = st.msgs.filter((m) => J.inTalk(m, call));
  // (what it's sending now, before it's whole)
  const row = s && st.rows.find((r) => !r.end && now - r.utc < 2.5 * J.SPEEDS[s.speed].periodMs && Math.abs(r.freq - s.freq) <= J.SPEEDS[s.speed].widthHz / 2);
  const live = row ? J.sending(row.text, call) : null;
  const first = st.msgs.find((m) => m.tx?.state === 'waiting')?.id;
  const km = s?.grid ? fromStation(s.grid) : null;
  useLayoutEffect(() => {
    const b = box.current;
    if (b && follow) b.scrollTop = b.scrollHeight;
  }, [msgs.length, live, follow]);
  return (
    <>
      <div className="dec-tools js8-who">
        <button className="btn" title="Back to everything on the band (Esc)" onClick={onClose}>
          ‹ Band
        </button>
        <b>{call}</b>
        <span className="dec-count">
          {s ? `${J.report(s.snr)} dB, ${J.SPEEDS[s.speed].name}, ${agoText(now - s.lastMs)} ago` : 'not heard on this frequency'}
          {s?.grid ? ` · ${s.grid}` : ''}
          {km ? ` · ${Math.round(km.km)} km, ${Math.round(km.deg)}°` : ''}
          {s?.hearsMe ? ` · hears you at ${J.report(s.hearsMe.snr)} dB` : ''}
        </span>
        <button className="btn" title={`Log the contact with ${call}`} disabled={!inst} onClick={() => setAsk(inst!.qso(call))}>
          Log
        </button>
      </div>
      {ask && inst && <LogDialog ask={ask} inst={inst} onClose={() => setAsk(null)} />}
      <div
        className="js8-talk"
        role="log"
        aria-label={`With ${call}`}
        ref={box}
        onScroll={(e) => {
          const b = e.currentTarget;
          setFollow(b.scrollHeight - b.scrollTop - b.clientHeight < 24);
        }}
      >
        {msgs.length === 0 && live === null && <p className="cw-hint">Nothing between you and {call} yet. Type below, or ask how well it hears you: SNR?</p>}
        {msgs.map((m) => (
          <div key={m.id} className={`js8-msg ${m.tx ? 'tx' : ''} ${m.toMe ? 'me' : ''}`}>
            <span className="js8-said">
              {J.isGroup(m.to) && <i className="js8-to">{J.isHeartbeat(m) ? 'to all' : m.to === '@ALLCALL' ? 'to all' : `to ${m.to}`} </i>}
              {(J.isHeartbeat(m) ? 'Heartbeat' : J.says(m)).replace(SPACES, ' ') || '(only its callsign)'}
            </span>
            <span className={`js8-when ${m.tx?.state === 'stopped' || !m.sum || m.missed ? 'bad' : ''}`}>
              {hhmm(m.atMs)} {m.tx ? txSays(m, m.id === first, now) : `${J.report(m.snr)} dB`}
              {!m.sum && ' · damaged on the way: its checksum is wrong'}
              {m.cut ? ' · its end wasn’t heard' : m.missed > 0 && ` · ${m.missed} part${m.missed === 1 ? '' : 's'} of it not heard (…)`}
              {m.relay && ` · passed on by ${m.relay.replace(/>/g, ', ')}`}
            </span>
          </div>
        ))}
        {live !== null && (
          <div className="js8-msg growing">
            <span className="js8-said">{live} …</span>
            <span className="js8-when">coming in</span>
          </div>
        )}
      </div>
      {!follow && (
        <button className="btn js8-newest" onClick={() => setFollow(true)}>
          Newest
        </button>
      )}
    </>
  );
}

function Compose({ inst, st, o, now, to, boxRef, onNobody }: { inst: Js8Instance; st: Js8State; o: D.Js8Opts; now: number; to: string; boxRef: React.RefObject<HTMLInputElement | null>; onNobody: () => void }) {
  const [text, setText] = useState('');
  const [plan, setPlan] = useState<Plan | null>(null);
  const [err, setErr] = useState('');
  const s = st.stations.find((x) => x.call === to);
  const sending = st.lines.length > 0;
  const auto = st.auto;

  // What it would go out as, asked for once the typing pauses.
  useEffect(() => {
    setErr('');
    if (!text.trim()) return setPlan(null);
    let on = true;
    const t = setTimeout(() => void inst.plan(text, to).then((p) => on && setPlan(p)), 250);
    return () => {
      on = false;
      clearTimeout(t);
    };
  }, [inst, text, to, o.speed]);

  const send = async (t: string, typed = false) => {
    setErr('');
    const why = await inst.send(t, to);
    if (why) return setErr(why);
    if (typed) setText('');
  };
  const memory = (m: J.Memory) => {
    const mine = inst.me();
    const x = J.expand(m.text, { call: to, myCall: mine.call, grid: mine.grid.slice(0, 4), snr: s?.snr ?? null });
    if (x.missing.length) return setErr(x.missing.includes('CALL') || x.missing.includes('SNR') ? 'Choose a station first: that message needs one' : 'Set your callsign and locator first');
    setText(x.text);
    boxRef.current?.focus();
  };

  if (!inst.me().call)
    return (
      <div className="cw-send js8-send">
        <div className="cw-send-row">
          <button className="btn" onClick={() => useStore.getState().set({ stationOpen: true })}>
            Set your callsign
          </button>
          <span className="rttyauto-say">to send: JS8 puts it in everything you say</span>
        </div>
      </div>
    );

  const p = J.SPEEDS[o.speed].periodMs;
  const soon = Math.ceil((p - (now % p)) / 1000);
  const busy = sending ? null : inst.onMine();
  const quick: [string, string, string][] = to
    ? [
        ['SNR?', 'SNR?', `Ask ${to} how well it hears you`],
        ...(s ? ([[`Report ${J.report(s.snr)}`, `SNR ${J.report(s.snr)}`, `Tell ${to} how well you hear it`]] as [string, string, string][]) : []),
        ['Grid?', 'GRID?', `Ask ${to} where it is`],
        ['Info?', 'INFO?', `Ask ${to} about its station`],
        ['Hearing?', 'HEARING?', `Ask ${to} who it hears`],
        ['73', '73', 'Say goodbye'],
      ]
    : [
        ['CQ', 'CQ', 'Call anyone, once'],
        ...(J.hasHeartbeat(o.speed) ? ([['Heartbeat', 'HB', 'Say you’re here, once: stations that answer say how well they hear you']] as [string, string, string][]) : []),
      ];
  let note = '';
  if (err) note = err;
  else if (st.note) note = st.note;
  else if (text.trim() && plan?.error) note = plan.error[0]!.toUpperCase() + plan.error.slice(1);
  else if (text.trim() && plan) note = `${plan.frames.length} part${plan.frames.length === 1 ? '' : 's'}, ${J.takes(plan.frames.length, o.speed)} at ${J.SPEEDS[o.speed].name}, ${sending ? 'after what’s going now' : `starting in ${soon} s`}${plan.replaced ? '. JS8 can’t send some of that: they go as #' : ''}`;
  else if (sending) {
    const l = st.lines[0]!;
    note = `Sending${l.to ? ` to ${l.to}` : ''}: ${l.state === 'waiting' ? `starting in ${soon} s` : `part ${l.sent} of ${l.frames.length}, ${J.takes(l.frames.length - l.sent + 1, l.speed)} to go at most`}${st.lines.length > 1 ? ` · ${st.lines.length - 1} more waiting` : ''}`;
  } else if (busy) note = `Someone is sending on ${o.txHz} Hz: click a clear place on the waterfall first`;

  return (
    <div
      className="cw-send js8-send"
      onKeyDown={(e) => {
        if (e.key !== 'Escape') return;
        e.stopPropagation();
        if (sending) inst.halt();
        else if (text) setText('');
        else if (to) onNobody();
      }}
    >
      <div className="cw-send-row js8-quick">
        {quick.map(([label, t, title]) => (
          <button key={label} className="btn" title={title} onClick={() => void send(t)}>
            {label}
          </button>
        ))}
        {P.get('js8Memories').map((m, i) => (
          <button key={`m${i}`} className="btn js8-membtn" title={`${m.text} (into the box, to look over)`} onClick={() => memory(m)}>
            {m.label || m.text.slice(0, 8)}
          </button>
        ))}
      </div>
      <div className="cw-send-row">
        <input
          ref={boxRef}
          className="cw-send-input"
          aria-label={to ? `Message to ${to}` : 'Message to everyone'}
          placeholder={to ? `To ${to}: type, then Enter` : 'To everyone: type, then Enter. Or choose a station'}
          value={text}
          maxLength={1000}
          enterKeyHint="send"
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter' || e.nativeEvent.isComposing) return;
            e.preventDefault();
            if (text.trim()) void send(text, true);
          }}
        />
        <button className="btn js8-go" disabled={!text.trim()} onClick={() => void send(text, true)}>
          Send
        </button>
        <button className={`btn ${sending ? 'rtty-halt' : ''}`} title="Stop sending at once, and drop what's waiting (Esc)" disabled={!sending} onClick={() => inst.halt()}>
          Halt
        </button>
      </div>
      <div className="cw-send-note js8-note">
        <span className={err || busy ? 'dec-err' : ''} role="status">
          {note}
        </span>
        <Toggle
          on={auto.on}
          label={auto.on ? 'Answering by itself: on' : 'Answer by itself'}
          title="Transmits without you: answers heartbeats, SNR?, GRID?, INFO?, STATUS? and HEARING?, and says ACK to a message, on your own frequency. At most 20 an hour, for an hour, while you're here"
          onChange={(v) => inst.auto.set(v)}
        />
        {(auto.on || auto.note) && (
          <span className={auto.paused || auto.note ? 'dec-err' : 'js8-auto'}>
            {auto.on ? auto.paused || `${Math.max(1, Math.ceil((auto.untilMs - now) / 60_000))} min left · ${auto.sent} answered` : auto.note}
          </span>
        )}
      </div>
    </div>
  );
}

function LogDialog({ ask, inst, onClose }: { ask: Js8LogAsk; inst: Js8Instance; onClose: () => void }) {
  const [v, setV] = useState(ask);
  const f = (k: 'call' | 'grid' | 'sent' | 'rcvd' | 'comment', label: string) => (
    <label className="ftx-field">
      {label}
      <input value={v[k]} autoFocus={k === 'call'} onChange={(e) => setV({ ...v, [k]: e.target.value })} />
    </label>
  );
  const t = (ms: number) => new Date(ms).toISOString().slice(11, 19);
  const book = LB.useLog((s) => LB.activeBook(s));
  const ok = () => void inst.log({ ...v, call: v.call.toUpperCase().trim(), grid: v.grid.trim() }).then((done) => done && onClose());
  return (
    <div
      className="ftx-log js8-log"
      role="dialog"
      aria-label="Log QSO"
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          e.stopPropagation();
          onClose();
        } else if (e.key === 'Enter') ok();
      }}
    >
      <div className="ftx-log-title">
        Log QSO into {book ? book.name : 'the logbook'}
        {book?.station_call ? ` (as ${book.station_call})` : ''}: JS8 {(v.freqHz / 1e6).toFixed(6)} MHz, {t(v.timeOn)}–{t(v.timeOff)} UTC
      </div>
      <div className="ftx-row">
        {f('call', 'Call')}
        {f('grid', 'Grid')}
        {f('sent', 'Report sent')}
        {f('rcvd', 'Report received')}
      </div>
      <div className="ftx-row">
        {f('comment', 'Comment')}
        <button className="btn on" disabled={!v.call.trim()} onClick={ok}>
          Log
        </button>
        <button className="btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </div>
  );
}
