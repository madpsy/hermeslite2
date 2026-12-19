// An RTTY decoder's window (rendered into its pop-out by App): the receiver's letter and frequency, Lossless, Stop; a
// warning (with Fix) when the receiver isn't in USB; the receiver's settings (speed, shift, polarity, unshift on space,
// AFC) and state (locked, signal to noise, the tones as tuned, reversed); a waterfall of the audio with the two tones
// marked (a click finds the pair there and tunes the receiver's tones to it); and the conversation: each over a line,
// what was read (calls, with their country, and the usual abbreviations marked) and what we sent, as it went out. Under
// it the message bar: what's typed goes out on Enter (more while it's sending goes on the same over), the memories
// (their keys), End (the rest, then off), Halt (Esc), Hold (keep sending diddles until End), the level. The receiver runs in
// the main window (engine/decoders/rtty.ts), so it goes on with this window closed.

import { type ReactElement, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { create } from '@bufbuild/protobuf';
import { notify, useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import type { RttyInstance, RttyLine, RttyState } from '../engine/decoders/rtty';
import * as P from '../engine/prefs';
import * as M from '../engine/cwmem';
import { RxTuning } from './PopoutBar';
import { Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import * as cty from '../engine/cty';
import * as tunectl from './tunectl';
import { MarkCtx, Words } from './CwWindow';
import * as LF from '../engine/logfields';
import { CwMemories } from './CwMemories';
import { FtWfLines, PLAIN, floorBandOf } from '../engine/ftwf';
import { palette } from '../engine/palette';
import { useWaterfall } from './wfcanvas';
import { passband } from './cwpass';
import { openQsos } from './FtQsos';
import { Toggle } from './controls';

const NONE: RttyState = { status: 'loading', lines: [], rx: { state: 0, hiHz: 0, snrDb: 0, reverse: false, quality: 0, afcHz: 0 }, tx: 'idle' };
const noSub = () => () => {};
const noGet = () => NONE;
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
const khz = (hz: number) => (hz / 1e3).toFixed(2);

/** Under this ('0'..'9'), a character is shown as uncertain. */
const SURE = '1';
const LO_HZ = 300;
const HI_HZ = 2700;
const WF_HEIGHT = 110;
const LUT = palette('inferno');
const TICKS = [500, 750, 1000, 1250, 1500, 1750, 2000, 2250, 2500];
/** A line typed longer than this is broken at a space (the other end's screen, and a teleprinter's 72 columns). */
const WRAP = 68;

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
    if (doc) doc.title = `RTTY · ${L} ${khz(dial)} kHz · ${radio}`;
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
      <RttyWaterfall inst={inst} hi={hi} shift={o.shift} set={o.markHz} pass={passband(p, 0)} onPick={(hz) => void pick(hz)} />
      <RttyText
        st={st}
        onClear={() => inst?.clear()}
        onCall={(c) => M.setCall(c, M.RTTY_BOOK)}
        onCallShift={(c) => setMsg((m) => (m && !m.endsWith(' ') ? `${m} ` : m) + `${c} `)}
      />
      <RttySend rx={rx} L={L} inst={inst} st={st} usb={usb} msg={msg} setMsg={setMsg} win={rootRef.current?.ownerDocument.defaultView ?? null} />
    </div>
    </MarkCtx.Provider>
  );
}

/** The noise floor's band: the receiver's passband while it's narrower than the view. */
const floorBand = (pass: [number, number] | null) => floorBandOf(pass, LO_HZ, HI_HZ);

function RttyWaterfall({ inst, hi, shift, set, pass, onPick }: { inst: RttyInstance | undefined; hi: number; shift: number; set: number; pass: [number, number] | null; onPick: (hz: number) => void }) {
  const maker = useRef<FtWfLines | null>(null);
  const passKey = pass ? `${pass[0]}:${pass[1]}` : '';
  const lines = useMemo(
    () => () => {
      const l = new FtWfLines(60_000, 480, { n: 2048, loHz: LO_HZ, hiHz: HI_HZ }, PLAIN);
      maker.current = l;
      l.setFloorBand(floorBand(pass));
      return l;
    },
    // (made once; the floor's band follows the filter below)
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );
  useEffect(() => {
    maker.current?.setFloorBand(floorBand(pass));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [passKey]);
  const { wrapRef, cvRef } = useWaterfall(inst, lines, WF_HEIGHT, LUT);
  const [hover, setHover] = useState<number | null>(null);
  const hzAt = (clientX: number) => {
    const b = wrapRef.current!.getBoundingClientRect();
    return LO_HZ + Math.max(0, Math.min(1, (clientX - b.left) / b.width)) * (HI_HZ - LO_HZ);
  };
  const pct = (hz: number) => `${((hz - LO_HZ) / (HI_HZ - LO_HZ)) * 100}%`;
  return (
    <div
      className="ftwf rttywf"
      ref={wrapRef}
      title="Click a signal: the receiver's tones to it"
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
        <div className="rttywf-pair" style={{ left: pct(hi - shift), width: `${(shift / (HI_HZ - LO_HZ)) * 100}%` }} />
        <div className="ftwf-mark rttywf-tone" style={{ left: pct(hi - shift), width: '2px' }} title={`${Math.round(hi - shift)} Hz`} />
        <div className="ftwf-mark rttywf-tone" style={{ left: pct(hi), width: '2px' }} title={`${Math.round(hi)} Hz`} />
        {Math.abs(hi - set) >= 2 && <div className="ftwf-mark rttywf-set" style={{ left: pct(set), width: '1px' }} title={`Set: ${Math.round(set)} Hz (the AFC has moved it)`} />}
      </div>
    </div>
  );
}

/** A read line's text, its own lines kept. */
function ReadText({ text, sure, onCall, onCallShift }: { text: string; sure: string; onCall?: (c: string) => void; onCallShift?: (c: string) => void }) {
  const out: ReactElement[] = [];
  let at = 0;
  for (const [i, l] of text.split('\n').entries()) {
    if (i > 0) out.push(<br key={`b${i}`} />);
    out.push(<Words key={i} text={l} sure={sure.slice(at, at + l.length).replace(/./g, (d) => (d < SURE ? '0' : '9'))} onCall={onCall} onCallShift={onCallShift} />);
    at += l.length + 1;
  }
  return <>{out}</>;
}

function RttyText({ st, onClear, onCall, onCallShift }: { st: RttyState; onClear: () => void; onCall: (call: string) => void; onCallShift: (call: string) => void }) {
  const box = useRef<HTMLDivElement>(null);
  const [follow, setFollow] = useState(true);
  const [copied, setCopied] = useState(false);
  useLayoutEffect(() => {
    const b = box.current;
    if (b && follow) b.scrollTop = b.scrollHeight;
  }, [st.lines, follow]);
  const shown = st.lines.filter((l) => l.text);
  const empty = shown.length === 0;
  const live = st.status === 'ready';
  const copy = () => {
    const text = shown.map((l) => `${hhmm(l.atMs)} ${khz(l.freqHz)} ${l.tx ? 'TX ' : ''}${l.text.replace(/\n/g, '\n    ')}`).join('\n');
    const nav = box.current?.ownerDocument.defaultView?.navigator ?? navigator;
    void nav.clipboard?.writeText(text).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    });
  };
  const lastRead = (() => {
    for (let i = st.lines.length - 1; i >= 0; i--) if (!st.lines[i]!.tx) return i;
    return -1;
  })();
  return (
    <>
      <div className="dec-tools">
        <span className="dec-count">
          {shown.length} over{shown.length === 1 ? '' : 's'}
        </span>
        {!follow && (
          <button className="btn" onClick={() => setFollow(true)}>
            Newest
          </button>
        )}
        <button className="btn" onClick={copy} disabled={empty} title="The conversation, an over a paragraph (UTC, kHz)">
          {copied ? 'Copied' : 'Copy'}
        </button>
        <button className="btn" onClick={onClear} disabled={empty}>
          Clear
        </button>
      </div>
      <div
        className="dec-panes cw-lines rtty-lines"
        ref={box}
        aria-live="polite"
        onScroll={(e) => {
          const b = e.currentTarget;
          setFollow(b.scrollHeight - b.scrollTop - b.clientHeight < 24);
        }}
      >
        {st.lines.map((l: RttyLine, i) => {
          if (l.tx) return <SentLine key={`${l.atMs}:${i}`} l={l} />;
          const reading = i === lastRead && i === st.lines.length - 1;
          if (!l.text && !reading) return null;
          return (
            <div key={`${l.atMs}:${i}`} className={`cw-line ${reading && live ? 'live' : ''}`}>
              <span className="cw-at">{hhmm(l.atMs)}</span>
              <span className="cw-freq">{khz(l.freqHz)}</span>
              <span className="cw-text rtty-text">
                <ReadText text={l.text} sure={l.sure} onCall={onCall} onCallShift={onCallShift} />
                {reading && live && <span className="cw-caret" aria-hidden="true" />}
              </span>
            </div>
          );
        })}
        {empty && st.status !== 'error' && <p className="cw-hint">{st.status === 'loading' ? 'Loading the receiver.' : 'Text appears here as it is read: click a signal in the waterfall to tune to it.'}</p>}
      </div>
    </>
  );
}

