// An RTTY decoder's window (rendered into its pop-out by App): the receiver's letter and frequency, Lossless, Stop; a
// warning (with Fix) when the receiver isn't in USB; the receiver's settings (speed, shift, polarity, unshift on space,
// AFC) and state (locked, signal to noise, the tones as tuned, reversed); a waterfall of the audio with the two tones
// marked (a click finds the pair there and tunes the receiver's tones to it); and the conversation: each over a line,
// what was read (calls, with their country, and the usual abbreviations marked) and what we sent, as it went out. Under
// it the message bar: what's typed goes out on Enter (more while it's sending goes on the same over), the memories
// (their keys), End (the rest, then off), Halt (Esc), Hold (keep sending diddles until End), the level. The receiver runs in
// the main window (engine/decoders/rtty.ts), so it goes on with this window closed.

import { entitle } from '../engine/windows';
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { create } from '@bufbuild/protobuf';
import { useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import { SAME_HZ, type RttyInstance, type RttyState } from '../engine/decoders/rtty';
import * as M from '../engine/cwmem';
import { RxTuning } from './PopoutBar';
import { Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import * as cty from '../engine/cty';
import * as tunectl from './tunectl';
import { MarkCtx } from './CwWindow';
import * as LF from '../engine/logfields';
import { RttyAutoRow } from './RttyAuto';
import { FillRow, dialNow } from './FillRow';
import { rttySure } from '../engine/autofill';
import { Conversation, SendBar, TextWaterfall, khz } from './TextMode';
import { passband } from './cwpass';
import { openQsos } from './FtQsos';
import { Toggle } from './controls';

const NONE: RttyState = { status: 'loading', lines: [], rx: { state: 0, hiHz: 0, snrDb: 0, reverse: false, quality: 0, afcHz: 0 }, tx: 'idle' };
const noSub = () => () => {};
const noGet = () => NONE;

const LO_HZ = 300;
const HI_HZ = 2700;
const TICKS = [500, 750, 1000, 1250, 1500, 1750, 2000, 2250, 2500];

function useInstance(rx: number): RttyInstance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.rttyInstance(rx);
}

export function RttyWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'rtty' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const rootRef = useRef<HTMLDivElement>(null);
  // (the message box here: a Shift+clicked call goes into it)
  const [msg, setMsg] = useState('');
  /** Working QSOs by itself (its own filling in and logging). */
  const [busy, setBusy] = useState(false);
  const source = useMemo(() => inst && { get: inst.get, sure: rttySure }, [inst]);
  const [, setNow] = useState(0);
  useEffect(() => {
    const stop = cty.onReady(() => setNow(Date.now()));
    return () => void stop();
  }, []);

  const ids = Object.keys(receivers).map(Number);
  const L = r ? V.letter(ids, rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const p = r?.params;
  const usb = p?.mode === Mode.USB;

  const radio = useRadioName();
  useEffect(() => {
    const doc = rootRef.current?.ownerDocument;
    entitle(doc, `RTTY · ${L} ${khz(dial)} kHz · ${radio}`);
  }, [L, dial, radio]);

  if (!spec) return <div className="decwin" ref={rootRef} />;
  const o = spec.opts;
  const set = (ch: Partial<D.RttyOpts>) => decwin.update(rx, (s) => (s.kind === 'rtty' ? { ...s, opts: D.cleanRtty({ ...s.opts, ...ch }) } : s));

  // Not USB: to USB (from LSB, the dial 3 kHz down, so what was heard at 1.5 kHz is still there).
  const fix = () => {
    if (p?.mode === Mode.LSB) tunectl.tuneTo(rx, tunectl.dialOf(rx) - 3000, { mode: Mode.USB });
    else
      useStore.getState().send({
        case: 'receiverUpdate',
        value: { receiverId: rx, params: create(ReceiverParamsSchema, { mode: Mode.USB, lowHz: D.SEARCH[0], highHz: D.SEARCH[1] }) },
      } as never);
  };

  const rxs = st.rx;
  const hi = rxs.hiHz > 0 ? rxs.hiHz : o.markHz;
  const tones = inst?.txTones();
  let status: string;
  if (st.status === 'error') status = `The receiver failed: ${st.error ?? 'unknown'}${/fetch|404|wasm/i.test(st.error ?? '') ? ' (this build has no RTTY receiver: npm run build-rtty)' : ''}`;
  else if (st.status === 'loading') status = 'Loading the RTTY receiver…';
  else status = '';

  // A click on the waterfall: the pair of tones there (the one clicked either of them), else the click as their middle.
  const pick = async (hz: number) => {
    const found = inst ? await inst.find(hz + o.shift / 2, o.shift / 2 + 40) : null;
    set({ markHz: Math.round((found ?? hz + o.shift / 2) * 10) / 10 });
  };

  return (
    <MarkCtx.Provider value={{ band: LF.bandOf(dial), mode: 'RTTY' }}>
    <div className="decwin" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`RTTY on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <RxTuning rx={rx} />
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
            {L} is in {(p.mode !== undefined && Mode[p.mode]) || 'another mode'}: RTTY is read and sent on USB (the mark the higher tone)
          </span>
          <button className="btn" title={`Set ${L} to USB${p.mode === Mode.LSB ? ', the dial 3 kHz down' : ''}`} onClick={fix}>
            Fix
          </button>
        </div>
      )}
      <div className="dec-status rtty-status">
        <span className={`rtty-lock s${rxs.state}`} title="Locked: characters are being framed; a signal: tones heard, not (yet) framed">
          {rxs.state === 2 ? 'LOCKED' : rxs.state === 1 ? 'signal' : 'no signal'}
        </span>
        {rxs.state > 0 && (
          <span className="cw-measure" title="Signal to noise, the noise taken in 3 kHz (as for FT8, but 3 kHz): RTTY reads from about −8 dB">
            <b>{Math.round(rxs.snrDb)}</b> dB
          </span>
        )}
        <span className="cw-measure" title={`The tones as tuned: mark ${Math.round(rxs.reverse ? hi - o.shift : hi)} Hz, space ${Math.round(rxs.reverse ? hi : hi - o.shift)} Hz${o.afc ? ' (the AFC follows the station)' : ''}`}>
          {Math.round(hi - o.shift)}/{Math.round(hi)} Hz
          {o.afc && Math.abs(rxs.afcHz) >= 1 && (
            <span className="rtty-afc">
              {' '}
              AFC {rxs.afcHz > 0 ? '+' : '−'}
              {Math.abs(Math.round(rxs.afcHz))}
            </span>
          )}
        </span>
        {rxs.state === 2 && rxs.reverse && (
          <span className="rtty-rev" title="The station's mark is the lower tone (reversed): read so">
            REV
          </span>
        )}
        <span className={`cw-status-text ${st.status === 'error' ? 'dec-err' : ''}`}>{status}</span>
      </div>
      <div className="txrow rtty-opts">
        <label className="txn" title="The speed: amateurs use 45.45 baud">
          <select value={o.baud} onChange={(e) => set({ baud: Number(e.target.value) })}>
            {D.RTTY_BAUDS.map((b) => (
              <option key={b} value={b}>
                {b} Bd
              </option>
            ))}
          </select>
        </label>
        <label className="txn" title="The shift between the tones: amateurs use 170 Hz">
          <select value={o.shift} onChange={(e) => set({ shift: Number(e.target.value) })}>
            {D.RTTY_SHIFTS.map((h) => (
              <option key={h} value={h}>
                {h} Hz
              </option>
            ))}
          </select>
        </label>
        <label className="txn" title="Read: whichever way round frames (Auto), or as set. Sent: reversed only if set so">
          <select value={o.polarity} onChange={(e) => set({ polarity: e.target.value as D.RttyPolarity })}>
            <option value="auto">Auto</option>
            <option value="normal">Normal</option>
            <option value="reverse">Reverse</option>
          </select>
        </label>
        <Toggle on={o.usos} label="USOS" title="Unshift on space: back to letters after a space (as most amateur software sends)" onChange={(v) => set({ usos: v })} />
        <Toggle on={o.afc} label="AFC" title="Follow a drifting station; unlocked, look for the tones near where they're set" onChange={(v) => set({ afc: v })} />
      </div>
      <TextWaterfall
        inst={inst}
        lo={LO_HZ}
        hi={HI_HZ}
        ticks={TICKS}
        pass={passband(p, 0)}
        title="Click a signal: the receiver's tones to it"
        onPick={(hz) => void pick(hz)}
        marks={(pct) => (
          <>
            <div className="rttywf-pair" style={{ left: pct(hi - o.shift), width: `${(o.shift / (HI_HZ - LO_HZ)) * 100}%` }} />
            <div className="ftwf-mark rttywf-tone" style={{ left: pct(hi - o.shift), width: '2px' }} title={`${Math.round(hi - o.shift)} Hz`} />
            <div className="ftwf-mark rttywf-tone" style={{ left: pct(hi), width: '2px' }} title={`${Math.round(hi)} Hz`} />
            {Math.abs(hi - o.markHz) >= 2 && <div className="ftwf-mark rttywf-set" style={{ left: pct(o.markHz), width: '1px' }} title={`Set: ${Math.round(o.markHz)} Hz (the AFC has moved it)`} />}
          </>
        )}
      />
      <Conversation
        st={st}
        hint="Text appears here as it is read: click a signal in the waterfall to tune to it."
        onClear={() => inst?.clear()}
        onCall={(c) => M.setCall(c, M.RTTY_BOOK)}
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
        book={M.RTTY_BOOK}
        level="rttyLevel"
        hold="rttyHold"
        holdTitle="Keep the over going (diddles) when what was typed has gone, until End"
        sendsAt={tones ? `Sends mark ${tones.markHz} Hz, space ${tones.reverse ? tones.markHz + o.shift : tones.markHz - o.shift} Hz` : undefined}
        capitals
      >
        {(can) => (
          <>
            <RttyAutoRow rx={rx} inst={inst} can={can} onBusy={setBusy} />
            <FillRow inst={source} book={M.RTTY_BOOK} hz={() => dialNow(rx)() + (inst?.opts.markHz ?? 0)} sameHz={SAME_HZ} keyed={() => inst?.get().tx !== 'idle'} can={can && !busy} />
          </>
        )}
      </SendBar>
    </div>
    </MarkCtx.Provider>
  );
}
