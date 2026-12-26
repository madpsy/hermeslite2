// A PSK decoder's window (rendered into its pop-out by App): PSK31, PSK63 and QPSK31. The top as RTTY's (the
// receiver's letter and frequency, a band's dial, Lossless, Stop; a warning, with Fix, when the receiver isn't in
// USB), the mode, and what's being read (signal to noise, frequency, how cleanly it's sent). The waterfall, each
// signal in the passband marked on it; under it the same signals as a list, each with its text as it's read, those
// calling CQ, and those calling us, marked. A click on either works that signal: its text goes on in the conversation
// from what it had said already, its call goes into the call box, and what's sent goes out where it is. The message
// bar and memories as RTTY's; a plain warning when the transmitter is cutting the signal's peaks. The receivers run
// in the main window (engine/decoders/psk.ts), so they go on with this window closed.

import { entitle } from '../engine/windows';
import { memo, useContext, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import { RX0, type PskInstance, type PskSignal, type PskState } from '../engine/decoders/psk';
import * as B from '../engine/pskband';
import * as datatx from '../engine/datatx';
import * as M from '../engine/cwmem';
import * as PS from '../engine/pskset';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as cty from '../engine/cty';
import { useStation } from '../engine/station';
import { RxTuning } from './PopoutBar';
import { Mode } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import * as tunectl from './tunectl';
import { MarkCtx } from './CwWindow';
import { FillRow, dialNow } from './FillRow';
import { Conversation, SendBar, TextWaterfall, khz } from './TextMode';
import { passband } from './cwpass';
import { openQsos } from './FtQsos';
import { Toggle } from './controls';

const NONE: PskState = { status: 'loading', lines: [], rx: RX0, tx: 'idle', signals: [], overs: [] };
const noSub = () => () => {};
const noGet = () => NONE;

const LO_HZ = 100;
const HI_HZ = 3100;
const TICKS = [500, 1000, 1500, 2000, 2500, 3000];
/** A signal's text shown in the list, characters at most (its row shows what fits). */
const ROW_CHARS = 90;
/** The peaks cut by more than this are said, dB. */
const LIMIT_DB = 0.3;

function useInstance(rx: number): PskInstance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.pskInstance(rx);
}

/** The most the transmitter has cut the peaks of the over on the air, or of the last one, dB. */
function useLimited(onAir: boolean): number {
  const [most, setMost] = useState(0);
  const now = useSyncExternalStore(datatx.onDrive, datatx.limitingDb);
  useEffect(() => {
    if (onAir) setMost(0);
  }, [onAir]);
  useEffect(() => {
    if (onAir) setMost((m) => Math.max(m, now));
  }, [onAir, now]);
  return most;
}

