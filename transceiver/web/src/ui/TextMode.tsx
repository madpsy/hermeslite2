// What the keyboard modes' windows (RTTY's, RttyWindow.tsx; PSK's, PskWindow.tsx) share: a waterfall of the audio to
// click a signal on; the conversation, each over a line, what was read (calls, with their country, and the usual
// abbreviations marked) and what we sent, as it went out; and the message bar: what's typed goes out on Enter (more
// while it's sending goes on the same over), the memories (their keys), End (the rest, then off), Halt (Esc), Hold
// (the over kept going until End), the level.

import { type ReactElement, type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfoctl from './vfoctl';
import type { TextInstance, TextLine, TextState } from '../engine/decoders/keyboard';
import * as P from '../engine/prefs';
import type * as M from '../engine/cwmem';
import { Words } from './CwWindow';
import { CwMemories } from './CwMemories';
import { FtWfLines, PLAIN, floorBandOf } from '../engine/ftwf';
import { useLut } from './Colours';
import { type AudioSource, useWaterfall } from './wfcanvas';
import { Toggle } from './controls';

const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
export const khz = (hz: number) => (hz / 1e3).toFixed(2);

/** Under this ('0'..'9'), a character is shown as uncertain. */
const SURE = '1';
const WF_HEIGHT = 110;
/** A line typed longer than this is broken at a space (the other end's screen, and a teleprinter's 72 columns). */
const WRAP = 68;

/** The audio from `lo` to `hi` Hz, the marks on it drawn by `marks` (given where a frequency is, as a left offset). */
export function TextWaterfall({
  inst,
  lo,
  hi,
  ticks,
  pass,
  title,
  onPick,
  marks,
}: {
  inst: AudioSource | undefined;
  lo: number;
  hi: number;
  ticks: number[];
  pass: [number, number] | null;
  title: string;
  onPick: (hz: number) => void;
  marks: (pct: (hz: number) => string) => ReactNode;
}) {
  // (the noise floor's band: the receiver's passband while it's narrower than the view)
  const floorBand = (p: [number, number] | null) => floorBandOf(p, lo, hi);
  const maker = useRef<FtWfLines | null>(null);
  const passKey = pass ? `${pass[0]}:${pass[1]}` : '';
  const lines = useMemo(
    () => () => {
      const l = new FtWfLines(60_000, 480, { n: 2048, loHz: lo, hiHz: hi }, PLAIN);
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
  const { wrapRef, cvRef } = useWaterfall(inst, lines, WF_HEIGHT, useLut());
  const [hover, setHover] = useState<number | null>(null);
  const hzAt = (clientX: number) => {
    const b = wrapRef.current!.getBoundingClientRect();
    return lo + Math.max(0, Math.min(1, (clientX - b.left) / b.width)) * (hi - lo);
  };
  const pct = (hz: number) => `${((hz - lo) / (hi - lo)) * 100}%`;
  return (
    <div
      className="ftwf rttywf"
      ref={wrapRef}
      title={title}
      onPointerDown={(e) => {
        if (e.button === 0) onPick(Math.round(hzAt(e.clientX)));
      }}
      onPointerMove={(e) => setHover(Math.round(hzAt(e.clientX)))}
      onPointerLeave={() => setHover(null)}
    >
      <div className="ftwf-scale">
        {ticks.map((t) => (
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
        {marks(pct)}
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

/** The conversation; `hint`: what an empty one says. */
export function Conversation({ st, hint, onClear, onCall, onCallShift }: { st: TextState<unknown>; hint: string; onClear: () => void; onCall: (call: string) => void; onCallShift: (call: string) => void }) {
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
        {st.lines.map((l: TextLine, i) => {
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
        {empty && st.status !== 'error' && <p className="cw-hint">{st.status === 'loading' ? 'Loading the receiver.' : hint}</p>}
      </div>
    </>
  );
}

/** A line we sent: what has gone out, then what's still to go (faint). */
function SentLine({ l }: { l: TextLine }) {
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
export function SendBar({
  rx,
  L,
  inst,
  st,
  usb,
  msg,
  setMsg,
  win,
  book,
  logAs,
  level: levelPref,
  hold: holdPref,
  holdTitle,
  sendsAt,
  capitals,
  cut = 0,
  children,
}: {
  rx: number;
  L: string;
  inst: Pick<TextInstance<never>, 'send' | 'end' | 'halt' | 'hold'> | undefined;
  st: TextState<unknown>;
  usb: boolean;
  msg: string;
  setMsg: (m: string) => void;
  win: Window | null;
  book: M.Book;
  logAs?: string;
  /** Where the level and Hold are kept. */
  level: 'rttyLevel' | 'pskLevel';
  hold: 'rttyHold' | 'pskHold';
  holdTitle: string;
  /** Where it sends, in words. */
  sendsAt?: string;
  /** Capitals only, and lines broken for a teleprinter's page (RTTY). */
  capitals: boolean;
  /** How far the transmitter cut the peaks of this over, or the last (dB), when it matters (PSK). */
  cut?: number;
  /** What a mode has of its own over the memories (`can`: it can send here now). */
  children?: (can: boolean) => ReactNode;
}) {
  const receivers = useStore((s) => s.receivers);
  const selectedRx = useStore((s) => s.selectedRx);
  const txRx = useStore((s) => s.txRx);
  const [level, setLevel] = useState(() => P.get(levelPref));
  const [hold, setHold] = useState(() => P.get(holdPref));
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
    const why = inst.send(capitals ? wrapLines(text, col()) : text);
    if (why) notify(`Not sent: ${why}`);
  };
  const sendTyped = () => {
    const t = msg.replace(/\s+/g, ' ').trim();
    if (!t) return;
    send(`${t}\n`);
    setMsg('');
  };
  const makeTx = () => vfoctl.transmitOn(rx);

  const putLevel = (v: number) => {
    setLevel(v);
    P.put(levelPref, v);
  };
  // (a dB to spare; the warning goes once it's turned down, till another over is cut)
  const lower = Math.max(-30, level - Math.ceil(cut) - 1);
  const [heeded, setHeeded] = useState(0);
  useEffect(() => {
    if (!cut) setHeeded(0);
  }, [cut]);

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
      {st.txError && <div className="dec-warn rtty-txerr">Not sent: {st.txError}</div>}
      {cut > heeded && (
        <div className="dec-warn cw-cut" role="alert">
          <span>
            The transmitter {onAir ? 'is cutting' : 'cut'} your signal’s peaks by {cut.toFixed(1)} dB: it goes out wide, over the stations next to you.
          </span>
          <button
            className="btn"
            title="The level under here, for the next over"
            onClick={() => {
              putLevel(lower);
              setHeeded(cut);
            }}
          >
            Turn it down to {`${lower}`.replace('-', '−')} dB
          </button>
        </div>
      )}
      {children?.(can)}
      <CwMemories key={book.key} active={can} can={can} onSend={send} onStop={() => inst?.halt()} book={book} logAs={logAs} win={win} />
      <div className="cw-send-row">
        <input
          className="cw-send-input"
          value={msg}
          disabled={!can}
          placeholder={!here ? `Transmit on ${L} to send` : !usb ? `Set ${L} to USB to send` : onAir ? 'More: Enter adds it to this over' : 'Message: Enter sends it, Esc stops'}
          spellCheck={false}
          autoCapitalize={capitals ? 'characters' : 'sentences'}
          onChange={(e) => setMsg(capitals ? e.target.value.toUpperCase() : e.target.value)}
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
          title={holdTitle}
          onChange={(v) => {
            setHold(v);
            P.put(holdPref, v);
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
              putLevel(Number(e.target.value));
            }}
          />
          {level} dB
        </label>
        <span className={`rtty-txstate ${onAir ? 'on' : ''}`} title={sendsAt}>
          {st.tx === 'starting' ? 'keying…' : st.tx === 'on' ? 'ON AIR' : st.tx === 'ending' ? 'ending…' : ''}
        </span>
      </div>
    </div>
  );
}