/** A line we sent: what has gone out, then what's still to go (faint). */
function SentLine({ l }: { l: RttyLine }) {
  const n = l.tx!.sent;
  return (
    <div className="cw-line cw-tx">
      <span className="cw-at">{hhmm(l.atMs)}</span>
      <span className="cw-freq">TX</span>
      <span className="cw-text rtty-text">
        {l.text.slice(0, n)}
        {n < l.text.length && <span className="cw-queued">{l.text.slice(n)}</span>}
        {l.tx!.stopped && <span className="cw-stopped"> (stopped)</span>}
      </span>
    </div>
  );
}

/** Text broken at spaces into lines no longer than WRAP, `col` characters already on the current one. */
export function wrapLines(text: string, col: number): string {
  let out = '';
  let c = col;
  for (const w of text.split(/(\n| )/)) {
    if (w === '\n') {
      out += w;
      c = 0;
    } else if (w === ' ') {
      if (c > 0) {
        out += ' ';
        c++;
      }
    } else if (w) {
      if (c > 0 && c + w.length > WRAP) {
        out = out.replace(/ $/, '') + '\n';
        c = 0;
      }
      out += w;
      c += w.length;
    }
  }
  return out;
}

/** The message bar: Enter sends the line typed (on the over on the air, or starting one); the memories; End, Halt,
 * Hold; the level. Sending needs the transmitter on this receiver, in USB. */