export function PskWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'psk' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const rootRef = useRef<HTMLDivElement>(null);
  const [msg, setMsg] = useState('');
  const [, setNow] = useState(0);
  useEffect(() => {
    const stop = cty.onReady(() => setNow(Date.now()));
    return () => void stop();
  }, []);
  const limited = useLimited(st.tx !== 'idle');
  const msgs = PS.usePskSet();
  const bookCall = LB.useLog((b) => LB.activeBook(b)?.station_call ?? '');
  const me = useStation().call || bookCall;

  const ids = Object.keys(receivers).map(Number);
  const L = r ? V.letter(ids, rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const p = r?.params;
  const usb = p?.mode === Mode.USB;
  const mode = D.PSK_NAME[spec?.opts.mode ?? 'psk31'];

  const radio = useRadioName();
  useEffect(() => {
    entitle(rootRef.current?.ownerDocument, `${mode} · ${L} ${khz(dial)} kHz · ${radio}`);
  }, [mode, L, dial, radio]);

  // A signal picked before it had said its call: the call, once it does (if the box is still empty).
  const wanted = useRef(false);
  const last = st.lines.at(-1);
  useEffect(() => {
    if (!wanted.current || !last || last.tx) return;
    if (M.getCall(M.PSK_BOOK)) wanted.current = false;
    else {
      const who = B.whoIs(last.text);
      if (who && who.call !== me) {
        wanted.current = false;
        M.setCall(who.call, M.PSK_BOOK);
      }
    }
  }, [last, me]);

  if (!spec) return <div className="decwin" ref={rootRef} />;
  const o = spec.opts;
  const set = (ch: Partial<D.PskOpts>) => decwin.update(rx, (s) => (s.kind === 'psk' ? { ...s, opts: D.cleanPsk({ ...s.opts, ...ch }) } : s));

  // Not USB: to USB (from LSB, the dial 3 kHz down, so what was heard at 1.5 kHz is still there).
  const fix = () => {
    if (p?.mode === Mode.LSB) tunectl.tuneTo(rx, tunectl.dialOf(rx) - 3000, { mode: Mode.USB });
    else decwin.fixReceiver(rx);
  };

  /** To the signal: read in the conversation, answered where it is, its call in the call box (another station's: out
   * of it, whether or not this one has said its own yet). */
  const work = (s: PskSignal) => {
    const same = inst?.reads(s);
    const opts = inst?.pick(s.id);
    set(opts ?? { hz: s.hz, mode: s.mode });
    const who = B.whoIs(s.text);
    const call = who && who.call !== me ? who.call : '';
    if (call || !same) M.setCall(call, M.PSK_BOOK);
    wanted.current = !call;
  };
  // A click on the waterfall: the signal there, else there itself (where one may start, or to call CQ).
  const pick = async (hz: number) => {
    const f = await inst?.near(hz);
    const s = f?.id !== undefined ? inst?.get().signals.find((x) => x.id === f.id) : undefined;
    if (s) return work(s);
    set(f ? { hz: f.hz, ...(f.mode ? { mode: f.mode } : {}) } : { hz });
    M.setCall('', M.PSK_BOOK);
    wanted.current = true;
  };

  const rxs = st.rx;
  const tx = inst?.txAs();
  const onDial = D.PSK_DIALS.find((h) => Math.abs(h - dial) < 5) ?? null;
  const status =
    st.status === 'error'
      ? `The receiver failed: ${st.error ?? 'unknown'}${/fetch|404|wasm/i.test(st.error ?? '') ? ' (this build has no PSK receiver: npm run build-psk)' : ''}`
      : st.status === 'loading'
        ? 'Loading the PSK receiver…'
        : '';

  return (
    <MarkCtx.Provider value={{ band: LF.bandOf(dial), mode }}>
      <div className="decwin psk" ref={rootRef}>
        <div className="decbar" role="group" aria-label={`PSK on ${L}`}>
          <span className="popbar-id on" title={`Decoding receiver ${L}`}>
            {L}
          </span>
          <RxTuning rx={rx} />
          <select
            aria-label="Dial"
            title={st.tx !== 'idle' ? 'Not while transmitting' : "Tune to a band's usual PSK31 dial (USB, set for the decoder)"}
            value={onDial ?? ''}
            disabled={st.tx !== 'idle'}
            onChange={(e) => {
              const hz = Number(e.target.value);
              if (hz) decwin.tuneToDial(rx, hz);
            }}
          >
            {onDial === null && <option value="">Band…</option>}
            {D.PSK_DIALS.map((hz) => (
              <option key={hz} value={hz}>
                {D.bandOf(hz)} {(hz / 1e6).toFixed(3)}
              </option>
            ))}
          </select>
          <button className="btn" title="The QSOs heard going on (a table or a map), the stations heard and who hears me (on a map): their own window, as FT8's" onClick={() => openQsos(rx)}>
            QSOs &amp; map
          </button>
          <label className="dec-check" title="The receiver's audio uncompressed (PCM, 12 kHz, ~190 kb/s) while it decodes: Opus loses weak signals">
            <input type="checkbox" checked={spec.lossless} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
            Lossless
          </label>
          <button className="btn dec-stop" title={`Stop decoding ${L} (closes this window)`} onClick={() => decwin.detach(rx)}>
            Stop
          </button>
        </div>
        {p && !usb && (
          <div className="dec-warn" role="status">
            <span>
              {L} is in {(p.mode !== undefined && Mode[p.mode]) || 'another mode'}: PSK is read and sent on USB
            </span>
            <button className="btn" title={`Set ${L} to USB${p.mode === Mode.LSB ? ', the dial 3 kHz down' : ''}`} onClick={fix}>
              Fix
            </button>
          </div>
        )}
        <div className="dec-status rtty-status">
          <span className={`rtty-lock s${rxs.state}`} title="Reading: characters are coming; a signal: a carrier or an idle one, no text (yet)">
            {rxs.state === 2 ? 'READING' : rxs.state === 1 ? 'signal' : 'no signal'}
          </span>
          {rxs.state > 0 && (
            <span className="cw-measure" title="Signal to noise, the noise taken in 3 kHz: PSK31 reads from about −11 dB">
              <b>{Math.round(rxs.snrDb)}</b> dB
            </span>
          )}
          <span className="cw-measure" title={o.afc ? 'Where it listens in the audio (AFC on: it follows the station)' : 'Where it listens in the audio'}>
            {Math.round(rxs.state > 0 ? rxs.hz : o.hz)} Hz
          </span>
          {rxs.imd && <Imd imd={rxs.imd} />}
          {rxs.state === 2 && rxs.reverse && o.mode === 'qpsk31' && (
            <span className="rtty-rev" title="The station's phases are the other way round (sent on the lower sideband): read so, and answered so">
              REV
            </span>
          )}
          {rxs.really && rxs.really !== o.mode && (
            <button className="btn psk-really" title={`Read it as ${D.PSK_NAME[rxs.really]}, and answer in it`} onClick={() => set({ mode: rxs.really!, hz: rxs.hz })}>
              This is {D.PSK_NAME[rxs.really]}: read it
            </button>
          )}
          <span className={`cw-status-text ${st.status === 'error' ? 'dec-err' : ''}`}>{status}</span>
        </div>
        <div className="txrow rtty-opts">
          <label className="txn" title="PSK31: the usual; PSK63: twice as fast; QPSK31: corrects errors, needs tuning closer. A signal picked sets it">
            <select aria-label="Mode" value={o.mode} disabled={st.tx !== 'idle'} onChange={(e) => set({ mode: e.target.value as D.PskMode })}>
              {D.PSK_MODES.map((m) => (
                <option key={m} value={m}>
                  {D.PSK_NAME[m]}
                </option>
              ))}
            </select>
          </label>
          {o.mode === 'qpsk31' && (
            <label className="txn" title="Read: whichever way round makes sense (Auto), or as set. Sent: as the station is read (Auto), or as set">
              <select aria-label="Sideband" value={o.sense} onChange={(e) => set({ sense: e.target.value as D.RttyPolarity })}>
                <option value="auto">Auto</option>
                <option value="normal">USB</option>
                <option value="reverse">LSB</option>
              </select>
            </label>
          )}
          <label className="txn" title="What's shown: only solid copy, what's readable, or everything (noise prints as junk)">
            Squelch
            <select value={o.squelch} onChange={(e) => set({ squelch: e.target.value as D.PskOpts['squelch'] })}>
              <option value="tight">Tight</option>
              <option value="normal">Normal</option>
              <option value="open">Open</option>
            </select>
          </label>
          <Toggle on={o.afc} label="AFC" title="Follow a drifting station; none read, look for one near where it's set" onChange={(v) => set({ afc: v })} />
        </div>
        <TextWaterfall
          inst={inst}
          lo={LO_HZ}
          hi={HI_HZ}
          ticks={TICKS}
          pass={passband(p, 0)}
          title="Click a signal to read and answer it"
          onPick={(hz) => void pick(hz)}
          marks={(pct) => (
            <>
              {st.signals.map((s) => (
                <div key={s.id} className="psk-tick" style={{ left: pct(s.hz) }} />
              ))}
              <div className="ftwf-mark rttywf-tone" style={{ left: pct(rxs.state > 0 ? rxs.hz : o.hz), width: '2px' }} title={`${Math.round(rxs.state > 0 ? rxs.hz : o.hz)} Hz`} />
            </>
          )}
        />
        <Signals signals={st.signals} me={me} reads={(s) => !!inst?.reads(s)} onWork={work} ready={st.status === 'ready'} />
        <Conversation
          st={st}
          hint="Click a signal, in the waterfall or the list, to read it here and answer it."
          onClear={() => inst?.clear()}
          onCall={(c) => M.setCall(c, M.PSK_BOOK)}
          onCallShift={(c) => setMsg((m) => (m && !m.endsWith(' ') ? `${m} ` : m) + `${c} `)}
        />
        <SendBar
          rx={rx}
          L={L}
          inst={inst}
          st={st}
          usb={usb}
          msg={msg}
          setMsg={setMsg}
          win={rootRef.current?.ownerDocument.defaultView ?? null}
          book={PS.bookOf(msgs)}
          logAs={mode}
          level="pskLevel"
          hold="pskHold"
          holdTitle="Keep the over going (idling) when what was typed has gone, until End"
          sendsAt={tx ? `Sends ${mode} at ${Math.round(tx.hz)} Hz in the audio${tx.reverse ? ', reversed' : ''}` : undefined}
          capitals={false}
          cut={limited > LIMIT_DB ? limited : 0}
        >
          {(can) => (
            <>
              <FillRow inst={inst} book={PS.bookOf(msgs)} hz={() => dialNow(rx)() + o.hz} sameHz={15} keyed={() => inst?.get().tx !== 'idle'} can={can} />
              <div className="txrow">
                <span className="st-l">Messages</span>
                <div className="seg" role="radiogroup" aria-label="Messages">
                  {(['chat', 'contest'] as const).map((k) => (
                    <button
                      key={k}
                      type="button"
                      role="radio"
                      aria-checked={msgs === k}
                      className={`btn ${msgs === k ? 'on' : ''}`}
                      title={`${k === 'chat' ? 'Messages for a chat: names, stations, 73' : 'Messages for a contest: CQ TEST, the exchange, TU'}. A contest’s logbook brings the contest’s; each set is edited by itself`}
                      onClick={() => PS.pickSet(LB.activeBook(LB.useLog.getState()), k)}
                    >
                      {k === 'chat' ? 'Chat' : 'Contest'}
                    </button>
                  ))}
                </div>
              </div>
            </>
          )}
        </SendBar>
      </div>
    </MarkCtx.Provider>
  );
}

