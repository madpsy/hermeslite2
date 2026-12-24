// A receiver's decoder from the app's side: attaching one (and tuning to a dial for it), its window, the receiver's
// audio subscription (lossless while it decodes, if it asks), and taking it off again. The decoder itself runs in
// engine/decoders/host.ts, from the store's `decoders`, window or no window.

import * as ftqso from '../engine/ftqso';
import * as wsprtx from '../engine/wsprtx';
import * as fst4wtx from '../engine/fst4wtx';
import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as windows from '../engine/windows';
import * as decmute from '../engine/decmute';
import { strip } from '../engine/mixer';
import * as tune from './tunectl';
import { showDigital } from './digictl';
import * as D from '../engine/decoders/spec';
import { codecSub } from './Receiver';
import { Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';
import * as txctl from './txctl';
import * as vfo from '../engine/vfo';
import * as V from '../engine/vfos';
import * as host from '../engine/decoders/host';
import * as P from '../engine/prefs';
import * as LB from '../engine/logbook';
import { loadStation } from '../engine/station';
import type { MacroSet } from '../engine/jtty';

// What an RTTY decoder sends as: "RTTY on B", at the level its window sets.
host.setDxInHand((rx) => {
  const q = ftqso.existing(rx)?.seq;
  return { call: q?.dxCall ?? '', grid: q?.dxGrid ?? '' };
});
host.setRttyEnv((rx) => ({
  source: () => `RTTY on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`,
  levelDb: () => P.get('rttyLevel'),
}));

// What a PSK decoder sends as: "PSK31 on B", at the level its window sets.
host.setPskEnv((rx) => ({
  source: () => {
    const s = useStore.getState().decoders[rx];
    return `${s ? D.label(s) : 'PSK'} on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`;
  },
  levelDb: () => P.get('pskLevel'),
}));

// What an SSTV decoder sends as: "SSTV on B", at the level its window sets, our callsign after the picture, on the
// receiver's sideband.
host.setSstvEnv((rx) => ({
  source: () => `SSTV on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`,
  levelDb: () => P.get('sstvLevel'),
  call: () => LB.myStation(loadStation()).call,
  locator: () => LB.myStation(loadStation()).locator,
  dbm: () => useStore.getState().signal[rx] ?? NaN,
  lsb: () => useStore.getState().receivers[rx]?.params?.mode === Mode.LSB,
}));

// What a JTTY decoder sends as: "JTTY on B", at the level its window sets; its Tx box's context (WSJT-X's settings,
// kept in this browser: the macro set in use, the profile and its exchange, the serial).
host.setJttyEnv((rx) => ({
  source: () => `JTTY on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`,
  levelDb: () => P.get('jttyLevel'),
  box: {
    myCall: () => LB.myStation(loadStation()).call,
    myGrid: () => LB.myStation(loadStation()).locator,
    profile: () => P.get('jttyProfile'),
    exchange: () => (P.get('jttyProfile') === 'fd' ? P.get('jttyFdExch') : P.get('jttyRttyExch')),
    serial: () => P.get('jttySerial'),
    setSerial: (n) => P.put('jttySerial', n),
    set: () => jttySet(),
    prefixOn: () => P.get('jttyMyCallPrefix'),
    say: (t) => notify(t),
  },
}));

/** When the operator last clicked or typed in any of the page's windows (loading it counts). */
let operatorAt = Date.now();
let operatorWatched = false;

// What a JS8 decoder sends as: "JS8 on B", at the level its window sets; what its automatic answers say, and how long
// they may go on with nobody here: FT8's Tx watchdog's minutes (turned off there: its usual six).
host.setJs8Env((rx) => {
  if (!operatorWatched) {
    operatorWatched = true;
    windows.onOperator(() => (operatorAt = Date.now()));
  }
  return {
    source: () => `JS8 on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`,
    levelDb: () => P.get('js8Level'),
    me: () => {
      const s = LB.myStation(loadStation());
      return { call: s.call.toUpperCase(), grid: s.locator };
    },
    info: () => P.get('js8Info').trim(),
    status: () => P.get('js8Status').trim(),
    problem: () => {
      if (!LB.myStation(loadStation()).call) return 'Set your callsign first';
      return useStore.getState().receivers[rx]?.params?.mode === Mode.USB ? '' : 'The receiver isn’t in USB: JS8 is sent on USB';
    },
    awayMs: () => Date.now() - operatorAt,
    awayMaxMs: () => (ftqso.loadSettings().seq.watchdogMin || 6) * 60_000,
  };
});

/** The JTTY macro set in use (the first, Run, if the one named has gone). */
export function jttySet(): MacroSet {
  const sets = P.get('jttyMacroSets');
  return sets.find((s) => s.name === P.get('jttyMacroSet')) ?? sets[0]!;
}

/** Its window's id (engine/windows.ts). */
export const winId = (rx: number) => `d${rx}`;

function put(rx: number, spec: D.DecoderSpec | null): void {
  const decoders = { ...useStore.getState().decoders };
  if (spec) decoders[rx] = spec;
  else delete decoders[rx];
  useStore.getState().set({ decoders });
}

const muteOf = (rx: number): boolean => strip(useStore.getState().mix, rx).mute;
/** The receiver's own mute (its strip in the mix). */
function setMute(rx: number, mute: boolean): void {
  const { mix, set } = useStore.getState();
  if (strip(mix, rx).mute !== mute) set({ mix: { ...mix, [rx]: { ...strip(mix, rx), mute } } });
}

/** Changes a receiver's decoder (its options, lossless, its window's place). */
export function update(rx: number, f: (s: D.DecoderSpec) => D.DecoderSpec): void {
  const s = useStore.getState().decoders[rx];
  if (!s) return;
  const n = f(s);
  put(rx, n);
  if (n.lossless !== s.lossless) resubscribe(rx);
}

/** An FT window's mode, as it names them; FST4 with the period last chosen. */
export function setFtMode(rx: number, m: 'ft8' | 'ft4' | 'ft2' | 'fst4'): void {
  const mode: D.FtMode = m === 'fst4' ? `fst4-${P.get('fst4Period')}` : m;
  update(rx, (s) => (s.kind === 'ft' ? { ...s, opts: { ...s.opts, mode } } : s));
}

/** An FST4 or FST4W decoder's period, s (kept for the next one). */
export function setPeriod(rx: number, seconds: number): void {
  const f = D.FST4_PERIODS.find((p) => p === seconds);
  const w = D.FST4W_PERIODS.find((p) => p === seconds);
  update(rx, (s) => {
    if (s.kind === 'ft' && D.isFst4(s.opts.mode) && f) {
      P.put('fst4Period', f);
      return { ...s, opts: { ...s.opts, mode: `fst4-${f}` } };
    }
    if (s.kind === 'fst4w' && w) {
      P.put('fst4wPeriod', w);
      return { ...s, opts: { ...s.opts, period: w } };
    }
    return s;
  });
}

/** The receiver's audio as its decoder wants it (or the global choice, without one). */
export function resubscribe(rx: number): void {
  const st = useStore.getState();
  if (!st.receivers[rx]) return;
  st.send({ case: 'audioSubscribe', value: { ...codecSub(D.codecFor(st.codec, st.decoders[rx])), receiverId: rx } } as never);
}

/** The receiver to a dial, set for the decoder: USB, the search range's passband. */
export function tuneToDial(rx: number, hz: number): void {
  tune.jump(rx, hz, { mode: Mode.USB, lowHz: D.SEARCH[0], highHz: D.SEARCH[1] });
}

/** The receiver to a JTTY dial: USB, the passband 100-3000 Hz (the Rx and Tx frequencies' range and some). */
export function tuneToJtty(rx: number, hz: number): void {
  tune.jump(rx, hz, { mode: Mode.USB, lowHz: D.JTTY_HZ[0] - 100, highHz: 3000 });
}

/** The receiver to an SSTV frequency: its usual sideband (lower below 10 MHz), the passband 100–3000 Hz. */
export function tuneToSstv(rx: number, hz: number): void {
  const lsb = D.SSTV_DIALS.find((d) => d.hz === hz)?.lsb ?? hz < 10e6;
  tune.jump(rx, hz, lsb ? { mode: Mode.LSB, lowHz: -3000, highHz: -100 } : { mode: Mode.USB, lowHz: 100, highHz: 3000 });
}

/** What the decoder wants of the receiver: USB, the whole search range, no NR. */
export function fixReceiver(rx: number): void {
  const st = useStore.getState();
  const nr = st.receivers[rx]?.params?.nr;
  st.send({
    case: 'receiverUpdate',
    value: {
      receiverId: rx,
      params: create(ReceiverParamsSchema, {
        mode: Mode.USB,
        lowHz: D.SEARCH[0],
        highHz: D.SEARCH[1],
        ...(nr?.enabled ? { nr: { enabled: false, strength: nr.strength, model: nr.model } } : {}),
      }),
    },
  } as never);
}

/** A decoder on receiver `rx` (replacing any), tuned to `dialHz` if given, its window opened. */
export function attach(rx: number, mode: D.AnyMode, dialHz?: number): void {
  const had = useStore.getState().decoders[rx];
  if (had) {
    windows.close(winId(rx));
    if (D.modeOf(had) !== mode) stopTx(rx);
  }
  const spec = D.specFor(mode, { fst4: P.get('fst4Period'), fst4w: P.get('fst4wPeriod') });
  const q = decmute.started(mode, had, muteOf(rx));
  setMute(rx, q.mute);
  put(rx, { ...spec, ...(had?.win ? { win: had.win } : {}), ...(q.muted ? { muted: true as const } : {}) });
  resubscribe(rx);
  if (dialHz !== undefined && mode === 'sstv') tuneToSstv(rx, dialHz);
  else if (dialHz !== undefined) tuneToDial(rx, dialHz);
  if (!show(rx)) notify(`${D.label(spec)} is decoding; the browser didn't open its window (allow pop-ups for this page, or click its button again)`);
}

/** The receiver's WSPR transmitting (made once, kept while the decoder is on it, window or no window): its dial,
 * hops to a band's dial, the tune carrier, and the transmitter's forward power. */
export function wsprDriver(rx: number): wsprtx.WsprTx {
  return wsprtx.of(rx, {
    dialHz: () => vfo.rxHz(useStore.getState().receivers[rx]?.params),
    source: () => `WSPR on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`,
    setDial: (hz) => tuneToDial(rx, hz),
    powerW: () => txctl.get()?.powerW() ?? NaN,
    driveDb: () => {
      const d = txctl.get()?.drive();
      return d ? d.driveDb + wsprtx.DRIVE4_DB * (d.drive4 - 15) : NaN;
    },
    tune: (on) => {
      const c = txctl.get();
      if (!c) return 'the Transmit panel isn’t connected';
      if (!on) return c.tune() ? c.catTune(false) : null;
      return c.catTune(true);
    },
  });
}

/** The receiver's FST4W transmitting, the same way. */
export function fst4wDriver(rx: number): fst4wtx.Fst4wTx {
  return fst4wtx.of(rx, {
    dialHz: () => vfo.rxHz(useStore.getState().receivers[rx]?.params),
    period: () => {
      const s = useStore.getState().decoders[rx];
      return s?.kind === 'fst4w' ? s.opts.period : 120;
    },
    source: () => `FST4W on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`,
    powerW: () => txctl.get()?.powerW() ?? NaN,
    driveDb: () => {
      const d = txctl.get()?.drive();
      return d ? d.driveDb + wsprtx.DRIVE4_DB * (d.drive4 - 15) : NaN;
    },
    overS: () => txctl.get()?.overS() ?? NaN,
  });
}

/** The receiver's transmit drivers stopped (whichever kind it had). */
function stopTx(rx: number): void {
  ftqso.drop(rx);
  wsprtx.drop(rx);
  fst4wtx.drop(rx);
}

let presence = false;

/** The QSO driver of receiver `rx`'s FT decoder (made if its window hasn't yet), or null without one. */
export function ftQsoOf(rx: number): ftqso.FtQso | null {
  // (a click or key in any of the page's windows restarts every FT decoder's Tx watchdog, as a click or key in its
  // own window does: the operator is there)
  if (!presence) {
    presence = true;
    windows.onOperator(() => ftqso.all().forEach(([, q]) => q.seq.touched()));
  }
  const spec = useStore.getState().decoders[rx];
  if (!spec || spec.kind !== 'ft') return null;
  return ftqso.of(rx, spec.opts.mode, {
    dialHz: () => {
      const rr = useStore.getState().receivers[rx];
      return rr ? vfo.rxHz(rr.params) : 0;
    },
    source: () => {
      const st = useStore.getState();
      const sp = st.decoders[rx];
      return `${sp ? D.label(sp) : 'FT8'} on ${V.letter(Object.keys(st.receivers).map(Number), rx)}`;
    },
  });
}

/** The decoder off the receiver (its window closes; the audio goes back to the global choice). */
export function detach(rx: number): void {
  stopTx(rx);
  windows.close(winId(rx));
  setMute(rx, decmute.stopped(useStore.getState().decoders[rx], muteOf(rx)));
  put(rx, null);
  resubscribe(rx);
}

/** The decoder's window, opened (or brought forward). False when the browser refused it. On a phone it's the Digital
 * view, turned to it (`back`: it's only being restored, so what the operator is looking at stays). */
export function show(rx: number, back = false): boolean {
  const spec = useStore.getState().decoders[rx];
  if (!spec) return false;
  if (!windows.available()) {
    if (!spec.shown) update(rx, (s) => ({ ...s, shown: true }));
    if (!back) showDigital(rx);
    return true;
  }
  const id = winId(rx);
  if (windows.focus(id)) return true;
  // (first opened tall, the decodes need the room, up to the screen's height; after, as it was left; either way
  // fitted to the screen as it opens)
  const scr = windows.screenNow();
  const tall = Math.min(1000, (scr.availHeight || 1000) - windows.FRAME.h);
  const ok = windows.open(id, {
    size: { w: 1100, h: tall },
    at: spec.win,
    onMoved: (g) => update(rx, (s) => ({ ...s, win: g })),
    onClosed: () => update(rx, (s) => ({ ...s, shown: false })),
  });
  if (!ok) return false;
  update(rx, (s) => ({ ...s, shown: true }));
  return true;
}

/** The receiver went: its decoder and window with it. */
export function gone(rx: number): void {
  stopTx(rx);
  windows.close(winId(rx));
  put(rx, null);
}
