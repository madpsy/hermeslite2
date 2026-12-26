// A CW decoder's window (rendered into its pop-out by App): the receiver's letter and frequency, Lossless, Stop; a
// warning (with Fix) when the receiver isn't in CW or its pitch is where the reader doesn't listen; the reader's state,
// the speed and the note heard (and, off the pitch, a button to tune to it); a narrow waterfall of the audio, the pitch
// marked (a click tunes the note clicked to the pitch); and the text: a line for each frequency listened to, the
// newest still being read, its last words grey (they may still change), characters the network was unsure of faint,
// calls (their country on hover), CQ / DE / TEST, reports and the common abbreviations (their meaning on hover)
// marked; under it, a message bar: text sent on this receiver at the set speed or the speed heard, shown in the text
// as its own lines as it goes out, so the window reads as the conversation. The reader runs in the main window
// (engine/decoders/cw.ts), so it goes on with this window closed.

import { entitle } from '../engine/windows';
import * as qrz from '../engine/qrz';
import { createContext, Fragment, type ReactElement, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import { create } from '@bufbuild/protobuf';
import { notify, useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfoctl from './vfoctl';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import { BEHIND_MS, SAME_HZ, lineEnd, type CwInstance, type CwLine, type CwState } from '../engine/decoders/cw';
import * as P from '../engine/prefs';
import * as txctl from './txctl';
import { RxTuning } from './PopoutBar';
import { Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';
import { CwMemories } from './CwMemories';
import { FillRow, dialNow } from './FillRow';
import { TurnLamp, useTurn } from './CwTurn';
import { useStation } from '../engine/station';
import * as M from '../engine/cwmem';
import { NumberBox } from './controls';
import * as decwin from './decwin';
import * as cty from '../engine/cty';
import * as tunectl from './tunectl';
import { meaning, wordKind } from '../engine/cwwords';
import { FtWfLines, PLAIN, floorBandOf } from '../engine/ftwf';
import { useLut } from './Colours';
import { useWaterfall } from './wfcanvas';
import { HI_HZ, LO_HZ, passInView, passband } from './cwpass';

const NONE: CwState = { status: 'loading', lines: [], pending: '', pendingSure: '', pitch: 0, wpm: 0, reading: false };
const noSub = () => () => {};
const noGet = () => NONE;
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
const khz = (hz: number) => (hz / 1e3).toFixed(2);

/** The notes the reader hears, Hz in the audio. */
const HEARS: [number, number] = [400, 1200];
/** Under this ('0'..'9': a tenth each), a character is shown as uncertain. */
const SURE = '5';
/** A note this far from the pitch: offered to tune to. */
const OFF_HZ = 15;

const WF_HEIGHT = 90;
const TICKS = [300, 400, 500, 600, 700, 800, 900, 1000, 1100, 1200, 1300];

function useInstance(rx: number): CwInstance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.cwInstance(rx);
}

const isCw = (m: Mode | undefined) => m === Mode.CWU || m === Mode.CWL;

export function CwWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'cw' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const rootRef = useRef<HTMLDivElement>(null);
  const [msg, setMsg] = useState('');
  const [, setNow] = useState(0);
  // (the country table, fetched on first use: the calls' tooltips again once it's in)
  useEffect(() => {
    const stop = cty.onReady(() => setNow(Date.now()));
    return () => void stop();
  }, []);

  const ids = Object.keys(receivers).map(Number);
  const L = r ? V.letter(ids, rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const p = r?.params;
  const pitch = p?.cwPitchHz || 600;
  const cw = isCw(p?.mode);

  const radio = useRadioName();
  useEffect(() => {
    const doc = rootRef.current?.ownerDocument;
    entitle(doc, `CW · ${L} ${khz(dial)} kHz · ${radio}`);
  }, [L, dial, radio]);

  if (!spec) return <div className="decwin" ref={rootRef} />;

  // A note heard `off` Hz above the pitch: the station is that far up in CWU, down in CWL; in another mode the note
  // is the station's offset from the dial (USB: up, LSB: down), so the receiver goes to CW on it.
  const tuneToNote = (note: number) => {
    if (!p) return;
    const sign = p.mode === Mode.CWL || p.mode === Mode.LSB ? -1 : 1;
    if (cw) tunectl.tuneTo(rx, tunectl.dialOf(rx) + sign * (note - pitch));
    else tunectl.tuneTo(rx, tunectl.dialOf(rx) + sign * note, { mode: sign > 0 ? Mode.CWU : Mode.CWL });
  };

  const warn: string[] = [];
  if (p && !cw) warn.push(`in ${(p.mode !== undefined && Mode[p.mode]) || 'another mode'}`);
  if (p && cw && (pitch < HEARS[0] || pitch > HEARS[1])) warn.push(`at a ${pitch} Hz pitch`);
  const fix = () =>
    useStore.getState().send({
      case: 'receiverUpdate',
      value: {
        receiverId: rx,
        params: create(ReceiverParamsSchema, {
          ...(cw ? {} : { mode: p?.mode === Mode.LSB ? Mode.CWL : Mode.CWU }),
          ...(pitch < HEARS[0] || pitch > HEARS[1] ? { cwPitchHz: 600 } : {}),
        }),
      },
    } as never);

  const off = st.reading && st.pitch > 0 ? Math.round(st.pitch - pitch) : 0;
  let status: string;
  if (st.status === 'error') status = `The reader failed: ${st.error ?? 'unknown'}${/fetch|import|404|load|model/i.test(st.error ?? '') ? ' (this build has no CW reader: npm run fetch-ft)' : ''}`;
  else if (st.status === 'loading') status = 'Loading the CW reader (its network, 15 MB, once)…';
  else status = '';

  return (
    <MarkCtx.Provider value={{ band: LF.bandOf(dial), mode: 'CW' }}>
    <div className="decwin" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`CW on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <RxTuning rx={rx} />
        <label className="dec-check" title="The receiver's audio uncompressed (PCM, 12 kHz, ~190 kb/s) while it decodes: Opus loses weak signals">
          <input type="checkbox" checked={spec.lossless} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
          Lossless
        </label>
        <button className="btn dec-stop" title={`Stop decoding ${L} (closes this window)`} onClick={() => decwin.detach(rx)}>
          Stop
        </button>
      </div>
      {warn.length > 0 && (
        <div className="dec-warn" role="status">
          <span>
            {L} is {warn.join(', ')}: the reader hears a note {HEARS[0]}–{HEARS[1]} Hz, and in CW a station on frequency is at the pitch
          </span>
          <button className="btn" title={`Set ${L} to CW${pitch < HEARS[0] || pitch > HEARS[1] ? ', pitch 600 Hz' : ''}`} onClick={fix}>
            Fix
          </button>
        </div>
      )}
      <div className="dec-status cw-status">
        <span className={`cw-status-text ${st.status === 'error' ? 'dec-err' : ''}`}>{status}</span>
        {st.reading && st.wpm > 0 && (
          <span className="cw-measure" title="The speed heard over the last few seconds (PARIS words a minute)">
            <b>{Math.round(st.wpm)}</b> WPM
          </span>
        )}
        {st.reading && st.pitch > 0 && (
          <span className="cw-measure" title={`The note heard; a station on frequency is heard at the pitch, ${pitch} Hz`}>
            note <b>{Math.round(st.pitch)}</b> Hz
          </span>
        )}
        {cw && Math.abs(off) >= OFF_HZ && (
          <button className="btn cw-tuneto" title={`Tune ${Math.abs(off)} Hz, to put the station heard on the pitch`} onClick={() => tuneToNote(st.pitch)}>
            {off > 0 ? '+' : '−'}
            {Math.abs(off)} Hz: tune to it
          </button>
        )}
      </div>
      <CwWaterfall inst={inst} pitch={pitch} heard={st.reading ? st.pitch : 0} onPick={tuneToNote} cw={cw} pass={passband(p, pitch)} />
      <CwText
        st={st}
        onClear={() => inst?.clear()}
        onCall={(c) => M.setCall(c)}
        onCallShift={(c) => setMsg((m) => (m && !m.endsWith(' ') ? `${m} ` : m) + `${c} `)}
      />
      <CwSend rx={rx} L={L} inst={inst} heardWpm={st.wpm} msg={msg} setMsg={setMsg} win={rootRef.current?.ownerDocument.defaultView ?? null} />
    </div>
    </MarkCtx.Provider>
  );
}

function CwWaterfall({
  inst,
  pitch,
  heard,
  onPick,
  cw,
  pass,
}: {
  inst: CwInstance | undefined;
  pitch: number;
  heard: number;
  onPick: (hz: number) => void;
  cw: boolean;
  pass: [number, number] | null;
}) {
  const maker = useRef<FtWfLines | null>(null);
  const passKey = pass ? `${pass[0]}:${pass[1]}` : '';
  const lines = useMemo(
    () => () => {
      const l = new FtWfLines(60_000, 600, { n: 4096, loHz: LO_HZ, hiHz: HI_HZ }, PLAIN);
      maker.current = l;
      l.setFloorBand(floorBandOf(pass, LO_HZ, HI_HZ));
      return l;
    },
    // (made once; the floor's band follows the filter below)
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );
  // (the floor from the passband only, while it's narrower than the view: a 500 Hz CW filter's stopband is silence)
  useEffect(() => {
    maker.current?.setFloorBand(floorBandOf(pass, LO_HZ, HI_HZ));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [passKey]);
  const { wrapRef, cvRef } = useWaterfall(inst, lines, WF_HEIGHT, useLut());
  const [hover, setHover] = useState<number | null>(null);
  const hzAt = (clientX: number) => {
    const b = wrapRef.current!.getBoundingClientRect();
    return LO_HZ + Math.max(0, Math.min(1, (clientX - b.left) / b.width)) * (HI_HZ - LO_HZ);
  };
  const pct = (hz: number) => `${((hz - LO_HZ) / (HI_HZ - LO_HZ)) * 100}%`;
  const view = passInView(pass);
  return (
    <div
      className="ftwf cwwf"
      ref={wrapRef}
      title={cw ? 'Click: tune the note clicked to the pitch' : 'Click: tune to the note clicked, in CW'}
      onPointerDown={(e) => {
        if (e.button === 0) onPick(Math.round(hzAt(e.clientX)));
      }}
      onPointerMove={(e) => setHover(Math.round(hzAt(e.clientX)))}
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
        {/* (what the reader can't hear: veiled) */}
        <div className="cwwf-deaf" style={{ left: 0, width: pct(HEARS[0]) }} title={`The reader hears notes ${HEARS[0]}–${HEARS[1]} Hz`} />
        <div className="cwwf-deaf" style={{ left: pct(HEARS[1]), right: 0 }} title={`The reader hears notes ${HEARS[0]}–${HEARS[1]} Hz`} />
        {/* (the receiver's passband, as its filter is now: an edge outside the view isn't drawn) */}
        {view && (
          <div
            className={`cwwf-pass ${view[0] > LO_HZ ? 'lo' : ''} ${view[1] < HI_HZ ? 'hi' : ''}`}
            style={{ left: pct(view[0]), width: `${((view[1] - view[0]) / (HI_HZ - LO_HZ)) * 100}%` }}
            title={`The receiver's passband: ${Math.round(pass![0])}–${Math.round(pass![1])} Hz`}
          />
        )}
        {cw && <div className="ftwf-mark ftwf-tx" style={{ left: pct(pitch), width: '2px' }} title={`Pitch ${pitch} Hz`} />}
        {heard > 0 && <div className="ftwf-mark cwwf-heard" style={{ left: pct(heard), width: '2px' }} title={`Heard ${Math.round(heard)} Hz`} />}
      </div>
    </div>
  );
}

