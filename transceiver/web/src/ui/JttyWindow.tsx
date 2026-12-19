// A JTTY decoder's window (WSJT-X 3.3.0-beta13's JTTY window; rendered into its pop-out by App): the receiver's
// letter and frequency, Lossless, Stop; a warning (with Fix) when the receiver isn't in USB; Rx, Tx and the tolerance,
// Tx on call, Lower case, the exchange profile and its exchange; a waterfall with the Rx frequency and its tolerance,
// the Tx frequency, and a label on each message coming in (click: Rx to it and its call the DX call); WSJT-X's two
// panes, every message and those on the QSO frequency (double-click a word: the DX call, Shift: into the received
// exchange, Ctrl: Call next); and the transmitter: the macro sets and their keys, Enter sends, the MyCall: prefix, the
// Tx box (what's gone to the transmitter locked, what's on the air solid), Send message, PTT (F9), the state, the
// frames, the QSO fields, the serial, the level. The receiver runs in the main window (engine/decoders/jtty.ts), so
// it and an over go on with this window closed.

import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { create } from '@bufbuild/protobuf';
import { useRadioName, useStore, notify } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as D from '../engine/decoders/spec';
import type { JttyInstance, JttyLogAsk, JttyMsg, JttyState } from '../engine/decoders/jtty';
import type { LiveState } from '../engine/jttylive';
import * as J from '../engine/jtty';
import * as P from '../engine/prefs';
import * as LB from '../engine/logbook';
import { RxTuning } from './PopoutBar';
import { Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import * as tunectl from './tunectl';
import { FtWfLines, PLAIN } from '../engine/ftwf';
import { palette } from '../engine/palette';
import { useWaterfall } from './wfcanvas';
import { Toggle } from './controls';
import { openLog } from './Logbook';
import { openQsos } from './FtQsos';
import { loadStation } from '../engine/station';

const NONE: JttyState = { status: 'loading', msgs: [], logAsks: [] };
const noSub = () => () => {};
const noGet = () => NONE;
const noLive = (): LiveState | null => null;
const hhmmss = (ms: number) => new Date(ms).toISOString().slice(11, 19).replace(/:/g, '');
const khz = (hz: number) => (hz / 1e3).toFixed(2);

const LO_HZ = 200;
const HI_HZ = 3000;
const WF_HEIGHT = 100;
const LUT = palette('inferno');
const TICKS = [500, 1000, 1500, 2000, 2500];
/** The signal's width above tone 0: four tones 31.25 Hz apart. */
const SIG_HZ = 4 * 31.25;

function useInstance(rx: number): JttyInstance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.jttyInstance(rx);
}

/** The call a message is from: the one after DE, else the last standard call that isn't ours. */
function senderOf(text: string, myCall: string): string {
  const w = text.toUpperCase().split(' ').map(J.trimChatPunctuation).filter(Boolean);
  const de = w.indexOf('DE');
  if (de >= 0 && w[de + 1] && J.isStandardCall(w[de + 1]!)) return w[de + 1]!;
  const me = myCall.toUpperCase();
  for (let i = w.length - 1; i >= 0; i--) if (J.isStandardCall(w[i]!) && w[i] !== me) return w[i]!;
  return '';
}