function RttySend({
  rx,
  L,
  inst,
  st,
  usb,
  msg,
  setMsg,
  win,
}: {
  rx: number;
  L: string;
  inst: RttyInstance | undefined;
  st: RttyState;
  usb: boolean;
  msg: string;
  setMsg: (m: string) => void;
  win: Window | null;
}) {
  const receivers = useStore((s) => s.receivers);
  const selectedRx = useStore((s) => s.selectedRx);
  const txRx = useStore((s) => s.txRx);
  const [level, setLevel] = useState(() => P.get('rttyLevel'));
  const [hold, setHold] = useState(() => P.get('rttyHold'));
  useEffect(() => {
    if (inst) inst.hold = hold;
  }, [inst, hold]);
  const ids = Object.keys(receivers).map(Number);
  const txId = V.txReceiver(ids, selectedRx, txRx);
  const here = txId === rx;
  const can = here && usb && !!inst;
  const onAir = st.tx !== 'idle';

  // (where the other end's line is: what we've sent since our last newline)
  const col = () => {
    const last = st.lines.at(-1);
    if (!last?.tx || last.tx.done) return 0;
    return last.text.length - (last.text.lastIndexOf('\n') + 1);
  };
  const send = (text: string) => {
    if (!inst || !text) return;
    const why = inst.send(wrapLines(text, col()));
    if (why) notify(`Not sent: ${why}`);
  };
  const sendTyped = () => {
    const t = msg.replace(/\s+/g, ' ').trim();
    if (!t) return;
    send(`${t}\n`);
    setMsg('');
  };
  const makeTx = () => {
    const s = useStore.getState();
    if (s.tx?.keyed) return notify('Not while transmitting');
    if (s.txRx !== null && s.txRx in s.receivers) s.set({ txRx: rx === s.selectedRx ? null : rx });
    else s.set({ selectedRx: rx });
  };

  const tL = txId !== null ? V.letter(ids, txId) : '';
  const tones = inst?.txTones();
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
      {st.txError && <div className="dec-warn rtty-txerr">Not sent: {st.txError}</div>}
      <CwMemories active={can} can={can} onSend={send} onStop={() => inst?.halt()} book={M.RTTY_BOOK} win={win} />
      <div className="cw-send-row">
        <input
          className="cw-send-input"
          value={msg}
          disabled={!can}
          placeholder={!here ? `Transmit on ${L} to send` : !usb ? `Set ${L} to USB to send` : onAir ? 'More: Enter adds it to this over' : 'Message: Enter sends it, Esc stops'}
          spellCheck={false}
          autoCapitalize="characters"
          onChange={(e) => setMsg(e.target.value.toUpperCase())}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              sendTyped();
            } else if (e.key === 'Escape') {
              e.preventDefault();
              inst?.halt();
            }
          }}
        />
        <button className="btn" disabled={!can || !msg.trim()} onClick={sendTyped}>
          Send
        </button>
        <button className="btn" disabled={!onAir || st.tx === 'ending'} onClick={() => inst?.end()} title="End the over: what's still to go goes, then off">
          End
        </button>
        <button className={`btn ${onAir ? 'rtty-halt' : ''}`} disabled={!onAir} onClick={() => inst?.halt()} title="Stop now: what's still to go is dropped (Esc)">
          Halt
        </button>
        <Toggle
          on={hold}
          label="Hold"
          title="Keep the over going (diddles) when what was typed has gone, until End"
          onChange={(v) => {
            setHold(v);
            P.put('rttyHold', v);
          }}
        />
        <label className="cw-send-wpm" title="The level, from the transmitter's drive (dB)">
          <input
            type="range"
            min={-30}
            max={0}
            step={1}
            value={level}
            onChange={(e) => {
              const v = Number(e.target.value);
              setLevel(v);
              P.put('rttyLevel', v);
            }}
          />
          {level} dB
        </label>
        <span className={`rtty-txstate ${onAir ? 'on' : ''}`} title={tones ? `Sends mark ${tones.markHz} Hz, space ${tones.reverse ? tones.markHz + (inst?.opts.shift ?? 170) : tones.markHz - (inst?.opts.shift ?? 170)} Hz` : undefined}>
          {st.tx === 'starting' ? 'keying…' : st.tx === 'on' ? 'ON AIR' : st.tx === 'ending' ? 'ending…' : ''}
        </span>
      </div>
    </div>
  );
}