/** The band and mode a window's calls are marked for (worked before, dupe: the logbook's). */
export const MarkCtx = createContext<{ band: string; mode: string } | null>(null);

/** A call clicked: `onCall`; Shift+click: `onCallShift`, if given. */
type CallClick = { onCall?: (call: string) => void; onCallShift?: (call: string) => void };

function Word({ w, sure, onCall, onCallShift }: { w: string; sure: string } & CallClick) {
  const kind = wordKind(w);
  const at = useContext(MarkCtx);
  const mark = LB.useMark(kind === 'call' && at ? w : '', at?.band ?? '', at?.mode ?? '');
  const unsure = [...sure].some((d) => d < SURE);
  const body = unsure
    ? [...w].map((ch, i) =>
        (sure[i] ?? '9') < SURE ? (
          <span key={i} className="cw-unsure" title={`“${ch}”: ${Number(sure[i]) * 10}–${Number(sure[i]) * 10 + 10}% sure`}>
            {ch}
          </span>
        ) : (
          ch
        ),
      )
    : w;
  let title: string | undefined;
  if (kind === 'call') {
    const e = cty.lookup(w);
    title =
      (e ? `${w}: ${e.name} (${e.prefix}) · ${e.continent} · CQ ${e.cq} · ITU ${e.itu}` : w) +
      (mark ? ` · ${LF.MARK_TITLE[mark]}` : '') +
      (onCall ? ' · click: their call, for {CALL}' : '') +
      (onCallShift ? ' · Shift+click: into the message' : '');
  } else if (kind === 'abbr') title = `${w}: ${meaning(w)}`;
  return (
    <span
      className={`cw-${kind}${mark ? ` wk-${mark}` : ''}`}
      title={title}
      onClick={
        kind === 'call'
          ? (ev) => {
              // (looked up too, while the lookup window is open)
              qrz.clicked(w);
              if (ev.shiftKey && onCallShift) onCallShift(w);
              else onCall?.(w);
            }
          : undefined
      }
    >
      {kind === 'call' && cty.lookup(w) ? <span className="flag">{cty.flag(cty.lookup(w)!.iso2)}</span> : null}
      {body}
      {mark && <sup className={`wk wk-${mark}`}>{LF.MARK_LABEL[mark]}</sup>}
    </span>
  );
}