export function JttyWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'jtty' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const live = useSyncExternalStore(inst?.live.subscribe ?? noSub, inst?.live.get ?? noLive);
  const rootRef = useRef<HTMLDivElement>(null);
  const [zoom, setZoom] = useState(() => P.get('jttyZoom'));

  const ids = Object.keys(receivers).map(Number);
  const L = r ? V.letter(ids, rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const p = r?.params;
  const usb = p?.mode === Mode.USB;
  // (the dial it's on, if one of JTTY's)
  const onDial = D.JTTY_DIALS.find((hz) => Math.abs(hz - dial) < 1);

  const radio = useRadioName();
  useEffect(() => {
    const doc = rootRef.current?.ownerDocument;
    if (doc) doc.title = `JTTY · ${L} ${khz(dial)} kHz · ${radio}`;
  }, [L, dial, radio]);

  if (!spec) return <div className="decwin" ref={rootRef} />;
  const o = spec.opts;
  const set = (ch: Partial<D.JttyOpts>) => decwin.update(rx, (s) => (s.kind === 'jtty' ? { ...s, opts: D.cleanJtty({ ...s.opts, ...ch }) } : s));
  const zoomBy = (step: number) => {
    const z = step === 0 ? 0 : Math.max(-6, Math.min(20, zoom + step));
    setZoom(z);
    P.put('jttyZoom', z);
  };

  const fix = () => {
    if (p?.mode === Mode.LSB) tunectl.tuneTo(rx, tunectl.dialOf(rx) - 3000, { mode: Mode.USB });
    else useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: rx, params: create(ReceiverParamsSchema, { mode: Mode.USB, lowHz: D.JTTY_HZ[0] - 100, highHz: 3000 }) } } as never);
  };

  let status = '';
  if (st.status === 'error') status = `The receiver failed: ${st.error ?? 'unknown'}${/fetch|404|wasm|import/i.test(st.error ?? '') ? ' (this build has no JTTY receiver: npm run fetch-ft)' : ''}`;
  else if (st.status === 'loading') status = 'Loading the JTTY receiver…';

  const myCall = LB.myStation(loadStation()).call;
  // A label clicked: Rx to the signal, its call the DX call (and Tx there too, with Tx on call).
  const callClicked = (m: JttyMsg) => {
    const c = senderOf(m.text, myCall);
    const hz = Math.round(m.freq);
    set(o.txOnCall ? { rxHz: hz, txHz: hz } : { rxHz: hz });
    if (c && inst) inst.live.setHisCall(c, m.snr);
  };

  return (
    <div className="decwin jtty" ref={rootRef} style={{ ['--jtty-fs' as string]: `${13 + zoom}px` }}>
      <div className="decbar" role="group" aria-label={`JTTY on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <RxTuning rx={rx} />
        <select
          aria-label="Dial"
          title={live && live.phase !== 'idle' ? 'Not while transmitting' : "Tune to a band's JTTY dial (WSJT-X's, USB, set for the decoder)"}
          value={onDial ?? ''}
          disabled={!!live && live.phase !== 'idle'}
          onChange={(e) => {
            const hz = Number(e.target.value);
            if (hz) decwin.tuneToJtty(rx, hz);
          }}
        >
          {onDial === undefined && <option value="">Band…</option>}
          {D.JTTY_DIALS.map((hz) => (
            <option key={hz} value={hz}>
              {D.bandOf(hz)} {(hz / 1e6).toFixed(4).replace(/0+$/, '')}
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
            {L} is in {(p.mode !== undefined && Mode[p.mode]) || 'another mode'}: JTTY is read and sent on USB
          </span>
          <button className="btn" title={`Set ${L} to USB${p.mode === Mode.LSB ? ', the dial 3 kHz down' : ''}`} onClick={fix}>
            Fix
          </button>
        </div>
      )}
      <JttySettings o={o} set={set} />
      {status && <div className={`dec-status ${st.status === 'error' ? 'dec-err' : ''}`}>{status}</div>}
      <JttyWaterfall inst={inst} o={o} st={st} myCall={myCall} set={set} onCall={callClicked} />
      <JttyPanes rx={rx} inst={inst} st={st} o={o} dial={dial} />
      {inst && <JttySend rx={rx} L={L} inst={inst} st={st} usb={usb} o={o} set={set} zoomBy={zoomBy} root={rootRef} />}
    </div>
  );
}

function JttySettings({ o, set }: { o: D.JttyOpts; set: (ch: Partial<D.JttyOpts>) => void }) {
  const [profile, setProfile] = useState(() => P.get('jttyProfile'));
  const [fd, setFd] = useState(() => P.get('jttyFdExch'));
  const [rtty, setRtty] = useState(() => P.get('jttyRttyExch'));
  const hz = (v: number, ch: (n: number) => Partial<D.JttyOpts>) => (
    <input type="number" min={D.JTTY_HZ[0]} max={D.JTTY_HZ[1]} step={1} value={v} onChange={(e) => Number.isFinite(e.target.valueAsNumber) && set(ch(e.target.valueAsNumber))} />
  );
  return (
    <div className="txrow rtty-opts jtty-opts">
      <label className="txn" title="Rx: where it listens most keenly, and the QSO frequency pane's centre (tone 0, Hz)">
        Rx {hz(o.rxHz, (n) => ({ rxHz: n }))}
      </label>
      <label className="txn" title="Tx: where it sends (tone 0, Hz). Shift+F11 / Shift+F12: 150 Hz down / up">
        Tx {hz(o.txHz, (n) => ({ txHz: n }))}
      </label>
      <button className="btn" title="Tx to the Rx frequency" onClick={() => set({ txHz: o.rxHz })}>
        Tx←Rx
      </button>
      <button className="btn" title="Rx to the Tx frequency" onClick={() => set({ rxHz: o.txHz })}>
        Rx←Tx
      </button>
      <label className="txn" title="The Rx frequency's tolerance: a message within it goes to the QSO frequency pane">
        Tol
        <select value={o.ftol} onChange={(e) => set({ ftol: Number(e.target.value) })}>
          {D.JTTY_FTOLS.map((t) => (
            <option key={t} value={t}>
              {t} Hz
            </option>
          ))}
        </select>
      </label>
      <Toggle on={o.txOnCall} label="Tx on call" title="A call clicked on the waterfall sets the Tx frequency too" onChange={(v) => set({ txOnCall: v })} />
      <Toggle on={o.lowerCase} label="Lower case" title="Received text shown in lower case" onChange={(v) => set({ lowerCase: v })} />
      <label className="txn" title="The exchange profile (WSJT-X's special operating activity): what %E sends">
        <select
          value={profile}
          onChange={(e) => {
            const v = e.target.value as J.Profile;
            setProfile(v);
            P.put('jttyProfile', v);
          }}
        >
          <option value="none">No contest</option>
          <option value="fd">ARRL Field Day</option>
          <option value="rtty">ARRL RTTY Roundup</option>
        </select>
      </label>
      {profile === 'fd' && (
        <label className="txn" title="Your Field Day exchange: class and section (1A EMA)">
          Exch
          <input
            className="jtty-exch"
            value={fd}
            onChange={(e) => {
              setFd(e.target.value.toUpperCase());
              P.put('jttyFdExch', e.target.value.toUpperCase());
            }}
          />
        </label>
      )}
      {profile === 'rtty' && (
        <label className="txn" title="Your RTTY Roundup exchange: state or province (DX or #: the serial)">
          Exch
          <input
            className="jtty-exch"
            value={rtty}
            onChange={(e) => {
              setRtty(e.target.value.toUpperCase());
              P.put('jttyRttyExch', e.target.value.toUpperCase());
            }}
          />
        </label>
      )}
    </div>
  );
}

function JttyWaterfall({ inst, o, st, myCall, set, onCall }: { inst: JttyInstance | undefined; o: D.JttyOpts; st: JttyState; myCall: string; set: (ch: Partial<D.JttyOpts>) => void; onCall: (m: JttyMsg) => void }) {
  const lines = useMemo(() => () => new FtWfLines(60_000, 480, { n: 2048, loHz: LO_HZ, hiHz: HI_HZ }, PLAIN), []);
  const { wrapRef, cvRef } = useWaterfall(inst, lines, WF_HEIGHT, LUT);
  const [hover, setHover] = useState<number | null>(null);
  const hzAt = (clientX: number) => {
    const b = wrapRef.current!.getBoundingClientRect();
    return LO_HZ + Math.max(0, Math.min(1, (clientX - b.left) / b.width)) * (HI_HZ - LO_HZ);
  };
  const pct = (hz: number) => `${((hz - LO_HZ) / (HI_HZ - LO_HZ)) * 100}%`;
  const width = (hz: number) => `${(hz / (HI_HZ - LO_HZ)) * 100}%`;
  // (a label on each message still coming in: its sender at its frequency)
  const labels = st.msgs.filter((m) => m.state === 'growing').slice(-12);
  return (
    <div
      className="ftwf jttywf"
      ref={wrapRef}
      title="Click: Rx there. Shift+click: Tx there. Ctrl+click: both"
      onPointerDown={(e) => {
        if (e.button !== 0 || (e.target as HTMLElement).closest('.jttywf-label')) return;
        const hz = Math.round(hzAt(e.clientX));
        set(e.ctrlKey || e.metaKey ? { rxHz: hz, txHz: hz } : e.shiftKey ? { txHz: hz } : { rxHz: hz });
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
        <div className="jttywf-tol" style={{ left: pct(o.rxHz - o.ftol), width: width(2 * o.ftol + SIG_HZ) }} />
        <div className="ftwf-mark jttywf-rx" style={{ left: pct(o.rxHz), width: width(SIG_HZ) }} title={`Rx ${o.rxHz} Hz ± ${o.ftol}`} />
        <div className="ftwf-mark jttywf-tx" style={{ left: pct(o.txHz), width: width(SIG_HZ) }} title={`Tx ${o.txHz} Hz`} />
        {labels.map((m, i) => {
          const c = senderOf(m.text, myCall);
          if (!c) return null;
          return (
            <button key={m.key} className="jttywf-label" style={{ left: pct(m.freq), top: 4 + (i % 4) * 18 }} title={`${c} at ${Math.round(m.freq)} Hz: Rx there, ${c} the DX call`} onClick={() => onCall(m)}>
              {c}
            </button>
          );
        })}
      </div>
    </div>
  );
}

/** WSJT-X's two panes: every message, and those on the QSO frequency (with what we send). */
function JttyPanes({ inst, st, o, dial }: { rx: number; inst: JttyInstance | undefined; st: JttyState; o: D.JttyOpts; dial: number }) {
  const live = useSyncExternalStore(inst?.live.subscribe ?? noSub, inst?.live.get ?? (() => null)) as LiveState | null;
  // (a word double-clicked: WSJT-X's handleDecodeSelection)
  const pick = (word: string, m: JttyMsg | null, e: React.MouseEvent) => {
    const w = J.trimChatPunctuation(word).toUpperCase();
    if (!inst || !w) return;
    if (e.shiftKey) inst.live.addReceived(w);
    else if (e.ctrlKey || e.metaKey) inst.live.setField('nextCall', w);
    else inst.live.setHisCall(w, m ? m.snr : inst.snrOf(w, false));
  };
  const all = st.msgs.filter((m) => !m.tx);
  const qso = st.msgs.filter((m) => m.qso);
  const echo = live && live.echo && live.phase !== 'idle' ? { text: live.echo, at: live.echoAt } : null;
  return (
    <div className="jtty-panes">
      <Pane title="All decodes" msgs={all} o={o} pick={pick} dial={dial} onClear={() => inst?.clear()} />
      <Pane title={`QSO frequency (${o.rxHz} ± ${o.ftol} Hz)`} msgs={qso} o={o} pick={pick} dial={dial} echo={echo} txHz={o.txHz} />
    </div>
  );
}

function Pane({
  title,
  msgs,
  o,
  pick,
  echo,
  txHz,
  onClear,
}: {
  title: string;
  msgs: JttyMsg[];
  o: D.JttyOpts;
  pick: (w: string, m: JttyMsg | null, e: React.MouseEvent) => void;
  dial: number;
  echo?: { text: string; at: number } | null;
  txHz?: number;
  onClear?: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [follow, setFollow] = useState(true);
  useLayoutEffect(() => {
    const b = box.current;
    if (b && follow) b.scrollTop = b.scrollHeight;
  }, [msgs, echo, follow]);
  const shown = (t: string) => (o.lowerCase ? t.toLowerCase() : t);
  const words = (text: string, m: JttyMsg | null) =>
    shown(text)
      .split(' ')
      .map((w, i) => (
        <span key={i}>
          {i > 0 && ' '}
          <span className="jtty-word" onDoubleClick={(e) => pick(w, m, e)}>
            {w}
          </span>
        </span>
      ));
  return (
    <div className="jtty-pane">
      <div className="dec-tools">
        <span className="dec-count">{title}</span>
        {!follow && (
          <button className="btn" onClick={() => setFollow(true)}>
            Newest
          </button>
        )}
        {onClear && (
          <button className="btn" onClick={onClear} disabled={!msgs.length}>
            Clear
          </button>
        )}
      </div>
      <div
        className="jtty-lines"
        ref={box}
        title="Double-click a word: the DX call. Shift+double-click: into the received exchange. Ctrl+double-click: Call next"
        onScroll={(e) => {
          const b = e.currentTarget;
          setFollow(b.scrollHeight - b.scrollTop - b.clientHeight < 24);
        }}
      >
        {msgs.map((m) => (
          <div key={m.key} className={`jtty-line ${m.tx ? 'tx' : m.state}`}>
            <span className="jtty-at">{hhmmss(m.startMs)}</span>
            <span className="jtty-num">{String(Math.round(m.freq)).padStart(4)}</span>
            <span className="jtty-num">{m.tx ? 'Tx' : String(m.snr).padStart(3)}</span>
            <span className="jtty-text">{words(m.text, m)}</span>
          </div>
        ))}
        {echo && (
          <div className="jtty-line tx">
            <span className="jtty-at">{hhmmss(echo.at)}</span>
            <span className="jtty-num">{String(Math.round(txHz ?? 0)).padStart(4)}</span>
            <span className="jtty-num">Tx</span>
            <span className="jtty-text">{shown(echo.text)}</span>
          </div>
        )}
      </div>
    </div>
  );
}

/** The transmitter: macro sets and keys, the Tx box, Send / PTT, the state and frames, the QSO fields, the level. */
function JttySend({
  rx,
  L,
  inst,
  st,
  usb,
  o,
  set,
  zoomBy,
  root,
}: {
  rx: number;
  L: string;
  inst: JttyInstance;
  st: JttyState;
  usb: boolean;
  o: D.JttyOpts;
  set: (ch: Partial<D.JttyOpts>) => void;
  zoomBy: (step: number) => void;
  root: React.RefObject<HTMLDivElement | null>;
}) {
  const lv = useSyncExternalStore(inst.live.subscribe, inst.live.get);
  const receivers = useStore((s) => s.receivers);
  const selectedRx = useStore((s) => s.selectedRx);
  const txRx = useStore((s) => s.txRx);
  const [level, setLevel] = useState(() => P.get('jttyLevel'));
  const [sets, setSets] = useState(() => P.get('jttyMacroSets'));
  const [setName, setSetName] = useState(() => P.get('jttyMacroSet'));
  const [enterSends, setEnterSends] = useState(() => P.get('jttyEnterSends'));
  const [prefix, setPrefix] = useState(() => P.get('jttyMyCallPrefix'));
  const [serial, setSerial] = useState(() => P.get('jttySerial'));
  const [editing, setEditing] = useState(false);
  const boxRef = useRef<HTMLTextAreaElement>(null);
  const callRef = useRef<HTMLInputElement>(null);
  const ids = Object.keys(receivers).map(Number);
  const txId = V.txReceiver(ids, selectedRx, txRx);
  const here = txId === rx;
  const can = here && usb;
  const cur = sets.find((s) => s.name === setName) ?? sets[0]!;
  const chat = cur.enter === 'off';

  // (the serial as %L raises it)
  useEffect(() => {
    const t = setInterval(() => setSerial(P.get('jttySerial')), 1000);
    return () => clearInterval(t);
  }, []);
  useEffect(() => inst.live.refreshSent(), [inst, serial, setName]);

  const putSets = (v: J.MacroSet[]) => {
    setSets(v);
    P.put('jttyMacroSets', v);
  };
  const useSet = (n: string) => {
    setSetName(n);
    P.put('jttyMacroSet', n);
  };

  // The window's keys (WSJT-X's): F1–F8, Shift+F1–F8, F9, F10, Esc, Shift+F11/F12, Ctrl +/−/0, Enter, Ctrl+↑/↓, and
  // typing from anywhere in the window into the box.
  useEffect(() => {
    const doc = root.current?.ownerDocument;
    if (!doc) return;
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      const focus: J.KeyFocus = t === boxRef.current ? 'txBox' : t?.closest('.jtty-qso') ? 'qsoField' : t && /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName) ? 'textEntry' : 'other';
      const a = J.routeKey({ key: e.key, shift: e.shiftKey, ctrl: e.ctrlKey, alt: e.altKey, meta: e.metaKey }, focus, P.get('jttyEnterSends'));
      if (a.action === 'none') return;
      e.preventDefault();
      if (!can && (a.action === 'ptt' || a.action === 'macro' || a.action === 'enter')) return notify(here ? `Set ${L} to USB to send` : `Transmit on ${L} to send`);
      switch (a.action) {
        case 'append':
          inst.live.appendText(a.text.toUpperCase());
          boxRef.current?.focus();
          break;
        case 'backspace':
          inst.live.backspace();
          break;
        case 'abort':
          inst.live.abort();
          break;
        case 'ptt':
          inst.live.setPtt(!inst.live.get().armed);
          break;
        case 'dxCall':
          callRef.current?.focus();
          break;
        case 'macro':
          inst.live.macro(a.key);
          break;
        case 'txStep':
          set({ txHz: inst.opts.txHz + a.hz });
          break;
        case 'enter':
          inst.live.enter();
          break;
        case 'recall':
          inst.live.recall(a.step);
          break;
        case 'zoom':
          zoomBy(a.step);
          break;
      }
    };
    doc.addEventListener('keydown', onKey);
    return () => doc.removeEventListener('keydown', onKey);
  }, [inst, can, here, L, root, set, zoomBy]);

  const makeTx = () => {
    const s = useStore.getState();
    if (s.tx?.keyed) return notify('Not while transmitting');
    if (s.txRx !== null && s.txRx in s.receivers) s.set({ txRx: rx === s.selectedRx ? null : rx });
    else s.set({ selectedRx: rx });
  };
  const tL = txId !== null ? V.letter(ids, txId) : '';
  const stateLabel = lv.phase === 'idle' ? 'Rx' : lv.phase === 'ending' ? 'Tx → Rx' : lv.phase === 'starting' ? 'keying…' : lv.diddling ? 'Diddle' : 'Tx';
  const keys = cur.macros.map((m, i) => ({ ...m, key: i + 1 })).filter((m) => m.text || m.label);

  return (
    <div className="cw-send jtty-send">
      {!here && (
        <div className="cw-send-note">
          <span>{txId === null ? 'No receiver transmits.' : `The transmitter is on ${tL}.`}</span>
          <button className="btn" onClick={makeTx} title={`Transmit on ${L}, so what you type here goes out on its frequency`}>
            Transmit on {L}
          </button>
        </div>
      )}
      {lv.error && <div className="dec-warn rtty-txerr">{lv.error}</div>}
      <div className="jtty-row">
        {sets.map((s) => (
          <button key={s.name} className={`btn ${s.name === cur.name ? 'on' : ''}`} title={`The ${s.name} macros${s.enter === 'run' ? ' (Enter runs a CQ QSO)' : s.enter === 'sp' ? ' (Enter answers a CQ)' : ' (Enter sends the box)'}`} onClick={() => useSet(s.name)}>
            {s.name}
          </button>
        ))}
        <button className="btn" title="Edit the macros: their labels and texts, the sets, each set's Enter" onClick={() => setEditing(true)}>
          Edit macros
        </button>
        <Toggle
          on={enterSends}
          label="Enter sends"
          title="Enter sends the box, or the QSO's next macro (Run and S&P)"
          onChange={(v) => {
            setEnterSends(v);
            P.put('jttyEnterSends', v);
          }}
        />
        {chat && (
          <Toggle
            on={prefix}
            label="MyCall:"
            title="Chat: an over starts with your call (MyCall: ...) unless it names it"
            onChange={(v) => {
              setPrefix(v);
              P.put('jttyMyCallPrefix', v);
            }}
          />
        )}
      </div>
      <div className="jtty-row jtty-keys">
        {keys.map((m) => (
          <button key={m.key} className="btn" disabled={!can} title={`${J.macroKeyName(m.key)}: ${m.text}`} onClick={() => inst.live.macro(m.key)}>
            <span className="jtty-fkey">{J.macroKeyName(m.key)}</span> {m.label || m.text}
          </button>
        ))}
      </div>
      <TxBox lv={lv} inst={inst} boxRef={boxRef} can={can} />
      <div className="jtty-row">
        <button className="btn" disabled={!can || (!lv.armed && !J.trimmed(lv.box.slice(lv.committed)))} onClick={() => inst.live.send()} title="Send the box as an over (Enter); on the air: PTT off, the rest goes and then receive">
          Send
        </button>
        <button className={`btn ${lv.armed ? 'rtty-halt on' : ''}`} disabled={!can && !lv.armed} onClick={() => inst.live.setPtt(!lv.armed)} title="PTT (F9): live typing; the filler while there's nothing to send. Off: the rest goes, then receive">
          PTT (F9)
        </button>
        <button className="btn" disabled={lv.phase === 'idle' && !lv.box} onClick={() => inst.live.abort()} title="Stop now and clear the box (Esc)">
          Esc
        </button>
        <span className={`rtty-txstate ${lv.phase !== 'idle' ? 'on' : ''}`}>{stateLabel}</span>
        <span className="cw-measure">{lv.frames}</span>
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
              P.put('jttyLevel', v);
            }}
          />
          {level} dB
        </label>
      </div>
      {!chat && (
        <div className="jtty-row jtty-qso">
          <label className="ftx-field">
            Call
            <input ref={callRef} value={lv.hisCall} onChange={(e) => inst.live.setHisCall(e.target.value)} />
          </label>
          <label className="ftx-field" title="What %E sends">
            Sent
            <input value={lv.sentX} onChange={(e) => inst.live.setField('sentX', e.target.value)} />
          </label>
          <label className="ftx-field" title="The exchange received (Shift+double-click a word to add it)">
            Received
            <input value={lv.rcvdX} onChange={(e) => inst.live.setField('rcvdX', e.target.value)} />
          </label>
          <label className="ftx-field" title="The next caller (Ctrl+double-click a word): %Q sends it">
            Call next
            <input value={lv.nextCall} onChange={(e) => inst.live.setField('nextCall', e.target.value)} />
          </label>
          <label className="ftx-field" title="The serial number: %L raises it">
            Serial
            <input
              type="number"
              min={1}
              max={9999}
              value={serial}
              onChange={(e) => {
                const v = Math.max(1, Math.min(9999, Math.round(e.target.valueAsNumber) || 1));
                setSerial(v);
                P.put('jttySerial', v);
              }}
            />
          </label>
          <button className="btn" title="The logbook" onClick={openLog}>
            Log
          </button>
        </div>
      )}
      {st.logAsks[0] && <LogDialog ask={st.logAsks[0]} more={st.logAsks.length - 1} inst={inst} />}
      {editing && (
        <MacroEditor
          sets={sets}
          cur={sets.indexOf(cur)}
          onClose={() => setEditing(false)}
          onSets={putSets}
          onUse={useSet}
        />
      )}
    </div>
  );
}

/** The Tx box: what's on the air solid, what's gone to the transmitter but not on the air yet faint, both locked;
 * the rest editable. (A textarea over a copy of its text that carries the marks.) */
function TxBox({ lv, inst, boxRef, can }: { lv: LiveState; inst: JttyInstance; boxRef: React.RefObject<HTMLTextAreaElement | null>; can: boolean }) {
  const back = useRef<HTMLDivElement>(null);
  const sentTo = Math.min(lv.sentTo, lv.committed);
  return (
    <div className="jtty-box">
      <div className="jtty-box-back" ref={back} aria-hidden="true">
        <span className="jtty-sent">{lv.box.slice(0, sentTo)}</span>
        <span className="jtty-locked">{lv.box.slice(sentTo, lv.committed)}</span>
        <span>{lv.box.slice(lv.committed)}</span>
        {'​'}
      </div>
      <textarea
        ref={boxRef}
        className="jtty-box-input"
        value={lv.box}
        spellCheck={false}
        autoCapitalize="characters"
        placeholder={can ? 'Type here. F9: live typing; Enter: send it as an over; Esc: stop and clear' : 'Type here (to send: the transmitter on this receiver, USB)'}
        onScroll={(e) => {
          if (back.current) back.current.scrollTop = e.currentTarget.scrollTop;
        }}
        onChange={(e) => {
          const v = e.target.value.toUpperCase();
          if (!inst.live.edit(v)) e.target.value = lv.box;
        }}
      />
    </div>
  );
}

function LogDialog({ ask, more, inst }: { ask: JttyLogAsk; more: number; inst: JttyInstance }) {
  const [v, setV] = useState(ask);
  useEffect(() => setV(ask), [ask]);
  const f = (k: 'call' | 'grid' | 'sent' | 'rcvd' | 'comment', label: string) => (
    <label className="ftx-field">
      {label}
      <input value={v[k]} onChange={(e) => setV({ ...v, [k]: e.target.value })} />
    </label>
  );
  const t = (ms: number) => new Date(ms).toISOString().slice(11, 19);
  const book = LB.useLog((s) => LB.activeBook(s));
  return (
    <div className="ftx-log jtty-log" role="dialog" aria-label="Log QSO">
      <div className="ftx-log-title">
        Log QSO into {book ? book.name : 'the logbook'}
        {book?.station_call ? ` (as ${book.station_call})` : ''}: JTTY {(v.freqHz / 1e6).toFixed(6)} MHz, {t(v.timeOn)}–{t(v.timeOff)} UTC
        {more > 0 && <span className="ftx-log-more"> · {more} more waiting</span>}
      </div>
      <div className="ftx-row">
        {f('call', 'Call')}
        {f('grid', 'Grid')}
        {f('sent', 'Exch sent')}
        {f('rcvd', 'Exch rcvd')}
      </div>
      <div className="ftx-row">
        {f('comment', 'Comment')}
        <button className="btn on" onClick={() => void inst.logAnswer({ ...v, call: v.call.toUpperCase().trim() })}>
          OK
        </button>
        <button className="btn" onClick={() => void inst.logAnswer(null)}>
          Cancel
        </button>
      </div>
    </div>
  );
}

/** Edit macros (WSJT-X's JTTY macro editor): a set's sixteen labels and texts and its Enter role; new sets (a copy),
 * renamed and deleted (the operator's only), the built-ins' defaults restored. */
function MacroEditor({ sets, cur, onClose, onSets, onUse }: { sets: J.MacroSet[]; cur: number; onClose: () => void; onSets: (s: J.MacroSet[]) => void; onUse: (n: string) => void }) {
  const [i, setI] = useState(Math.max(0, cur));
  const [draft, setDraft] = useState(sets);
  const [name, setName] = useState(sets[Math.max(0, cur)]?.name ?? '');
  const s = draft[i] ?? draft[0]!;
  const putMacro = (k: number, ch: Partial<J.Macro>) => setDraft(draft.map((x, j) => (j === i ? { ...x, macros: x.macros.map((m, n) => (n === k ? { ...m, ...ch } : m)) } : x)));
  const pickSet = (j: number) => {
    setI(j);
    setName(draft[j]!.name);
  };
  return (
    <div className="ftx-log jtty-editor" role="dialog" aria-label="Edit macros">
      <div className="jtty-row">
        <select value={i} onChange={(e) => pickSet(Number(e.target.value))}>
          {draft.map((x, j) => (
            <option key={x.name} value={j}>
              {x.name}
            </option>
          ))}
        </select>
        <button
          className="btn"
          onClick={() => {
            const d = J.addUserSet(draft, `${s.name} copy`, i);
            setDraft(d);
            pickSet(d.length - 1);
            setName(d[d.length - 1]!.name);
          }}
        >
          New (a copy)
        </button>
        {!s.builtIn && (
          <>
            <input className="jtty-exch" value={name} onChange={(e) => setName(e.target.value)} onBlur={() => setDraft(J.renameSet(draft, i, name) ?? (setName(s.name), draft))} />
            <button
              className="btn"
              onClick={() => {
                const d = J.removeSet(draft, i);
                if (d) {
                  setDraft(d);
                  pickSet(0);
                }
              }}
            >
              Delete set
            </button>
          </>
        )}
        {s.builtIn && (
          <button className="btn" onClick={() => setDraft(J.restoreDefaults(draft, i) ?? draft)}>
            Restore defaults
          </button>
        )}
        <label className="txn" title="What Enter does with this set">
          Enter
          <select value={s.enter} onChange={(e) => setDraft(draft.map((x, j) => (j === i ? { ...x, enter: e.target.value as J.EnterRole } : x)))}>
            <option value="run">Run (CQ, exchange, TU)</option>
            <option value="sp">S&amp;P (call, exchange)</option>
            <option value="off">Sends the box</option>
          </select>
        </label>
      </div>
      <div className="jtty-macros">
        {s.macros.map((m, k) => (
          <div key={k} className="jtty-macro">
            <span className="jtty-fkey">{J.macroKeyName(k + 1)}</span>
            <input className="jtty-mlabel" value={m.label} placeholder="Label" onChange={(e) => putMacro(k, { label: e.target.value })} />
            <input className="jtty-mtext" value={m.text} placeholder="Text: %M my call, %H the DX call, %E the exchange, %R the report, %[ key, %] end, %L log, %Q call next" onChange={(e) => putMacro(k, { text: e.target.value.toUpperCase().replace(/%([a-z])/g, (_, c: string) => `%${c.toUpperCase()}`) })} />
          </div>
        ))}
      </div>
      <div className="jtty-row">
        <button
          className="btn on"
          onClick={() => {
            const clean = J.cleanMacroSets(draft);
            onSets(clean);
            onUse((clean[i] ?? clean[0]!).name);
            onClose();
          }}
        >
          OK
        </button>
        <button className="btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </div>
  );
}