export function Imd({ imd }: { imd: { db: number; best: boolean } }) {
  const says = B.imdSays(imd.db);
  const db = `${imd.db < 0 ? '−' : ''}${Math.abs(Math.round(imd.db))}`;
  return (
    <span
      className={`cw-measure psk-imd ${says}`}
      title={`Their signal's distortion (IMD), measured as it idles: −24 dB or lower is clean, over −18 dB their transmitter is overdriven${imd.best ? '. The noise hides the rest: at least this clean' : ''}`}
    >
      IMD {imd.best ? '≤' : ''}
      {db} dB{imd.best && says !== 'clean' ? '' : `: ${says}`}
    </span>
  );
}

/** The passband's signals, a row each: a click works it. While the pointer is over them no row moves. */
export function Signals({ signals, me, reads, onWork, ready }: { signals: PskSignal[]; me: string; reads: (s: PskSignal) => boolean; onWork: (s: PskSignal) => void; ready: boolean }) {
  const [held, setHeld] = useState(false);
  const had = useRef<(PskSignal & { gone?: boolean })[]>([]);
  const rows = B.rowsOf(had.current, signals, held);
  had.current = rows;
  return (
    <div className="psk-sigs" role="group" aria-label="Signals in the passband" onPointerEnter={() => setHeld(true)} onPointerLeave={() => setHeld(false)}>
      {rows.map((s) => (
        <Row key={s.id} s={s} me={me} on={reads(s)} onWork={onWork} />
      ))}
      {rows.length === 0 && <p className="cw-hint">{ready ? 'No PSK signals heard yet: each one in the passband is listed here with its text.' : ' '}</p>}
    </div>
  );
}