export function Words({ text, sure, onCall, onCallShift }: { text: string; sure: string } & CallClick) {
  const out: ReactElement[] = [];
  let at = 0;
  for (const [i, w] of text.split(' ').entries()) {
    if (i > 0) out.push(<Fragment key={`s${i}`}> </Fragment>);
    if (w) out.push(<Word key={i} w={w} sure={sure.slice(at, at + w.length)} onCall={onCall} onCallShift={onCallShift} />);
    at += w.length + 1;
  }
  return <>{out}</>;
}

function CwText({ st, onClear, onCall, onCallShift }: { st: CwState; onClear: () => void } & CallClick) {
  const box = useRef<HTMLDivElement>(null);
  const [follow, setFollow] = useState(true);
  const [copied, setCopied] = useState(false);
  // Kept at the newest text, unless scrolled back.
  useLayoutEffect(() => {
    const b = box.current;
    if (b && follow) b.scrollTop = b.scrollHeight;
  }, [st.lines, st.pending, follow]);
  const empty = st.lines.every((l) => l.text === '') && !st.pending;
  const readAt = readingLine(st.lines, Date.now());
  const live = st.status === 'ready';
  const copy = () => {
    const text = st.lines
      .filter((l) => l.text)
      .map((l) => `${hhmm(l.atMs)} ${khz(l.freqHz)} ${l.tx ? 'TX ' : ''}${l.text}`)
      .join('\n');
    const nav = box.current?.ownerDocument.defaultView?.navigator ?? navigator;
    void nav.clipboard?.writeText(text).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    });
  };
  return (
    <>
      <div className="dec-tools">
        <span className="dec-count">
          {st.lines.filter((l) => l.text).length} line{st.lines.filter((l) => l.text).length === 1 ? '' : 's'}
        </span>
        {!follow && (
          <button className="btn" onClick={() => setFollow(true)}>
            Newest
          </button>
        )}
        <button className="btn" onClick={copy} disabled={empty} title="The text read, a line for each frequency (UTC, kHz)">
          {copied ? 'Copied' : 'Copy'}
        </button>
        <button className="btn" onClick={onClear} disabled={empty}>
          Clear
        </button>
      </div>
      <div
        className="dec-panes cw-lines"
        ref={box}
        aria-live="polite"
        onScroll={(e) => {
          const b = e.currentTarget;
          setFollow(b.scrollHeight - b.scrollTop - b.clientHeight < 24);
        }}
      >
        {st.lines.map((l: CwLine, i) => {
          if (l.tx) return <SentLine key={`${l.atMs}:${i}`} l={l} />;
          const reading = i === readAt;
          if (!l.text && !reading) return null;
          return (
            <div key={`${l.atMs}:${i}`} className={`cw-line ${reading && live ? 'live' : ''}`}>
              <span className="cw-at">{hhmm(l.atMs)}</span>
              <span className="cw-freq">{khz(l.freqHz)}</span>
              <span className="cw-text">
                <Words text={l.text} sure={l.sure} onCall={onCall} onCallShift={onCallShift} />
                {reading && st.pending && (
                  <span className="cw-pending">
                    <Words text={st.pending} sure={st.pendingSure} />
                  </span>
                )}
                {reading && live && <span className="cw-caret" aria-hidden="true" />}
              </span>
            </div>
          );
        })}
        {readAt === st.lines.length && (st.pending || live) && (
          <div className={`cw-line ${live ? 'live' : ''}`}>
            <span className="cw-at">{hhmm(Date.now())}</span>
            <span className="cw-freq">{khz(st.lines.at(-1)?.freqHz ?? 0)}</span>
            <span className="cw-text">
              {st.pending && (
                <span className="cw-pending">
                  <Words text={st.pending} sure={st.pendingSure} />
                </span>
              )}
              {live && <span className="cw-caret" aria-hidden="true" />}
            </span>
          </div>
        )}
        {empty && st.status !== 'error' && <p className="cw-hint">{st.status === 'loading' ? 'Fetching the reader’s network (15 MB, once).' : 'Text appears here as it is read.'}</p>}
      </div>
    </>
  );
}

/** Where the text being read shows: the newest read line; after our sending, the line before it while what's read
 * is of what was heard before (as the decoder places it), then a new one (`lines.length`). */
export function readingLine(lines: CwLine[], now: number): number {
  const last = lines[lines.length - 1];
  if (!last?.tx) return lines.length - 1;
  if (now >= lineEnd(last) + BEHIND_MS) return lines.length;
  let i = lines.length - 1;
  while (i >= 0 && lines[i]!.tx) i--;
  return i >= 0 ? i : lines.length;
}

/** A line we sent: what has gone out, then what's still to go (faint). */
function SentLine({ l }: { l: CwLine }) {
  const n = l.tx!.sent;
  return (
    <div className="cw-line cw-tx">
      <span className="cw-at">{hhmm(l.atMs)}</span>
      <span className="cw-freq" title={`Sent at ${l.tx!.wpm} WPM`}>
        TX
      </span>
      <span className="cw-text">
        {l.text.slice(0, n)}
        {n < l.text.length && <span className="cw-queued">{l.text.slice(n)}</span>}
        {l.tx!.stopped && <span className="cw-stopped"> (stopped)</span>}
      </span>
    </div>
  );
}

/** The message bar: text sent on this receiver (Enter), at the transmitter's set speed or the speed heard (Match);
 * Esc or Stop drops what's still to go. Sending needs the transmitter on this receiver, in CW. */