export const Row = memo(
  function Row({ s, me, on, onWork }: { s: PskSignal & { gone?: boolean }; me: string; on: boolean; onWork: (s: PskSignal) => void }) {
    const who = B.whoIs(s.text);
    const toMe = !!me && who?.to === me;
    const mark = LB.useMark(who?.call ?? '', useContext(MarkCtx)?.band ?? '', D.PSK_NAME[s.mode]);
    const e = who ? cty.lookup(who.call) : null;
    const t = B.lastOf(s.text, s.sure, ROW_CHARS);
    return (
      <button
        type="button"
        className={`psk-sig ${on ? 'on' : ''} ${s.gone ? 'gone' : ''} ${toMe ? 'tome' : who?.cq ? 'cq' : ''}`}
        aria-pressed={on}
        title={`${D.PSK_NAME[s.mode]} at ${Math.round(s.hz)} Hz, ${Math.round(s.snrDb)} dB${who ? `: ${who.call}${e ? `, ${e.name}` : ''}${mark ? `, ${LF.MARK_TITLE[mark]}` : ''}` : ''}${s.gone ? ' (gone)' : ''}. Click: read it and answer it`}
        onClick={() => onWork(s)}
      >
        <span className="psk-hz">{Math.round(s.hz)}</span>
        <span className="psk-snr">{Math.round(s.snrDb)}</span>
        <span className="psk-who">
          {who && (
            <>
              {e && <span className="flag">{cty.flag(e.iso2)}</span>}
              {who.call}
              {mark && <sup className={`wk wk-${mark}`}>{LF.MARK_LABEL[mark]}</sup>}
            </>
          )}
        </span>
        <span className="psk-tag">{toMe ? 'YOU' : who?.cq ? 'CQ' : ''}</span>
        <span className="psk-mode">{s.mode === 'psk31' ? '' : D.PSK_NAME[s.mode].replace('PSK', '')}</span>
        <span className="psk-said">
          <bdi>{t.text}</bdi>
        </span>
      </button>
    );
  },
  (a, b) => a.s === b.s && a.me === b.me && a.on === b.on,
);