function CwSend({
  rx,
  L,
  inst,
  heardWpm,
  msg,
  setMsg,
  win,
}: {
  rx: number;
  L: string;
  inst: CwInstance | undefined;
  heardWpm: number;
  msg: string;
  setMsg: (m: string) => void;
  win: Window | null;
}) {
  const receivers = useStore((s) => s.receivers);
  const selectedRx = useStore((s) => s.selectedRx);
  const txRx = useStore((s) => s.txRx);
  const [match, setMatch] = useState(() => P.get('cwMatch'));
  const [wpm, setWpm] = useState(() => txctl.get()?.cwWpm() ?? 20);
  // (the set speed, as the Transmit panel last had it: it may be changed there)
  useEffect(() => {
    const t = setInterval(() => {
      const w = txctl.get()?.cwWpm();
      if (w !== undefined) setWpm(w);
    }, 1000);
    return () => clearInterval(t);
  }, []);
  const ids = Object.keys(receivers).map(Number);
  const txId = V.txReceiver(ids, selectedRx, txRx);
  const here = txId === rx;
  const cw = isCw(receivers[rx]?.params?.mode);
  const heard = Math.round(heardWpm);
  const at = match && heard > 0 ? heard : wpm;
  const [lamp, setLamp] = useState(() => P.get('cwTurn'));
  const station = useStation();
  const bookCall = LB.useLog((s) => LB.activeBook(s)?.station_call ?? '');
  const their = useSyncExternalStore(M.subscribeCall, () => M.getCall());
  const source = useMemo(() => inst && { get: inst.get, cw: inst.over }, [inst]);
  const { turn, cue, key: lampKey } = useTurn(inst, lamp && cw, { me: station.call || bookCall, their, split: !here });

  /** Text to the transmitter (at the speed heard, if matching): whether it went. */
  const sendText = (t: string): boolean => {
    const text = t.replace(/\s+/g, ' ').trim();
    if (!text) return false;
    const c = txctl.get();
    const why = c ? c.cwSend(`${text} `, match && heard > 0 ? heard : 0) : 'the transmitter isn’t ready (no radio?)';
    if (why) notify(`Not sent: ${why}`);
    return !why;
  };
  const send = () => {
    if (sendText(msg)) setMsg('');
  };
  const stop = () => txctl.get()?.cwStop();
  const makeTx = () => vfoctl.transmitOn(rx);

  const tL = txId !== null ? V.letter(ids, txId) : '';
  return (
    <div className="cw-send">
      {!here && (
        <div className="cw-send-note">
          <span>{txId === null ? 'No receiver transmits.' : `The transmitter is on ${tL}.`}</span>
          <button className="btn" onClick={makeTx} title={`Transmit on ${L}, so what you type here goes out on its frequency`}>
            Transmit on {L}
          </button>
        </div>
      )}
      {/* The message memories and their call box (the Transmit panel's too: the same ones; a call clicked above fills
          the box) */}
      <FillRow inst={source} book={M.CW_BOOK} hz={dialNow(rx)} sameHz={SAME_HZ} keyed={() => useStore.getState().tx?.keyed ?? false} can={here && cw} />
      <CwMemories active={here && cw} can={here && cw} onSend={(t) => void sendText(t)} onStop={stop} win={win} cue={cue} />
      <div className="cw-send-row">
        {lamp && cw && <TurnLamp turn={turn} lampKey={lampKey} />}
        <input
          className="cw-send-input"
          value={msg}
          disabled={!here || !cw}
          placeholder={!here ? `Transmit on ${L} to send` : !cw ? `Set ${L} to CW to send` : `Message: Enter sends at ${at} WPM, Esc stops (prosigns <AR> <SK> <BT>)`}
          spellCheck={false}
          autoCapitalize="characters"
          onChange={(e) => setMsg(e.target.value.toUpperCase())}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              send();
            } else if (e.key === 'Escape') {
              e.preventDefault();
              stop();
            }
          }}
        />
        <button className="btn" disabled={!here || !cw || !msg.trim()} onClick={send}>
          Send
        </button>
        <button className="btn" disabled={!here || !cw} onClick={stop} title="Stop sending: what's still to go is dropped (Esc)">
          Stop
        </button>
        <label className="cw-send-wpm" title="The transmitter's CW speed (also the Transmit panel's)">
          <NumberBox
            min={5}
            max={50}
            value={wpm}
            disabled={match && heard > 0}
            label="CW speed"
            onChange={(w) => {
              setWpm(w);
              txctl.get()?.setCwWpm(w);
            }}
          />
          WPM
        </label>
        <label className="dec-check" title={heard > 0 ? `Send at the speed heard, ${heard} WPM` : 'Send at the speed heard (none yet: the set speed until then)'}>
          <input
            type="checkbox"
            checked={match}
            onChange={(e) => {
              setMatch(e.target.checked);
              P.put('cwMatch', e.target.checked);
            }}
          />
          Match{match ? (heard > 0 ? ` ${heard}` : ' (none heard)') : ''}
        </label>
        <label className="dec-check" title="A lamp that says whose turn it is, from what the decoder reads, and marks the message that fits. It never sends">
          <input
            type="checkbox"
            checked={lamp}
            onChange={(e) => {
              setLamp(e.target.checked);
              P.put('cwTurn', e.target.checked);
            }}
          />
          Turn
        </label>
      </div>
    </div>
  );
}
