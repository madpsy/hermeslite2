import { range } from '../engine/pad';
import { Opener, Turn } from './Pad';
import { SET_PASSWORD } from './access';
import { winOf } from './winof';
import * as datatx from '../engine/datatx';
import { setTxNow } from '../engine/smeter';
import * as atu from '../engine/atu';
import * as oc from '../engine/oc';
import * as swr from '../engine/swr';
import * as txlog from '../engine/txlog';
import * as watchctl from './watchctl';
import { TxSummary } from './TxLog';
import { DeviceSelect } from './Devices';
import * as P from '../engine/prefs';
import { PAD } from '../engine/phone';
import { InPanel, useDock, usePanel, useSlot } from './Dock';
import { useOnScreen } from './Widgets';
import * as txctl from './txctl';
import * as fnreg from './fnreg';
import * as windows from '../engine/windows';
import * as ticker from '../engine/ticker';
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { VoiceKeyer, type KeyerCtl } from './VoiceKeyer';
import { CfcEditor } from './Cfc';
import { CwMemories } from './CwMemories';
import * as vfo from '../engine/vfo';
import * as V from '../engine/vfos';
import * as R from '../engine/repeater';
import * as TP from '../engine/txprofiles';
import * as BW from '../engine/txbw';
import { family, flat, profileFor, profileWhyNot, radeCallProblem, txMode } from '../engine/txmode';
import { useRade } from '../engine/rade/runs';
import { useStation } from '../engine/station';
import { notify } from '../store';
import * as tunectl from './tunectl';
import { OffsetControl } from './Offset';
import * as vfoctl from './vfoctl';
import { useStore } from '../store';
import { TxSocket } from '../wire/txsocket';
import { micDeclined, Mic, type MicCodec } from '../engine/mic';
import * as hostaudio from '../engine/hostaudio';
import { Sidetone } from '../engine/sidetone';
import { Keyer, loadSettings as loadKeyer, saveSettings as saveKeyer, type KeyerMode, type KeyerSettings, type Paddle } from '../engine/keyer';
import * as ctltargets from './ctltargets';
import { MonitorOut, txHeard, txTap } from '../engine/monitor';
import { PureSignalPanel } from './PureSignal';
import { VoxPanel } from './Vox';
import { ThresholdMeter } from './Vox';
import { ChainStrip, TxScope } from './TxChain';
import { TxSpectrum } from './TxSpectrum';
import { maxHzFor } from '../engine/txspec';
import { GATE_DEFAULTS, GATE_LIMITS, HYSTERESIS_DB } from '../engine/gate';
import { cleanVox, voxKept, fmtLock, LOCK_PRESETS, lockTime, Vox, gateThroughServer, voxThrough, voxThroughServer, type VoxSettings } from '../engine/vox';
import { countdownClass, fmtMS } from '../engine/countdown';
import { Num, Toggle } from './controls';
import { TxMeters } from './TxMeters';
import { TxTrend } from './TxTrend';
import { Passband } from './TxPassband';
import { BandView } from './BandView';
import { Cards } from './Cards';
import { GainMeter } from './GainMeter';
import { TalkBar } from './TalkBar';
import { ValueBar } from './ValueBar';
import { EqEditor } from './EqEditor';
import { VoiceMatch } from './VoiceMatch';
import type { SpecSource } from './spectra';
import * as TK from '../engine/txkept';
import * as DB from '../engine/driveband';
import * as Dev from '../engine/devices';
import * as K from '../engine/keys';
import { Settle } from '../engine/settle';
import { macKey } from '../engine/kept';
import * as cwsent from '../engine/cwsent';
import * as airplay from '../engine/airplay';

/** A kept message's fields, as settings to send (the set ones only). */
const strip = (m: TxSettings): Partial<TxSettings> =>
  Object.fromEntries(Object.entries(m).filter(([k, v]) => k !== '$typeName' && v !== undefined)) as Partial<TxSettings>;
import { fromWire, toWire } from './eqwire';
import { AmpPanel } from './AmpPanel';
import * as ctlctl from './ctlctl';
import { AmpAction } from '../wire/gen/control_pb';
import { AmpState, DataTxState_State, Mode, RadeVersion, TxModeKind, TxProfile, type PsState, type TestSignal, type TxAudio, type TxSettings, type TxStatus } from '../wire/gen/control_pb';

const PROFILES: [TxProfile, string, string][] = [
  [TxProfile.PROFILE_FULL, 'Full', 'Even, a broadcast voice in a 3 kHz channel: 50 Hz – 3.05 kHz, the boom taken down and the presence up, light processing'],
  [TxProfile.PROFILE_ESSB, 'ESSB', 'Full and phat: eSSB 50 Hz – 4 kHz, Full’s balance with the bottom end up and air on top, the broadcast rack (bass enhancer, exciter, de-esser, heavy clean compression)'],
  [TxProfile.PROFILE_RAGCHEW, 'Rag-chew', 'The everyday sound: the standard 2.9 kHz channel (100 Hz – 2.9 kHz) with Full’s balance and moderate compression'],
  [TxProfile.PROFILE_DX, 'DX', 'Narrower and denser: more talk power, less bottom end (300 Hz – 2.7 kHz)'],
  [TxProfile.PROFILE_CONTEST, 'Contest', 'The most talk power: 350 Hz – 2.5 kHz, hard compression and deep clipping, for pile-ups'],
  [TxProfile.PROFILE_DATA, 'Data', 'Flat: every audio process off but the ALC'],
];

/** A frequency in millihertz as kHz with grouped digits: 14 205.000 → "14 205.000". */
function fmtKhz(mhz: bigint): string {
  const khz = Number(mhz) / 1e6;
  const [i, f] = khz.toFixed(3).split('.');
  return `${i!.replace(/\B(?=(\d{3})+(?!\d))/g, ' ')}.${f} kHz`;
}

/** The radio's transmitter states (HLS1), for people. */
const RADIO_STATE: Record<string, string> = {
  NotAllowed: 'Standby',
  Idle: 'Ready',
  Waiting: 'Starting',
  Sequencing: 'Relays',
  Keyed: 'Transmitting',
  Ending: 'Ending',
  Tune: 'Tune',
  KeyJack: 'Key jack',
};


/** A horizontal meter: value in dB over [lo, hi]; `gr` draws from the right (gain reduction). */
function Meter({ label, value, lo, hi, gr, unit = 'dB', warnAt, title }: { label: string; value: number; lo: number; hi: number; gr?: boolean; unit?: string; warnAt?: number; title?: string }) {
  const f = Math.max(0, Math.min(1, (value - lo) / (hi - lo)));
  const warn = warnAt !== undefined && (gr ? value <= warnAt : value >= warnAt);
  return (
    <div className={`txm ${warn ? 'warn' : ''}`} title={`${title ? `${title}. ` : `${label}: `}Now ${Number.isFinite(value) ? value.toFixed(1) : '---'} ${unit}`}>
      <span className="st-l">{label}</span>
      <span className="txm-bar">
        <span style={gr ? { left: `${f * 100}%`, right: 0 } : { width: `${f * 100}%` }} className={gr ? 'gr' : ''} />
      </span>
      <span className="st-v">{Number.isFinite(value) ? value.toFixed(1) : '---'}</span>
    </div>
  );
}

/** The TX monitor's spectrum, 0–4 kHz (audio), with the transmit passband marked. */
/** The monitor's two traces: the chain's output, and the I/Q as sent (a validated pair on the dark surface). */
/** Said when the chosen microphone can't be had and the default stands in. */
const MIC_GONE = 'The chosen microphone isn’t there: using the default (Devices… to choose)';
const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

const MON_CHAIN = '#4cb860';
/** The two-tone's second tone: 190 Hz above the first (1 kHz), as an ACOM amplifier counts the drive's frequency
 * before it amplifies and can't count two tones 200 Hz or more apart (it keys, with no output). */
const TONE_SPACING_HZ = 190;
const TONE_F2_HZ = 1000 + TONE_SPACING_HZ;
export const MON_SENT = '#338ced';

function MonitorScope({ mon, lo, hi }: { mon: MonitorOut; lo: number; hi: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const win = winOf(ref.current);
    let raf = 0;
    const bins = new Float32Array(2048);
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const c = ref.current;
      if (!c) return;
      const dpr = win.devicePixelRatio;
      const w = c.clientWidth * dpr;
      const h = c.clientHeight * dpr;
      if (c.width !== w || c.height !== h) {
        c.width = w;
        c.height = h;
      }
      const g = c.getContext('2d')!;
      g.clearRect(0, 0, w, h);
      const fmax = 4000;
      const x = (f: number) => (f / fmax) * w;
      const y = (db: number) => h * (1 - (Math.max(-100, Math.min(0, db)) + 100) / 100);
      // the passband
      g.fillStyle = 'rgba(80, 160, 255, 0.10)';
      g.fillRect(x(lo), 0, x(hi) - x(lo), h);
      // grid: every 500 Hz and 20 dB
      g.strokeStyle = css('--grid-1');
      g.lineWidth = 1;
      g.beginPath();
      for (let f = 500; f < fmax; f += 500) {
        g.moveTo(x(f), 0);
        g.lineTo(x(f), h);
      }
      for (let d = -20; d > -100; d -= 20) {
        g.moveTo(0, y(d));
        g.lineTo(w, y(d));
      }
      g.stroke();
      g.fillStyle = css('--grid-text');
      g.font = `${10 * dpr}px sans-serif`;
      for (let f = 1000; f < fmax; f += 1000) g.fillText(`${f / 1000}k`, x(f) + 2, h - 3);
      // The chain's output (green), and the I/Q as sent (blue, while on the air): the same unless Level, the back-off
      // or PureSignal changed it.
      const n = Math.floor((fmax / 24000) * bins.length);
      const now = performance.now();
      const trace = (color: string) => {
        g.strokeStyle = color;
        g.lineWidth = 1.5 * dpr;
        g.beginPath();
        for (let i = 0; i < n; i++) {
          const px = (i / n) * w;
          const py = y(bins[i]!);
          if (i === 0) g.moveTo(px, py);
          else g.lineTo(px, py);
        }
        g.stroke();
      };
      const chain = now - mon.lastAudio < 400;
      const sent = now - mon.lastSent < 400;
      if (chain) {
        mon.audioSpectrum.db(bins);
        trace(MON_CHAIN);
      }
      if (sent) {
        mon.sentSpectrum.db(bins);
        trace(MON_SENT);
      }
      if (chain || sent) {
        g.textAlign = 'right';
        g.fillStyle = MON_CHAIN;
        g.fillText('Chain out', w - (sent ? 62 : 4) * dpr, 12 * dpr);
        if (sent) {
          g.fillStyle = MON_SENT;
          g.fillText('As sent', w - 4 * dpr, 12 * dpr);
        }
        g.textAlign = 'left';
      }
    };
    raf = win.requestAnimationFrame(draw);
    return () => win.cancelAnimationFrame(raf);
  }, [mon, lo, hi]);
  return <canvas ref={ref} className="monscope" aria-label="TX monitor spectrum" />;
}

/** A dB figure with its sign ("+0.7 dB", "−1.2 dB"). */
const fmtDb = (v: number) => `${v >= 0 ? '+' : '−'}${Math.abs(v).toFixed(1)} dB`;

export function TransmitPanel() {
  const access = useStore((s) => s.access);
  if (access !== 'full')
    return (
      <InPanel id="key">
        <section className="txpanel txlocked" aria-label="Transmit">
          <span className="st-l">Transmit</span>
          <span className="st-v dim">You can only listen from this computer: the server has no password set. {SET_PASSWORD}</span>
        </section>
      </InPanel>
    );
  return <TransmitPanelInner />;
}

function TransmitPanelInner() {
  const welcome = useStore((s) => s.welcome);
  const bound = useStore((s) => s.bound);
  const receivers = useStore((s) => s.receivers);
  const selectedRx = useStore((s) => s.selectedRx);
  const [status, setStatus] = useState<TxStatus | null>(null);
  const xvtr = useStore((s) => s.xvtr);
  const [connected, setConnected] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [ampErr, setAmpErr] = useState<string | null>(null);
  const ampReq = useRef(0);
  const [micOn, setMicOn] = useState(false);
  const [micLevel, setMicLevel] = useState(-120);
  const [codec, setCodec] = useState<MicCodec>(() => P.get('micCodec'));
  const [data, setData] = useState(false);
  const [profile, setProfile] = useState<TxProfile>(TxProfile.PROFILE_FULL);
  // Named profiles (this browser's), and the one on now (null: a built-in, or changed since).
  const [profiles, setProfilesState] = useState<TP.Profiles>(TP.load);
  const setProfiles = (p: TP.Profiles) => {
    setProfilesState(p);
    TP.save(p);
  };
  const [named, setNamed] = useState<string | null>(null);
  const [profName, setProfName] = useState('');
  // `mox`: PTT latched by the lock (until `latchUntil`, performance.now() ms, or a tap).
  const [mox, setMox] = useState(false);
  // PTT held by a program through CAT: with the microphone, or with its own audio (TCI).
  const [catKey, setCatKey] = useState<'' | 'mic' | 'tci'>('');
  const [lockOn, setLockOn] = useState(() => P.get('pttLock'));
  const [lockS, setLockS] = useState(() => P.get('pttLockS'));
  const [lockCustom, setLockCustom] = useState(false);
  const [latchUntil, setLatchUntil] = useState(0);
  const [nowMs, setNowMs] = useState(0);
  const [vox, setVoxS] = useState<VoxSettings>(() => ({ ...P.get('vox'), on: false }));
  const [voxOpen, setVoxOpen, voxUp] = usePanel('vox');
  const voxSeen = useOnScreen('vox');
  // The noise gate as the page's detector sees the mic (for the meter while the chain isn't running): level, open.
  const [gateLocal, setGateLocal] = useState<{ level: number; open: boolean } | null>(null);
  // The voice keyer: its panel, whether it wants the transmitter on, and its stop.
  const [vkOpen, setVkOpen, vkUp] = usePanel('vk');
  const [vkKeyed, setVkKeyed] = useState(false);
  // A recording on the air (the recordings window's player, through engine/airplay).
  const [airKeyed, setAirKeyed] = useState(false);
  const vkCtl = useRef<KeyerCtl | null>(null);
  const [voxKeyed, setVoxKeyed] = useState(false);
  const voxRef = useRef(new Vox());
  const voxCfg = useRef(vox);
  voxCfg.current = vox;
  const voxAllowed = useRef(false);
  const voxKeyedRef = useRef(false);
  const [hold, setHold] = useState(false);
  const [tune, setTune] = useState(false);
  const [tones, setTones] = useState(false);
  const [open, setOpen, up] = usePanel('txaudio');
  // (its audio and its meters asked for only while it's on the screen: a closed widget isn't)
  const seen = useOnScreen('txaudio') && open;
  const [cwDown, setCwDown] = useState(false);
  const cwDownRef = useRef(false);
  cwDownRef.current = cwDown;
  const [cwText, setCwText] = useState('');
  const [keyerSet, setKeyerSet] = useState<KeyerSettings>(loadKeyer);
  const [paddles, setPaddles] = useState({ dit: false, dah: false });
  const [sidetoneDb, setSidetoneDb] = useState(() => P.get('sidetoneDb'));
  const [sidetoneOn, setSidetoneOn] = useState(() => P.get('sidetoneOn'));
  // (the sidetone's gain: off, or its level; -60 dB is off too)
  const sidetoneGain = () => (!sidetoneOn || sidetoneDb <= -60 ? 0 : 10 ** (sidetoneDb / 20));
  const [monOn, setMonOn] = useState(() => P.get('monitorOn'));
  // (the monitor turned on by rehearsal, not by the operator: off again with it)
  const monByRehearse = useRef(false);
  const tapWanted = useSyncExternalStore(txTap.onChange, txTap.wanted);
  // (a recording with the operator's side: the transmitted audio, as sent)
  const heardWanted = useSyncExternalStore(txHeard.onChange, txHeard.wanted);
  const txRx = useStore((s) => s.txRx);
  const [splitUp, setSplitUp] = useState(() => P.get('splitUpKhz'));
  // XIT: the transmitter off the dial (kept across sessions, like a radio's).
  const [xit, setXitState] = useState<{ on: boolean; hz: number }>(() => P.get('xit'));
  const setXit = (on: boolean, hz: number) => {
    const v = { on, hz: vfo.clampOffset(hz) };
    setXitState(v);
    P.put('xit', v);
  };
  // FM repeater shift (kept, with each band's offset).
  const [shift, setShiftState] = useState<R.Shift>(R.load);
  const setShift = (s: R.Shift) => {
    setShiftState(s);
    R.save(s);
  };
  const [psOpen, setPsOpen, psUp] = usePanel('ps');
  const docked = useDock((s) => s.docked);
  const phonePanel = useDock((s) => s.phone);
  const vkPanel = useSlot('vk');
  const [psOn, setPsOn] = useState(() => P.get('psOn'));
  const [psCorrect, setPsCorrect] = useState(() => P.get('psCorrect'));
  const [psAuto, setPsAuto] = useState(() => P.get('psAuto'));
  const [ps, setPs] = useState<PsState | null>(null);
  const [rehearse, setRehearse] = useState(false);
  const [rehTone, setRehTone] = useState(false);
  const [monDb, setMonDb] = useState(() => P.get('monitorDb'));
  const tx = useRef<{ sock: TxSocket; mic: Mic; tone: Sidetone; mon: MonitorOut } | null>(null);
  const lastFam = useRef('');
  const sentKey = useRef<string>('off');
  // Keeping the settings: the radio they're kept for, and the restore not yet answered (its request id).
  const radioKey = useStore((s) => {
    const r = s.radios.find((x) => x.radioId === s.bound);
    return r ? macKey(r.mac) : null;
  });
  // The radio's antenna tuner (Radios → Antenna tuner): none hides the ATU button.
  const atuKind = useStore((s) => atu.kindOf(s.radios.find((x) => x.radioId === s.bound)?.limits?.atu));
  const atuMaxSwr = useStore((s) => s.radios.find((x) => x.radioId === s.bound)?.limits?.atuMaxSwr || 1.3);
  const filterBoard = useStore((s) => s.radios.find((x) => x.radioId === s.bound)?.filterBoard ?? '');
  // (an amplifier fitted, a gain or a link: how the tune treats it)
  const atuAmp = useStore((s) => {
    const r = s.radios.find((x) => x.radioId === s.bound);
    return r && (r.ampOn || !!r.ampPort) ? atu.ampTuneOf(r.limits?.ampTune) : null;
  });
  const keptFor = useRef<string | null>(null);
  const restoreReq = useRef(0);
  // Drive and level for all bands, or each band's own (this radio's choice): read when the radio is, so the restore
  // below sees it at once; the band they were last set for.
  const driveBands = useRef<{ radio: string | null; d: DB.DriveBands }>({ radio: null, d: DB.DEFAULT });
  const [bandsTick, setBandsTick] = useState(0);
  const lastBand = useRef('');
  const bandsNow = (): DB.DriveBands => {
    if (driveBands.current.radio !== radioKey) driveBands.current = { radio: radioKey, d: radioKey ? DB.load(localStorage, radioKey) : DB.DEFAULT };
    return driveBands.current.d;
  };
  const putBands = (d: DB.DriveBands) => {
    driveBands.current = { radio: radioKey, d };
    if (radioKey) DB.save(localStorage, radioKey, d);
    setBandsTick(bandsTick + 1);
  };

  // The transmitter's receiver: the one TX is locked to (split's B, or a pane's TX), else the selected one. Its dial (not RIT) and mode.
  const rxIds = Object.keys(receivers).map(Number);
  const txId = V.txReceiver(rxIds, selectedRx, txRx);
  const split = txRx !== null && txId === txRx && txRx !== selectedRx; // (locked to the one heard: not split)
  const rx = txId !== null ? receivers[txId] : undefined;
  const freqMhz = rx?.params?.freqMhz;
  const rade = rx?.params?.mode === Mode.RADE;
  const radeVersion = useRade((x) => x.version);
  const station = useStation();
  const mode = txMode(rx?.params?.mode, data, rx?.params?.highHz);
  const cw = mode === TxModeKind.TX_CW;
  const keying = mox || hold || tune || tones || voxKeyed || vkKeyed || airKeyed || !!catKey;
  // A CW over runs from the first key-down or text until its break-in delay ends (the server's PTT): renewals
  // all that time.
  const cwLive = cw && (cwDown || !!status?.ptt);
  const settings = status?.settings;
  const audio = settings?.audio;
  // The TX EQ's and the passband graph's spectra: the mic as it arrives, and the processed audio (from the monitor) when it flows.
  const txSources = useMemo<SpecSource[]>(
    () => [
      { label: 'Mic', color: '--text-2', read: (out) => (tx.current?.mic.running ? (tx.current.mic.spectrum.db(out), true) : false) },
      {
        label: 'Processed',
        color: '--seg-phone',
        read: (out) => (tx.current && performance.now() - tx.current.mon.lastAudio < 400 ? (tx.current.mon.audioSpectrum.db(out), true) : false),
      },
    ],
    [],
  );
  const txMicOnly = useMemo(() => txSources.slice(0, 1), [txSources]); // (the CFC's graph: its own gain is the green there)
  const can = !!status?.canTransmit && mode !== null;
  // A program (HPSDR) or a data transmission has the transmitter: CAT, TCI and VOX wait for it (the operator's PTT
  // stops it).
  const dataSt = status?.data?.state;
  const heldBy = status?.ext
    ? `${status.ext} (HPSDR)`
    : dataSt === DataTxState_State.ARMED || dataSt === DataTxState_State.ON_AIR
      ? 'a data transmission'
      : '';
  const refusedAll = !rx
    ? 'Choose a receiver to transmit on (click the spectrum to make one)'
    : mode === null
      ? 'This mode can’t transmit (USB, LSB, CW, AM, FM and RADE can)'
      : (rade && radeCallProblem(station.call, radeVersion)) || status?.refused || '';
  // (a protection trip held: Acknowledge lets it go. An SWR trip (not a sweep's) holds only what keys by itself (a
  // decoder's Enable Tx, a program): the operator's own PTT, Tune, tones, key and ATU are never blocked by it, each
  // cut as before if the SWR is over the trip, and the server takes any of them as the acknowledgement)
  const tripHeld = /acknowledge to transmit again$/.test(refusedAll);
  const swrTrip = tripHeld && /^SWR \d/.test(refusedAll);
  const refused = swrTrip ? '' : refusedAll;

  // A recording on the air (the recordings window): only when nothing else transmits, stopped by anything else that
  // keys, by the transmitter becoming unavailable, and when this panel goes.
  const airWhy = useRef('');
  airWhy.current = !tx.current
    ? 'The transmitter isn’t connected'
    : refused
      ? refused
      : !can
        ? 'This radio can’t transmit now'
        : cw
          ? 'In CW the key sends: switch to a voice or data mode to transmit a recording'
          : rehearse
            ? 'Rehearse is on: turn it off first'
            : mox || hold || tune || tones || voxKeyed || vkKeyed || !!catKey || cwLive || (!airKeyed && (!!status?.keyed || !!status?.ptt))
              ? 'Something is already transmitting: stop it first'
              : '';
  useEffect(() => {
    airplay.register({
      why: () => airWhy.current,
      key: (on) => setAirKeyed(on),
      inject: (f) => tx.current?.mic.inject(f),
    });
    return () => airplay.register(null);
  }, []);
  useEffect(() => {
    if (airKeyed && (!can || !!refused || cw || rehearse || mox || hold || tune || tones || vkKeyed || !!catKey)) airplay.stop();
  }, [airKeyed, can, refused, cw, rehearse, mox, hold, tune, tones, vkKeyed, catKey]);

  // A profile from its button (or CAT's data on and off): Data is the flat chain DIGU/DIGL send with.
  function chooseProfile(p: TxProfile) {
    // (one the mode doesn't take: its button is off, and a controller's or CAT's ask is let go)
    if (profileWhyNot(p, rx?.params?.mode, rx?.params?.highHz) !== null) return;
    setProfile(p);
    setNamed(null);
    if (p === TxProfile.PROFILE_DATA) setData(true);
    else if (data) setData(false);
    const m = txMode(rx?.params?.mode, p === TxProfile.PROFILE_DATA, rx?.params?.highHz);
    send({ profile: p, ...(m !== null ? { mode: m } : {}) });
  }

  // CAT's handle on the transmitter (the latest values through a ref: CAT calls in at any time).
  const liveCw = useRef<{ send: (text: string, wpm?: number) => string | null; stop: () => void; txId: number | null; cw: boolean; wpm: number; setWpm: (w: number) => void }>({
    send: () => 'not ready',
    stop: () => {},
    txId: null,
    cw: false,
    wpm: 20,
    setWpm: () => {},
  });
  // (a controller's handles, the latest through a ref)
  const ctlLive = useRef<{ setDrive: (p: { driveDb: number }) => void; driveFor: txctl.TxCtl['driveFor']; paddle: (p: Paddle, down: boolean, mode: KeyerMode) => void; lights: () => ReturnType<txctl.TxCtl['lights']> }>({
    setDrive: () => {},
    driveFor: () => null,
    paddle: () => {},
    lights: () => ({ vox: false, cw: false, tuning: false, amp: false, fault: false }),
  });
  // The catalogue's entries this panel owns (ui/fnreg.ts: a controller or a shortcut reaches them), the latest setters
  // through a ref.
  const fnLive = useRef<Record<string, fnreg.Provider>>({});
  useEffect(() => {
    const ids = ['xit.toggle', 'tx.splitup', 'tx.atu', 'tx.tone', 'tx.vox', 'tx.voxthr', 'tx.mic', 'tx.lock', 'tx.tunelevel', 'tx.micgain', 'tx.comp', 'tx.compthr', 'tx.monitor', 'tx.monlevel', 'tx.ps', 'tx.rehearse', 'tx.sidetone', 'amp.operate', 'amp.antenna'];
    return fnreg.provide(
      Object.fromEntries(
        ids.map((id) => [
          id,
          {
            get: () => fnLive.current[id]?.get?.(),
            set: (v: number) => fnLive.current[id]?.set?.(v),
            on: () => fnLive.current[id]?.on?.(),
            setOn: (on: boolean) => fnLive.current[id]?.setOn?.(on),
            run: () => fnLive.current[id]?.run?.(),
          },
        ]),
      ),
    );
  }, []);
  const live = useRef({ data, xit, setXit, can, refused, micOn, cw, tune, tones, rehearse, status, chooseProfile, heldBy });
  live.current = { data, xit, setXit, can, refused, micOn, cw, tune, tones, rehearse, status, chooseProfile, heldBy };
  useEffect(() => {
    txctl.register({
      drop: (what) => dropFor.current(what),
      data: () => live.current.data,
      setData: (on) => live.current.chooseProfile(on ? TxProfile.PROFILE_DATA : TxProfile.PROFILE_FULL),
      xitHz: () => (live.current.xit.on ? live.current.xit.hz : 0),
      setXitHz: (hz) => live.current.setXit(hz !== 0, hz === 0 ? live.current.xit.hz : hz),
      catPtt: (on, own) => {
        if (!on) {
          setCatKey('');
          return null;
        }
        const l = live.current;
        if (!l.can || l.refused) return l.refused || 'this radio can’t transmit';
        if (l.cw) return 'CW keys from the paddles, the key or text, not PTT';
        if (!own && !l.micOn) return 'the microphone is off (it is the audio source: turn it on)';
        if (l.tune || l.tones || l.rehearse) return 'the transmitter is busy (tune, tones or rehearse)';
        if (l.heldBy) return `the transmitter is in use by ${l.heldBy}`;
        setCatKey(own ? 'tci' : 'mic');
        return null;
      },
      canPtt: () => {
        const l = live.current;
        return l.can && !l.refused && !l.cw && l.micOn;
      },
      canTx: () => {
        const l = live.current;
        return l.can && !l.refused && !l.cw;
      },
      tune: () => live.current.tune,
      catTune: (on) => {
        const l = live.current;
        if (!on) {
          setTune(false);
          return null;
        }
        if (!l.can || l.refused) return l.refused || 'this radio can’t transmit';
        if (l.tones || l.rehearse) return 'the transmitter is busy (tones or rehearse)';
        setTune(true);
        return null;
      },
      micStream: () => (tx.current?.mic.running ? tx.current.mic.mediaStream : null),
      powerW: () => live.current.status?.fwdW ?? NaN,
      overS: () => (live.current.status && !live.current.tune ? live.current.status.timeoutS || NaN : NaN),
      drive: () => {
        const s = live.current.status?.settings;
        return s && s.driveDb !== undefined ? { driveDb: s.driveDb, drive4: s.drive4 ?? 15 } : null;
      },
      swr: () => live.current.status?.swr ?? NaN,
      cwSend: (text, wpm) => liveCw.current.send(text, wpm),
      cwStop: () => liveCw.current.stop(),
      cwOn: () => (liveCw.current.cw ? liveCw.current.txId : null),
      cwWpm: () => liveCw.current.wpm,
      setCwWpm: (w) => liveCw.current.setWpm(w),
      driveFor: (hz) => ctlLive.current.driveFor(hz),
      setDriveDb: (db) => ctlLive.current.setDrive({ driveDb: db }),
      paddle: (p, down, mode) => ctlLive.current.paddle(p, down, mode),
      paddleStop: () => ctlKeyer.current?.stop(),
      lights: () => ctlLive.current.lights(),
    });
    return () => txctl.register(null);
  }, []);

  // Every reason to transmit let go of at once: when the server ends an over, and when either connection drops or the
  // radio goes (nothing may come back keyed on its own after a reconnect).
  const dropKeying = () => {
    setMox(false);
    setLatchUntil(0);
    setCatKey('');
    voxRef.current.reset();
    voxKeyedRef.current = false;
    setVoxKeyed(false);
    setTune(false);
    setHold(false);
    setTones(false);
    setCwDown(false);
    vkCtl.current?.stop();
    airplay.stop();
  };
  const dropRef = useRef(dropKeying);
  dropRef.current = dropKeying;
  // (a window with the controls of these gone: ui/Dock.tsx)
  const dropFor = useRef<(what: 'all' | 'tests') => void>(() => {});
  dropFor.current = (what) => {
    if (tones) setTonesOn(false);
    if (rehearse) setRehearseOn(false);
    if (what === 'tests') return;
    dropKeying();
    if (liveCw.current.cw) liveCw.current.stop();
  };
  const rxUp = useStore((s) => s.connected);
  useEffect(() => {
    if (!rxUp || bound === null) dropKeying();
  }, [rxUp, bound]);
  // (a PTT held through a change to or from CW: its release would go to the other path)
  useEffect(() => setHold(false), [cw]);

  // The socket and the mic, for the page's life.
  useEffect(() => {
    const mon = new MonitorOut();
    const sock = new TxSocket({
      onMonitor: (c, p, s) => mon.push(c, p, s),
      onHostMic: (c, p, n) => tx.current?.mic.hostFrame(c, p, n),
      onVox: (v) => tx.current?.mic.voxReading(v),
      onHostMicState: (s) => {
        if (s.error) {
          const m = tx.current?.mic;
          if (m?.onHostDevice) {
            m.stop();
            setMicOn(false);
            setMox(false);
          }
          setError(`Microphone on the server computer: ${s.error}`);
        } else if (s.device) {
          // (opened afresh: a new device's frames, numbered afresh; sending, if it was, starts again from the next)
          tx.current?.mic.resendHost();
          if (s.instead) notify(`The chosen microphone isn’t on the server computer now: taking its default (${s.name})`);
        }
      },
      onPs: (p) => setPs(p),
      onData: (d) => datatx.received(d),
      onChecked: (c) => datatx.receivedCheck(c),
      onOver: (o, req) => {
        txlog.receivedOver(o, req);
        // (an over as it ends; not one asked for from the log)
        if (!req) watchctl.txOver(o);
      },
      onHistory: (p, req) => txlog.receivedPage(p, req),
      onSweepPlan: swr.receivedPlan,
      onSweep: swr.receivedState,
      // (the footswitch of a controller on the server computer, in a voice mode: as a control's PTT here)
      onCtlPtt: (on) => ctltargets.button({ t: 'ptt' }, on, 'server:foot'),
      // (the paddle of a controller on the server computer, keyed there: its sidetone here, as the page's own paddle's)
      onCtlSidetone: (down, delayMs) => toneFn.current(down, performance.now() + delayMs),
      onStatus: (s, req) => {
        datatx.setEncoders(s.encoders);
        datatx.setDrive(s);
        // (the restore's reply: from here on, what the server reports is what's kept)
        if (restoreReq.current && req >= restoreReq.current) restoreReq.current = 0;
        setStatus(s);
        setTxNow(s);
        watchctl.txStatus(s);
        // (a hello before /ws/rx had the session again, after a server restart, is answered by the hello after it)
        setError((e) => (e?.includes('needs the session') ? null : e));
        const o = useStore.getState().ocNow;
        const io = s.ioBoard ? { version: s.ioBoard.version, firmware: s.ioBoard.firmware, inputs: s.ioBoard.inputs, tuner: s.ioBoard.tuner, fault: s.ioBoard.fault } : null;
        if (o?.rx !== s.rxOc || o?.tx !== s.filterOc || JSON.stringify(o?.io ?? null) !== JSON.stringify(io)) useStore.setState({ ocNow: { rx: s.rxOc, tx: s.filterOc, io } });
      },
      onError: (m, req) => {
        if (req && req === ampReq.current) setAmpErr(m);
        else if (!txlog.receivedError(m, req)) setError(m);
      },
      onState: (c) => {
        setConnected(c);
        // (the server computer's microphone: a new connection knows nothing of it)
        if (c) tx.current?.mic.resendHost();
        datatx.attach(c ? (m) => sock.send(m as never) : null);
        txlog.attach(c ? (m) => sock.send(m as never) : null);
        swr.attach(c ? (m) => sock.send(m as never) : null);
        if (!c) {
          dropRef.current();
          ctltargets.pttUp('server:foot');
        }
        lastFam.current = ''; // (a new connection starts from the server's defaults: send everything again)
        sentKey.current = 'off';
      },
    });
    const mic = new Mic();
    mic.onFrame = (c, p, fl, n) => sock.sendMic(c, p, fl, n);
    mic.onHost = (m) => sock.send({ case: 'txHostMic', value: { device: m.device, sending: m.sending, fromFrame: m.fromFrame, codec: m.codec === 'opus' ? 1 : 0, vox: m.vox } } as never);
    mic.onEnded = (sending) => {
      // (a chosen microphone gone, unplugged: the default instead, carrying on as it was)
      if (useStore.getState().devices.input && !mic.host) {
        mic
          .start()
          .then(() => {
            mic.sending = sending;
            setError('The chosen microphone stopped (unplugged?): using the default (Devices… to choose)');
          })
          .catch(() => {
            setMicOn(false);
            dropRef.current();
            setError('The microphone stopped (unplugged, or taken by another program): turn it on again');
          });
        return;
      }
      setMicOn(false);
      dropRef.current();
      setError('The microphone stopped (unplugged, or taken by another program): turn it on again');
    };
    // VOX, on every mic frame (before the mic decides whether to send it; through Input NR and the gate, as the server
    // reads it, while either is on).
    mic.onVox = (db, gateOpen, frame) => {
      const v = voxRef.current;
      const cfg = voxCfg.current;
      const spk = useStore.getState().rxAudio?.outputDb() ?? -120;
      const ok = voxAllowed.current && windows.showing();
      const k = v.update(db, spk, performance.now(), ok ? cfg : { ...cfg, on: false }, gateOpen);
      if (k !== voxKeyedRef.current) {
        voxKeyedRef.current = k;
        if (k) mic.trigger(frame);
        setVoxKeyed(k);
      }
    };
    const tone = new Sidetone();
    tx.current = { sock, mic, tone, mon };
    const lvl = window.setInterval(() => {
      setMicLevel(mic.level);
      setGateLocal((g) => {
        const r = mic.running ? mic.gateReading : null;
        const n = r ? { level: Math.round(r.level * 2) / 2, open: r.open } : null;
        return n && g && n.level === g.level && n.open === g.open ? g : n;
      });
    }, 100);
    const off = () => sock.send({ case: 'ptt', value: { on: false, tune: false } } as never);
    window.addEventListener('pagehide', off);
    return () => {
      off();
      window.removeEventListener('pagehide', off);
      window.clearInterval(lvl);
      mic.stop();
      tone.close();
      mon.stop();
      datatx.attach(null);
      txlog.attach(null);
      swr.attach(null);
      sock.close();
      setTxNow(null);
    };
  }, []);

  // Connect once /ws/rx has given a session; hello again whenever the radio binding changes.
  useEffect(() => {
    if (!welcome || !tx.current) return;
    tx.current.sock.connect(welcome.session);
  }, [welcome]);
  useEffect(() => {
    if (tx.current?.sock.open) tx.current.sock.rebind();
  }, [bound]);

  // Another radio: its own kept settings (as on a new connection).
  useEffect(() => {
    lastFam.current = '';
    lastBand.current = '';
  }, [radioKey]);

  // The carrier and mode follow the transmitter's receiver (plus XIT, and in FM the repeater shift unless split).
  const fam = family(mode, rade);
  const fm = mode === TxModeKind.TX_FM;
  const dialHz = freqMhz === undefined ? 0 : Number(freqMhz) / 1000;
  const rptHz = fm && !split ? R.txOffsetHz(shift, dialHz) : 0;
  const txFreq = freqMhz === undefined ? undefined : freqMhz + BigInt(xit.on ? xit.hz * 1000 : 0) + BigInt(rptHz * 1000);
  useEffect(() => {
    if (!tx.current || txFreq === undefined || mode === null || !connected) return;
    const s: Partial<TxSettings> = {
      freqMhz: txFreq,
      mode,
      rade,
      radeVersion: radeVersion === 2 ? RadeVersion.RADE_V2 : RadeVersion.RADE_V1,
      transverter: xvtr,
    };
    const fresh = lastFam.current === '';
    // A new connection (or another radio): this radio's settings as they were kept.
    const kept = radioKey ? TK.load(localStorage, radioKey) : null;
    let restoring = false;
    if (lastFam.current === '' && kept?.common) {
      Object.assign(s, strip(kept.common));
      restoring = true;
    }
    // A different kind of mode: its own settings as they were last; none kept, its profile (an SSB chain's
    // settings don't suit AM or FM).
    // (kept with a profile the mode no longer takes: not restored, the mode's own instead; CW has no profiles)
    const fits = (p: TxProfile) => fam === 'cw' || profileFor(p, mode) === p;
    const famKeptAny = fam !== lastFam.current ? kept?.fam[fam] : undefined;
    const famKept = famKeptAny && fits(famKeptAny.profile as TxProfile) ? famKeptAny : undefined;
    if (famKept) {
      Object.assign(s, strip(famKept.s));
      setProfile(famKept.profile as TxProfile);
      setNamed(famKept.named);
      lastFam.current = fam;
      restoring = true;
    } else if (fam !== lastFam.current) {
      // (the family's own named profile, if it has one)
      const own = TP.forFamily(profiles, fam);
      if (own) {
        Object.assign(s, TP.recall(own));
        setProfile(TxProfile.PROFILE_CUSTOM);
        setNamed(own.name);
      } else {
        // (the profile carried on if the mode takes it, else the mode's own: ESSB from SSB into FM gives Full; Data
        // never carried out of a data mode)
        const carried = named !== null || (profile === TxProfile.PROFILE_DATA && !flat(fam)) ? TxProfile.PROFILE_FULL : profile;
        s.profile = flat(fam) ? TxProfile.PROFILE_DATA : fam === 'cw' ? carried : profileFor(carried, mode);
        if (named !== null || s.profile !== profile) {
          setProfile(s.profile);
          setNamed(null);
        }
      }
      // (RADE's first time: Input NR on, as FreeDV cleans the speech before its encoder, and the leveller, as the
      // encoder sends the voice's loudness: the far end hears the level that goes in)
      if (fam === 'rade' && !own) s.audio = { ...(s.audio ?? {}), inputNrOn: true, levellerOn: true } as TxAudio;
      lastFam.current = fam;
    }
    // Drive and level per band: another band (or a new connection), its own if it has them.
    const bk = DB.bandKey(Number(txFreq) / 1000, xvtr);
    if (fresh || bk !== lastBand.current) {
      const d = bandsNow();
      const v = DB.recall(d, bk);
      if (v) Object.assign(s, v);
      // (a band new to it: the drive in use, from now on its own)
      else if (d.perBand) putBands(DB.remember(d, bk, { drive4: s.drive4 ?? driveNow.drive4, driveDb: s.driveDb ?? driveNow.driveDb }));
      lastBand.current = bk;
    }
    const req = tx.current.sock.send({ case: 'txSettings', value: s } as never);
    if (restoring) restoreReq.current = req;
    keptFor.current = radioKey;
  }, [txFreq, mode, fam, connected, profile, status?.canTransmit, xvtr, radioKey, radeVersion]);

  // What the server reports, kept for this radio (and this kind of mode, with its profile): a moment after it
  // changes, and only once a restore has been applied (its reply), so the defaults never overwrite what was kept.
  // (by content: the status comes many times a second while the radio reports its meters, each a new copy)
  const saver = useRef(new Settle(400));
  useEffect(() => {
    const st = status?.settings;
    if (!st || !radioKey || keptFor.current !== radioKey || restoreReq.current || !fam || lastFam.current !== fam) return saver.current.cancel();
    const key = `${radioKey}|${fam}|${profile}|${named ?? ''}|${TK.keyOf(st)}`;
    saver.current.offer(key, () => TK.save(localStorage, radioKey, st, fam, profile, named));
  }, [status?.settings, radioKey, fam, profile, named]);
  const setSplitOn = (on: boolean) => vfoctl.split(on);
  /** Why tune or the test tones can't start now (undefined: they can). */
  const startBlock = (what: 'tune' | 'tones'): string | undefined => {
    if (!connected) return 'Transmit is offline: the transmit connection is down';
    if (!status?.canTransmit) return status?.reason || 'This radio doesn’t transmit (receive only, or not bound)';
    if (mode === null) return 'Tune a receiver first: transmit follows it';
    if (refused) return refused;
    if (what === 'tones' && cw) return 'In CW the key sends: the two-tone is a voice test (switch to USB or LSB for it)';
    if (what === 'tones' && tune) return 'Tune is on: turn it off first';
    if (what === 'tune' && (tones || rehTone)) return 'The test tone is on: turn it off first';
    return undefined;
  };

  // PTT and its lease: on/off on change, renewals every 100 ms only while the page is visible and drawing, in the main
  // window or any of its own (also while the server runs an ATU tune: its carrier is under the same lease).
  const atuBusy = !!status?.atuBusy;
  // The tuner's carrier on the air, to the end of it: the radio's "keyed" outlasts the tune by a moment (an over that
  // follows it, Pre-PTT's, is the over's).
  const atuTail = useRef(false);
  // (an SWR sweep's too)
  const sweeping = swr.useSwr((s) => swr.running(s.phase));
  useEffect(() => swr.useSwr.setState({ hz: txFreq === undefined ? null : Number(txFreq) / 1000 }), [txFreq]);
  useEffect(() => {
    const t = tx.current;
    if (!t) return;
    const want = tune ? 'tune' : keying ? 'on' : 'off';
    if (want !== sentKey.current) {
      // (CAT, TCI and VOX alone: automatic, never taking the transmitter from a program or a data transmission)
      const auto = !(mox || hold || tune || tones || vkKeyed || airKeyed);
      t.sock.send({ case: 'ptt', value: { on: want !== 'off', tune: want === 'tune', auto } } as never);
      sentKey.current = want;
    }
    // (the voice keyer's or a recording's frames go in place of the mic's)
    t.mic.sending = (want === 'on' && !tones && !vkKeyed && !airKeyed) || (rehearse && !rehTone && want === 'off');
    if (want === 'off' && !cwLive && !atuBusy && !sweeping) return;
    return ticker.every(100, () => {
      if (windows.alive()) t.sock.send({ case: 'txRenew', value: {} } as never);
    });
  }, [keying, tune, tones, cwLive, rehearse, rehTone, vkKeyed, airKeyed, atuBusy, sweeping, mox, hold]);

  // The PureSignal measurement (again on every new connection).
  useEffect(() => {
    if (!connected || !tx.current) return;
    tx.current.sock.send({ case: 'psControl', value: { monitor: psOn, correct: psOn && psCorrect, autoFeedback: psAuto } } as never);
    if (!psOn) setPs(null);
  }, [psOn, psCorrect, psAuto, connected]);
  const psReset = () => tx.current?.sock.send({ case: 'psControl', value: { monitor: psOn, correct: psOn && psCorrect, reset: true, autoFeedback: psAuto } } as never);

  // The TX monitor and rehearsal (again on every new connection: the server starts with both off).
  useEffect(() => {
    const t = tx.current;
    if (!t || !connected) return;
    // (The audio comes while the Transmit audio window is open too, for its output spectrum, and while a decoder
    // window's waterfall shows its own transmissions: heard only with Monitor.)
    t.mon.playing = monOn;
    // (with the I/Q as sent beside the chain's output, for the monitor and the graphs: on the air, it's what's heard)
    const audio = monOn || seen || tapWanted || heardWanted;
    t.sock.send({ case: 'txMonitor', value: { audio, rehearse, asSent: monOn || seen || heardWanted } } as never);
  }, [monOn, rehearse, connected, seen, tapWanted, heardWanted]);
  useEffect(() => {
    if (tx.current) tx.current.mon.volume = monDb <= -60 ? 0 : 10 ** (monDb / 20);
  }, [monDb]);

  // The server stopped transmitting (time-out, a trip, the lease) while we still want it: the buttons follow.
  const prevPtt = useRef(false);
  useEffect(() => {
    const ptt = !!status?.ptt;
    if (prevPtt.current && !ptt && sentKey.current !== 'off') dropKeying();
    if (prevPtt.current && !ptt && cw) setCwDown(false);
    prevPtt.current = ptt;
  }, [status?.ptt]);

  // Space bar: push to talk while held (not while typing in a field). Space is the app's: its default (a page of
  // scrolling in the focused panel, or a click on the focused button when it's let go) is stopped on every keydown,
  // the key's repeats included, and on the keyup.
  useEffect(() => {
    const isField = (e: KeyboardEvent) => K.typingIn(e.target);
    // (The Ctrl keys alone: what USB paddle adapters send; no shortcut uses them.)
    // (only when chosen, and never with another key: Ctrl+C and the like stay the browser's)
    const paddleOf = (e: KeyboardEvent): Paddle | null =>
      !keyerSet.ctrlPaddles || (e.type === 'keydown' && (e.shiftKey || e.altKey || e.metaKey)) ? null : e.code === 'ControlLeft' ? 'dit' : e.code === 'ControlRight' ? 'dah' : null;
    const down = (e: KeyboardEvent) => {
      // (another key with Ctrl held: a shortcut, so the paddles let go)
      if (e.ctrlKey && !e.code.startsWith('Control') && cw && keyerSet.ctrlPaddles) {
        paddle('dit', false);
        paddle('dah', false);
      }
      const pd = cw && !isField(e) ? paddleOf(e) : null;
      if (pd) {
        e.preventDefault();
        if (!e.repeat) paddle(pd, true);
        return;
      }
      if (e.code !== 'Space' || isField(e)) return;
      e.preventDefault();
      if (e.repeat) return;
      if (stopRef.current.other) {
        stopRef.current.stopOther();
        return;
      }
      if (cw) {
        cwKey(true);
        return;
      }
      if (!micOn || rehTone) return;
      if (lockOn) latch(!mox);
      else setHold(true);
    };
    const up = (e: KeyboardEvent) => {
      const pd = paddleOf(e);
      if (pd) {
        paddle(pd, false);
        return;
      }
      if (e.code !== 'Space') return;
      if (!isField(e)) e.preventDefault();
      if (cw) cwKey(false);
      setHold(false);
    };
    const blur = () => {
      setHold(false);
      cwKey(false);
      keyer.current.stop();
      setPaddles({ dit: false, dah: false });
    };
    window.addEventListener('keydown', down);
    window.addEventListener('keyup', up);
    window.addEventListener('blur', blur);
    return () => {
      window.removeEventListener('keydown', down);
      window.removeEventListener('keyup', up);
      window.removeEventListener('blur', blur);
    };
  }, [micOn, cw, can, refused, sidetoneDb, sidetoneOn, rehTone, lockOn, mox, lockS, status?.timeoutS, keyerSet]);

  // The lock: latched for its time (never past the time-out), a tap releases; the countdown on the button.
  function latch(on: boolean) {
    if (on && (!can || !micOn || !!refused || rehTone)) return;
    if (on) {
      const n = performance.now();
      setLatchUntil(n + 1000 * lockTime(lockS, status?.timeoutS));
      setNowMs(n);
    }
    setMox(on);
  }
  useEffect(() => {
    if (!mox) return;
    return ticker.every(200, () => {
      const n = performance.now();
      setNowMs(n);
      if (n >= latchUntil) setMox(false);
    });
  }, [mox, latchUntil]);
  const setLock = (v: boolean) => {
    setLockOn(v);
    if (!v) setMox(false);
  };
  const setLockTime = (v: number) => {
    const c = lockTime(v, undefined);
    setLockS(c);
  };

  // This panel's settings, kept as they change.
  useEffect(() => P.put('micCodec', codec), [codec]);
  useEffect(() => P.put('pttLock', lockOn), [lockOn]);
  useEffect(() => P.put('pttLockS', lockS), [lockS]);
  useEffect(() => P.put('splitUpKhz', splitUp), [splitUp]);
  useEffect(() => P.put('sidetoneDb', sidetoneDb), [sidetoneDb]);
  useEffect(() => P.put('sidetoneOn', sidetoneOn), [sidetoneOn]);
  useEffect(() => P.put('monitorDb', monDb), [monDb]);
  useEffect(() => P.put('monitorOn', monOn), [monOn]);
  useEffect(() => P.put('psOn', psOn), [psOn]);
  useEffect(() => P.put('psCorrect', psCorrect), [psCorrect]);
  useEffect(() => P.put('psAuto', psAuto), [psAuto]);
  // (the monitor kept on: its audio starts with the page's first click, as the receivers' does)
  useEffect(() => {
    if (!monOn) return;
    const go = () => void tx.current?.mon.start();
    go();
    window.addEventListener('pointerdown', go, { once: true });
    return () => window.removeEventListener('pointerdown', go);
  }, [monOn]);

  // VOX: armed only where speech can transmit; its settings kept, but off with each page (the microphone opens with
  // it, and a noise in the room mustn't key the radio); the mic's lead follows it.
  const voxOk = vox.on && micOn && !cw && can && !refused && !rehTone && !rehearse && !tones && !tune && !heldBy;
  voxAllowed.current = voxOk;
  useEffect(() => {
    if (!voxOk && voxKeyedRef.current) {
      voxRef.current.reset();
      voxKeyedRef.current = false;
      setVoxKeyed(false);
    }
  }, [voxOk]);
  useEffect(() => {
    P.put('vox', voxKept(vox));
    if (tx.current) tx.current.mic.leadMs = vox.leadMs;
  }, [vox]);
  const setVox = (p: Partial<VoxSettings>) => setVoxS((v) => cleanVox({ ...v, ...p }));
  // Input NR and the noise gate are in the server's chain, the gate after Input NR (every audio source goes through
  // them; not in data modes). With either on, VOX hears the mic through them as the server reads it (the frames go to
  // it while VOX listens, or its panel is open for setting the threshold), so the noise they take out doesn't key.
  const ga = status?.settings?.audio;
  const gateOn = !!ga?.gateOn && !flat(fam) && fam !== 'cw';
  const nrOn = (ga?.inputNrOn ?? true) && fam !== 'data' && fam !== 'cw';
  const gateThr = ga?.gateThresholdDbfs ?? GATE_DEFAULTS.thresholdDb;
  const serverVox = voxThroughServer({ micOn, cw, gateOn, nrOn, armed: voxOk, panel: voxOpen && voxSeen });
  // (and for the gate's meter, read by the server too, while the Transmit audio window shows it)
  const serverGate = gateThroughServer({ micOn, voice: !flat(fam) && fam !== 'cw', window: seen });
  useEffect(() => {
    if (!tx.current) return;
    tx.current.mic.serverVox = serverVox;
    tx.current.mic.serverGate = serverGate;
  }, [serverVox, serverGate]);
  const voxNote = !vox.on
    ? ''
    : !micOn
      ? 'turn the microphone on'
      : cw
        ? 'CW uses break-in, not VOX'
        : !can || refused
          ? 'transmit isn’t available here'
          : rehearse
            ? 'off while rehearsing'
            : '';

  const send = (s: Partial<TxSettings>) => tx.current?.sock.send({ case: 'txSettings', value: s } as never);
  // Rehearsal on or off (the TX options' toggle and the Transmit audio window's strip): its audio heard on the monitor.
  const setRehearseOn = (v: boolean) => {
    if (v) {
      void tx.current?.mon.start();
      if (!monOn) monByRehearse.current = true;
      setMonOn(true);
    } else {
      if (rehTone) {
        sendTest({ on: false });
        setRehTone(false);
      }
      if (monByRehearse.current) setMonOn(false);
      monByRehearse.current = false;
    }
    setRehearse(v);
  };
  const sendAudio = (a: Partial<TxAudio>) => {
    setProfile(TxProfile.PROFILE_CUSTOM);
    setNamed(null);
    send({ audio: { eq: [], ...a } as TxAudio });
  };

  // CW: key edges with this page's timestamps (the server plays them at their spacing); the sidetone at once.
  const cwKeyDown = useRef(false);
  function cwKey(down: boolean) {
    const t = tx.current;
    if (!t || down === cwKeyDown.current || (down && (!cw || !can || !!refused))) return;
    cwKeyDown.current = down;
    t.tone.pitch = rx?.params?.cwPitchHz || 600;
    t.tone.volume = sidetoneGain();
    t.tone.key(down);
    t.sock.send({ case: 'cwKey', value: { down, clientMs: performance.now() } } as never);
    t.sock.send({ case: 'txRenew', value: {} } as never);
    if (down) setCwDown(true);
    else setCwDown(false);
  }
  // The paddle keyer: its edges carry their own times (an element's both at its start), the sidetone scheduled to
  // match. The latest edge function through a ref, so the keyer (made once) sees current settings.
  const edgeFn = useRef<(down: boolean, at: number) => void>(() => {});
  // The sidetone alone (an edge keyed by the server, from a controller on its computer).
  const toneFn = useRef<(down: boolean, at: number) => void>(() => {});
  toneFn.current = (down: boolean, at: number) => {
    const t = tx.current;
    if (!t) return;
    t.tone.pitch = rx?.params?.cwPitchHz || 600;
    t.tone.volume = sidetoneGain();
    t.tone.keyAt(down, at);
  };
  edgeFn.current = (down: boolean, at: number) => {
    const t = tx.current;
    if (!t) return;
    toneFn.current(down, at);
    t.sock.send({ case: 'cwKey', value: { down, clientMs: at } } as never);
    t.sock.send({ case: 'txRenew', value: {} } as never);
  };
  const keyer = useRef<Keyer>(null as never);
  if (!keyer.current) keyer.current = new Keyer((d, at) => edgeFn.current(d, at), { setTimeout: (f, ms) => ticker.after(ms, f), clearTimeout: (h) => (h as () => void)() });
  keyer.current.settings = keyerSet;
  keyer.current.wpm = settings?.cw?.wpm ?? 20;
  // A controller's paddle (the E-Coder's): a keyer of its own, in the controller's mode, at this one's speed and
  // weight; the same edges and sidetone.
  const ctlKeyer = useRef<Keyer>(null as never);
  if (!ctlKeyer.current) ctlKeyer.current = new Keyer((d, at) => edgeFn.current(d, at), { setTimeout: (f, ms) => ticker.after(ms, f), clearTimeout: (h) => (h as () => void)() });
  ctlKeyer.current.wpm = settings?.cw?.wpm ?? 20;
  const ctlPaddle = (p: Paddle, down: boolean, mode: KeyerMode) => {
    const k = ctlKeyer.current;
    if (down && (!cw || !can || !!refused)) return;
    if (k.settings.mode !== mode) k.stop();
    k.settings = { ...keyerSet, mode, reverse: false };
    k.paddle(p, down);
  };
  function paddle(p: Paddle, down: boolean) {
    if (down && (!cw || !can || !!refused)) return;
    setPaddles((s) => (s[p] === down ? s : { ...s, [p]: down }));
    keyer.current.paddle(p, down);
  }
  const setKeyer = (s: Partial<KeyerSettings>) => {
    const n = { ...keyerSet, ...s };
    keyer.current.stop();
    setKeyerSet(n);
    saveKeyer(n);
    // (the radio's key jack keys by these too, in the server)
    ctlctl.sendKeyer();
  };
  // Out of CW, or refused: the keyer lets go.
  useEffect(() => {
    if (!cw || !can || refused) {
      keyer.current.stop();
      ctlKeyer.current.stop();
      setPaddles({ dit: false, dah: false });
      // (the straight key too: its sidetone off, and the next press keys again)
      if (cwDownRef.current) edgeFn.current(false, performance.now());
      setCwDown(false);
    }
  }, [cw, can, refused]);

  /** Text to send, at `wpm` (0: the set speed): null if given to the transmitter, else why not. Told to the CW
   * decoder on the transmitting receiver, which shows it. */
  const cwSend = (text: string, wpm = 0): string | null => {
    const t = tx.current;
    if (!text) return null;
    if (!t || !can || refused) return refused || 'this radio can’t transmit';
    if (!cw || txId === null) return 'the transmitter isn’t in CW';
    const w = wpm > 0 ? Math.min(60, Math.max(5, Math.round(wpm))) : (settings?.cw?.wpm ?? 20);
    t.tone.pitch = rx?.params?.cwPitchHz || 600;
    t.tone.volume = sidetoneGain();
    t.tone.text(text, w);
    t.sock.send({ case: 'cwText', value: { text, stop: false, wpm: wpm > 0 ? w : 0 } } as never);
    t.sock.send({ case: 'txRenew', value: {} } as never);
    cwsent.emit({ type: 'text', sent: { rx: txId, text, wpm: w, atMs: Date.now() } });
    return null;
  };
  const cwStop = () => {
    tx.current?.tone.stop();
    tx.current?.sock.send({ case: 'cwText', value: { text: '', stop: true, wpm: 0 } } as never);
    cwsent.emit({ type: 'stop', atMs: Date.now() });
  };
  liveCw.current = { send: cwSend, stop: cwStop, txId, cw, wpm: settings?.cw?.wpm ?? 20, setWpm: (w: number) => cwSet({ wpm: w }) };

  // The marker on the panadapter: where the transmitter is and what it occupies.
  const setStore = useStore((s) => s.set);
  useEffect(() => {
    // (keyed: the over's own carrier, whatever keyed it: a data transmission's or a program's may differ from ours)
    const air = status?.keyed && status.onAirHz ? status.onAirHz : null;
    const f = air ?? (settings?.freqMhz !== undefined ? Number(settings.freqMhz) / 1000 : null);
    if (f === null || !connected || !status?.canTransmit) {
      setStore({ tx: null });
      return;
    }
    const lo = settings?.lowHz ?? 0;
    const hi = settings?.highHz ?? 3000;
    const m = settings?.mode;
    let [a, b] =
      m === TxModeKind.TX_CW ? [f - 100, f + 100]
      : m === TxModeKind.TX_LSB || m === TxModeKind.TX_DIGL ? [f - hi, f - lo]
      : m === TxModeKind.TX_AM ? [f - hi, f + hi]
      : m === TxModeKind.TX_FM ? [f - hi - 5000, f + hi + 5000]
      : [f + lo, f + hi];
    // (a program's signal is whatever it sends: the span the bands are checked over)
    if (air !== null && status?.ext) [a, b] = [f - 3000, f + 3000];
    setStore({ tx: { freq: f, lo: a, hi: b, keyed: !!status?.keyed, refused: !!refusedAll } });
    // Dragging an edge on the spectrum: the audio edges it means, in the mode's sense (LSB mirrors; AM is symmetric).
    const setEdges = (l: number, h: number) => {
      const lo2 = Math.max(0, Math.min(Math.round(l / 10) * 10, 1000));
      const hi2 = Math.max(lo2 + 500, Math.min(Math.round(h / 10) * 10, 12000));
      tx.current?.sock.send({ case: 'txSettings', value: { lowHz: lo2, highHz: hi2 } } as never);
    };
    const edge =
      m === TxModeKind.TX_CW || m === TxModeKind.TX_FM
        ? null
        : (e: 'lo' | 'hi', hz: number) => {
            if (m === TxModeKind.TX_AM) setEdges(lo, Math.abs(hz - f));
            else if (m === TxModeKind.TX_LSB || m === TxModeKind.TX_DIGL) e === 'lo' ? setEdges(lo, f - hz) : setEdges(f - hz, hi);
            else e === 'lo' ? setEdges(hz - f, hi) : setEdges(lo, hz - f);
          };
    setStore({ txEdge: edge });
  }, [settings?.freqMhz, settings?.lowHz, settings?.highHz, settings?.mode, status?.keyed, status?.onAirHz, status?.ext, status?.canTransmit, refusedAll, connected, setStore]);

  // The test signal: its settings as the server has them, with `on` following the Tones button.
  const test = settings?.test;
  const sendTest = (t: Partial<TestSignal>) =>
    send({ test: { on: tones, f1Hz: test?.f1Hz ?? 1000, f2Hz: test?.f2Hz ?? TONE_F2_HZ, levelDbfs: test?.levelDbfs ?? -6, processed: test?.processed ?? false, ...t } as TestSignal });
  const setTonesOn = (v: boolean) => {
    // The generator is set before PTT, so the first samples are already tones (and off only after PTT is up).
    if (v) {
      sendTest({ on: true });
      setTones(true);
    } else {
      setTones(false);
      window.setTimeout(() => sendTest({ on: false }), 200);
    }
  };

  // What has the transmitter other than the operator's PTT: the PTT button (and the space bar) stops it.
  const other = tune ? 'TUNE' : tones ? (test?.f2Hz ? 'TWO-TONE' : 'TONE') : rehTone ? 'TONE' : vkKeyed ? 'VOICE' : airKeyed ? 'PLAYBACK' : catKey === 'tci' ? 'TCI' : catKey ? 'CAT' : null;
  const stopOther = () => {
    if (tune) setTune(false);
    if (tones) setTonesOn(false);
    if (rehTone) {
      sendTest({ on: false });
      setRehTone(false);
    }
    if (vkKeyed) vkCtl.current?.stop();
    if (airKeyed) airplay.stop();
    if (catKey) setCatKey('');
  };
  /** Why PTT can't key now (undefined: it can). */
  const pttWhy = other
    ? undefined
    : !can
      ? startBlock('tune')
      : refused
        ? refused
        : rehTone
          ? 'Turn the rehearsal tone off first'
          : !micOn
            ? 'Turn the microphone on first (Mic off → Mic on, next to PTT)'
            : undefined;
  const stopRef = useRef({ other, stopOther });
  stopRef.current = { other, stopOther };

  // The monitor and the sidetone play where the receivers do.
  const outDev = useStore((s) => s.devices.output);
  useEffect(() => {
    const t = tx.current;
    if (!t) return;
    void t.mon.setSink(outDev).catch(() => undefined);
    void t.tone.setSink(outDev).catch(() => undefined);
  }, [outDev, connected]);

  // Another input chosen while the microphone is on (this browser's, or the server computer's): it moves there.
  const micDev = useStore((s) => s.devices.input);
  const hostIn = hostaudio.useHost((s) => s.input);
  const firstDev = useRef(true);
  useEffect(() => {
    if (firstDev.current) {
      firstDev.current = false;
      return;
    }
    // (another choice: what was said of the last one, or of its failing, no longer holds)
    setError((x) => (x === MIC_GONE || x?.startsWith('Microphone:') ? null : x));
    const m = tx.current?.mic;
    if (!m?.running) return;
    // (mid-over: the new input carries on sending)
    const sending = m.sending;
    m.stop();
    m.host = hostIn;
    const fail = (e: Error) => {
      setMicOn(false);
      setMox(false);
      setError(`Microphone: ${e.message}`);
    };
    m.start(micDev || undefined)
      .catch((e: Error) => {
        // (the chosen input has gone: the default, and say so)
        if (!micDev || e.name !== 'OverconstrainedError') throw e;
        setError(MIC_GONE);
        return m.start();
      })
      .then(() => (m.sending = sending))
      .catch(fail);
  }, [micDev, hostIn]);

  const toggleMic = async () => {
    const m = tx.current?.mic;
    if (!m) return;
    P.put('micOn', !m.running);
    if (m.running) {
      m.stop();
      setMicOn(false);
      setMox(false);
      // (a program's own audio doesn't need it)
      setCatKey((k) => (k === 'mic' ? '' : k));
      setHold(false);
      return;
    }
    await openMic(true);
  };

  /** The microphone on: asked for (its button), or with the page (then not being allowed one, or having none, goes
   * without saying: the button shows it's off). */
  const openMic = async (asked: boolean): Promise<boolean> => {
    const m = tx.current?.mic;
    if (!m) return false;
    const dev = useStore.getState().devices.input;
    try {
      m.codec = codec;
      // (the server computer's device, if chosen: no capture here, nothing for the browser to allow)
      m.host = hostaudio.useHost.getState().input;
      await m.start(dev || undefined);
      setMicOn(m.running);
      if (asked) setError(null);
      Dev.relist(); // (allowed: the devices' names can be had now)
      return true;
    } catch (e) {
      // (the chosen input has gone: the default, and say so)
      if (dev && (e as Error).name === 'OverconstrainedError') {
        try {
          await m.start();
          setMicOn(true);
          setError(MIC_GONE);
          Dev.relist();
          return true;
        } catch {
          /* (reported below) */
        }
      }
      if (asked || !micDeclined(e)) setError(`Microphone: ${(e as Error).message}`);
      return false;
    }
  };

  // On with the page, once, where it can transmit (a radio that only receives needs none), unless it was turned off.
  // Then the devices' names, if the microphone didn't bring them (it's off, or the server computer's; a receive-only
  // radio's page, where this browser can choose an output): one question at most, and none after a no.
  const micTried = useRef(false);
  const rxOnly = bound !== null && status !== null && !status.canTransmit;
  useEffect(() => {
    if (!connected || micTried.current) return;
    if (can) {
      micTried.current = true;
      void (async () => {
        if (!P.get('micOn') || (await openMic(false))) void Dev.ensureNames();
      })();
    } else if (rxOnly && Dev.canPickOutput()) {
      // (a moment, for a radio just taken to say it transmits after all: the microphone's own question is enough then)
      const t = window.setTimeout(() => void Dev.ensureNames(), 1500);
      return () => window.clearTimeout(t);
    }
  }, [can, connected, rxOnly]);

  const cwSet = (c: { wpm?: number; hangMs?: number }) =>
    send({ cw: { wpm: settings?.cw?.wpm ?? 20, hangMs: settings?.cw?.hangMs ?? 400, leadMs: settings?.cw?.leadMs ?? 60, ...c } as never });
  const keyed = !!status?.keyed;
  if (atuBusy) atuTail.current = true;
  else if (!keyed || status?.ptt) atuTail.current = false;
  const tuning = keyed && atuTail.current;
  const st = status;

  if (bound === null) return null;
  // The panel's parts: placed in their own panels when docked, else one after another as they always were.
  // (the microphone's level and device: in the PTT's row; on a phone in the Keying panel, the row kept short)
  const micPart = (
    <>
      <Meter label="Mic" value={micOn ? micLevel : -120} lo={-60} hi={0} warnAt={-1} />
      <DeviceSelect kind="input" label="In" />
    </>
  );
  const pttRow = (
    <>
      <div className="txrow txptt">
        {cw && (
          <span className="cwhint" title="In CW the key sends: the paddles here, the space bar, Left/Right Ctrl if set, or text in the CW panel. PTT comes back in voice and data modes.">
            CW key
          </span>
        )}
        {cw && keyerSet.mode !== 'straight' ? (
          <div className="paddles" role="group" aria-label="Paddles">
            {(['dit', 'dah'] as const).map((p) => (
              <button
                key={p}
                className={`ptt ${paddles[p] ? 'on' : ''}`}
                disabled={!can || !!refused}
                title={refused || (p === 'dit' ? 'Dit paddle: hold (or Left Ctrl)' : 'Dah paddle: hold (or Right Ctrl)')}
                onPointerDown={(e) => {
                  (e.target as HTMLElement).setPointerCapture(e.pointerId);
                  paddle(p, true);
                }}
                onPointerUp={() => paddle(p, false)}
                onPointerCancel={() => paddle(p, false)}
                onLostPointerCapture={() => paddle(p, false)}
                onContextMenu={(e) => e.preventDefault()}
              >
                {p === 'dit' ? 'DIT' : 'DAH'}
              </button>
            ))}
          </div>
        ) : cw ? (
          <button
            className={`ptt ${cwDown ? 'on' : ''}`}
            disabled={!can || !!refused}
            title={other ? `Stop the ${other.toLowerCase()}` : refused || 'The key: hold (or hold the space bar)'}
            onPointerDown={(e) => {
              if (other) return stopOther();
              (e.target as HTMLElement).setPointerCapture(e.pointerId);
              cwKey(true);
            }}
            onPointerUp={() => cwKey(false)}
            onPointerCancel={() => cwKey(false)}
            onLostPointerCapture={() => cwKey(false)}
          >
            {tuning ? 'TUNING' : keyed ? 'ON AIR' : 'KEY'}
          </button>
        ) : (
        <button
          className={`ptt ${hold || mox || voxKeyed ? 'on' : ''} ${mox ? 'latched' : ''} ${pttWhy ? 'blocked' : ''}`}
          style={{ '--left': mox ? Math.max(0, (latchUntil - nowMs) / (1000 * lockTime(lockS, status?.timeoutS))) : 0 } as React.CSSProperties}
          aria-disabled={!!pttWhy || undefined}
          aria-pressed={lockOn ? mox : hold}
          title={
            other
              ? `Stop the ${other.toLowerCase()} (or the space bar)`
              : rehTone
              ? 'Turn the rehearsal tone off first'
              : !micOn
                ? 'Turn the microphone on first'
                : refused ||
                  (lockOn
                    ? `Tap to transmit for ${fmtLock(lockTime(lockS, status?.timeoutS))}, tap again to stop (or the space bar)`
                    : 'Hold to talk (or hold the space bar)')
          }
          onPointerDown={(e) => {
            // (tune, tones, the voice keyer or a program's over through CAT: the operator's tap ends it)
            if (other) {
              stopOther();
              return;
            }
            // (can't key: say why, rather than nothing happening)
            if (pttWhy) {
              notify(pttWhy);
              return;
            }
            if (lockOn) {
              latch(!mox);
              return;
            }
            (e.target as HTMLElement).setPointerCapture(e.pointerId);
            setHold(true);
          }}
          onPointerUp={() => setHold(false)}
          onPointerCancel={() => setHold(false)}
          onLostPointerCapture={() => setHold(false)}
        >
          {other
            ? `${tuning ? 'TUNING' : other} · STOP`
            : tuning
            ? // (the antenna tuner's carrier: by the button, a band change, or ahead of this over)
              mox
              ? `TUNING · ${fmtLock((latchUntil - nowMs) / 1000)}`
              : 'TUNING'
            : keyed
            ? mox
              ? `ON AIR · ${fmtLock((latchUntil - nowMs) / 1000)}`
              : voxKeyed && !hold
                ? 'ON AIR · VOX'
                : catKey && !hold
                  ? catKey === 'tci'
                    ? 'ON AIR · TCI'
                    : 'ON AIR · CAT'
                  : 'ON AIR'
            : lockOn
              ? 'PTT · TAP'
              : 'PTT'}
        </button>
        )}
        {!cw && (
          <>
            <button
              className={`btn lockbtn ${lockOn ? 'on' : ''}`}
              aria-pressed={lockOn}
              title="Lock: the PTT latches on a tap, for the time chosen (a tap, or the time, releases it); off: hold to talk"
              onClick={() => setLock(!lockOn)}
            >
              Lock
            </button>
            {lockOn &&
              (lockCustom ? (
                <label className="txn lockcustom" title="The lock's time, seconds (the transmitter's time-out still applies)">
                  <input
                    className="numin"
                    type="number"
                    min={5}
                    max={3600}
                    step={5}
                    value={lockS}
                    onChange={(e) => Number.isFinite(Number(e.target.value)) && setLockTime(Number(e.target.value))}
                    onBlur={() => LOCK_PRESETS.includes(lockS) && setLockCustom(false)}
                  />
                  <span className="st-l">s</span>
                </label>
              ) : (
                <select
                  className="locktime"
                  aria-label="Lock time"
                  title={status?.timeoutS && lockS > status.timeoutS ? `Capped at the transmitter's time-out, ${fmtLock(status.timeoutS)}` : 'How long a tap transmits'}
                  value={LOCK_PRESETS.includes(lockS) ? String(lockS) : 'cur'}
                  onChange={(e) => {
                    const v = e.target.value;
                    if (v === 'custom') setLockCustom(true);
                    else if (v !== 'cur') setLockTime(Number(v));
                  }}
                >
                  {LOCK_PRESETS.map((p) => (
                    <option key={p} value={p}>
                      {fmtLock(p)}
                      {status?.timeoutS && p > status.timeoutS ? ' (TOT)' : ''}
                    </option>
                  ))}
                  {!LOCK_PRESETS.includes(lockS) && <option value="cur">{fmtLock(lockS)}</option>}
                  <option value="custom">Custom…</option>
                </select>
              ))}
            <button
              className={`btn voxbtn ${vox.on ? 'on' : ''} ${voxKeyed ? 'keyed' : ''}`}
              aria-pressed={vox.on}
              title={vox.on ? `VOX armed: speech keys the transmitter (threshold ${vox.thresholdDb} dBFS, hang ${vox.hangMs} ms)${voxNote ? ` — ${voxNote}` : ''}` : 'VOX: speech keys the transmitter (off each time the page opens, its settings kept)'}
              onClick={() => setVox({ on: !vox.on })}
            >
              VOX
            </button>
            {docked && (
              <>
                <button className={`btn voxset ${voxUp ? 'on' : ''}`} aria-pressed={voxUp} title="VOX settings: threshold, hang, lead, anti-VOX" onClick={() => setVoxOpen(!voxUp)}>
                  VOX…
                </button>
                <button className={`btn ${vkUp ? 'on' : ''}`} aria-pressed={vkUp} title="Voice keyer: record or import messages, send them (once or repeating)" onClick={() => setVkOpen(!vkUp)}>
                  Voice…
                </button>
              </>
            )}
            <VoiceKeyer
              mic={() => tx.current?.mic}
              micOn={micOn}
              can={can && !refused && !tune && !tones && !rehearse}
              open={vkOpen}
              panelEl={vkPanel}
              onKey={setVkKeyed}
              ctl={vkCtl}
            />
          </>
        )}
        <button className={`btn micbtn ${micOn ? 'on' : ''}`} aria-pressed={micOn} onClick={() => void toggleMic()} title="Microphone (the browser's echo cancellation, noise suppression and AGC are off). It comes on with the page unless you turn it off here">
          Mic {micOn ? 'on' : 'off'}
        </button>
        {docked && micPart}
      </div>
    </>
  );
  const tuneButtons = (
    <>
      <Toggle on={tune} label="Tune" title="A carrier, at the tune level (Drive panel)" blocked={startBlock('tune')} onChange={(v) => setTune(v && !startBlock('tune'))} />
      {atuKind !== 'none' && (
        <AtuButton
          busy={atuBusy}
          st={st}
          title={atu.title(atuKind, atuMaxSwr, atuAmp)}
          onChange={(v) => {
            if (v && (!can || refused || keyed || tune || tones)) return;
            tx.current?.sock.send({ case: 'atuTune', value: { on: v } } as never);
          }}
        />
      )}
    </>
  );
  const keyPart = (
    <>
      {tuneButtons}
      <Toggle
        on={tones || rehTone}
        label={test?.f2Hz ? 'Two-tone' : 'Tone'}
        title="Transmit the test signal (set in the Drive panel): no microphone needed"
        blocked={rehearse && !keying ? undefined : startBlock('tones')}
        onChange={(v) => {
          if (rehearse && !keying) {
            sendTest({ on: v });
            setRehTone(v);
          } else setTonesOn(v && !startBlock('tones'));
        }}
      />
      {/* (last: in the Keying panel a line of its own, under the buttons) */}
      {atuKind !== 'none' && st?.atu && <span className={`txatu ${atuBusy ? '' : 'dim'}`} role="status">ATU: {st.atu}</span>}
    </>
  );
  const splitButton = (
    <Toggle
      on={split}
      label="Split"
      title="Listen on A, transmit on B: B is made the set offset up if there isn't one (drag it on the spectrum to your slot)"
      onChange={(v) => !keyed && setSplitOn(v)}
    />
  );
  const freqPart = (
    <>
      {splitButton}
      {split ? (
        <>
          <span className="st-v txfreq" title="The transmit frequency">
            TX {txId !== null ? `${V.letter(rxIds, txId)} ` : ''}
            {txFreq !== undefined ? fmtKhz(txFreq) : '---'}
          </span>
          <button
            className="btn"
            disabled={keyed}
            title="The transmit VFO to the receive frequency (split stays on: tune B away again when ready)"
            onClick={() => {
              const a = selectedRx !== null ? receivers[selectedRx]?.params?.freqMhz : undefined;
              if (a !== undefined && txId !== null && txId !== selectedRx)
                useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: txId, params: { freqMhz: a } } } as never);
            }}
          >
            TX = RX
          </button>
        </>
      ) : (
        <label className="txn" title="Split's offset, kHz (negative: down)">
          <span className="st-l">Up</span>
          <input
            className="numin"
            type="number"
            step={0.5}
            min={-500}
            max={500}
            value={splitUp}
            onChange={(e) => {
              const v = Number(e.target.value);
              if (!Number.isFinite(v)) return;
              setSplitUp(v);
            }}
          />
        </label>
      )}
      <OffsetControl
        label="XIT"
        on={xit.on}
        hz={xit.hz}
        disabled={keyed}
        title="Transmit incremental tuning: transmit off the dial (the receiver stays where it is)"
        onChange={setXit}
      />
      {((xit.on && xit.hz !== 0) || rptHz !== 0) && !split && txFreq !== undefined && (
        <span className="st-v txfreq" title="The transmit frequency: the dial plus XIT and the repeater shift">
          TX {fmtKhz(txFreq)}
        </span>
      )}
      {fm && !split && (
        <>
          <span className="txsep" />
          <span className="seg" role="radiogroup" aria-label="Repeater shift">
            {([
              [0, 'Simplex', 'Transmit on the dial'],
              [-1, '−', 'Transmit the offset below the dial (the repeater’s input)'],
              [1, '+', 'Transmit the offset above the dial'],
            ] as [R.Dir, string, string][]).map(([d, n, t]) => (
              <button
                key={d}
                role="radio"
                aria-checked={shift.dir === d}
                className={shift.dir === d ? 'on' : ''}
                disabled={keyed}
                title={t}
                onClick={() => setShift({ ...shift, dir: d })}
              >
                {n}
              </button>
            ))}
          </span>
          <label className="txn" title="The repeater offset on this band, kHz">
            <input
              className="numin"
              type="number"
              step={5}
              min={0}
              max={10000}
              value={R.offsetKhz(shift, dialHz)}
              disabled={keyed}
              aria-label="Repeater offset, kHz"
              onChange={(e) => {
                const v = Number(e.target.value);
                if (Number.isFinite(v)) setShift(R.setKhz(shift, dialHz, v));
              }}
            />
            <span className="st-l">kHz</span>
          </label>
          <button
            className="btn"
            disabled={keyed || shift.dir === 0 || txId === null}
            title="Reverse: listen on the repeater's input (transmit on its output); again to go back"
            onClick={() => {
              if (txId === null) return;
              const r = R.reverse(shift, tunectl.dialOf(txId));
              if (!tunectl.free(txId)) return;
              tunectl.tuneTo(txId, r.hz);
              setShift(r.shift);
            }}
          >
            Rev
          </button>
          <label className="txn" title="CTCSS: the sub-audible tone sent under the audio, which opens a repeater that needs one">
            <span className="st-l">Tone</span>
            <select
              value={audio?.fmCtcssHz ?? 0}
              aria-label="CTCSS tone sent"
              onChange={(e) => send({ audio: { eq: [], fmCtcssHz: Number(e.target.value) } as never })}
            >
              <option value={0}>Off</option>
              {R.CTCSS_TONES.map((t) => (
                <option key={t} value={t}>
                  {t.toFixed(1)}
                </option>
              ))}
            </select>
          </label>
        </>
      )}
    </>
  );
  // Drive and level: as now, and set (kept for this band too while they are per band).
  const driveNow: DB.Drive = { drive4: settings?.drive4 ?? 15, driveDb: settings?.driveDb ?? 0 };
  const bandNow = txFreq === undefined ? null : DB.bandKey(Number(txFreq) / 1000, xvtr);
  const perBand = bandsNow().perBand;
  const setDrive = (p: Partial<DB.Drive>) => {
    send(p);
    const d = bandsNow();
    if (bandNow && d.perBand) putBands(DB.remember(d, bandNow, { ...driveNow, ...p }));
  };
  ctlLive.current = {
    setDrive,
    driveFor: (hz) => {
      const band = DB.bandKey(hz, xvtr);
      return band === bandNow ? null : (DB.recall(bandsNow(), band) ?? null);
    },
    paddle: ctlPaddle,
    lights: () => {
      const a = status?.amp?.state;
      return {
        vox: vox.on,
        cw: cw && (cwDown || !!status?.keyed),
        tuning: tune || atuBusy,
        amp: a === AmpState.AMP_OPERATE || a === AmpState.AMP_TRANSMITTING,
        fault: (status?.faults.length ?? 0) > 0 || !!status?.amp?.fault,
      };
    },
  };
  // The TX profile (presets and saved ones), and the drive (its level and the PA): panels of their own when docked.
  const putOn = (n: TP.Named) => {
    send(TP.recall(n));
    setProfile(TxProfile.PROFILE_CUSTOM);
    setNamed(n.name);
  };
  // The common bandwidths: the passband (FM: and its deviation) set without leaving the profile.
  const bws = BW.presets(mode);
  const bwNow = BW.current(mode, settings?.lowHz ?? 0, settings?.highHz ?? 0, audio?.fmDeviationHz ?? 0);
  const setBw = (b: BW.Bw) => {
    const amfm = mode === TxModeKind.TX_AM || mode === TxModeKind.TX_FM;
    send({ ...(amfm ? {} : { lowHz: b.lo }), highHz: b.hi, ...(b.dev ? { audio: { eq: [], fmDeviationHz: b.dev } as never } : {}) });
  };
  const profilePart = (
    <>
      <div className="seg" role="group" aria-label="TX profile">
        {PROFILES.map(([p, name, title]) => {
          const no = profileWhyNot(p, rx?.params?.mode, rx?.params?.highHz);
          return (
            <button
              key={p}
              className={profile === p ? 'on' : ''}
              title={no ? `${title}. Not in this mode: ${no}` : title}
              disabled={no !== null}
              onClick={() => chooseProfile(p)}
            >
              {name}
            </button>
          );
        })}
        <button className={profile === TxProfile.PROFILE_CUSTOM && named === null ? 'on' : ''} disabled title="Your own settings (any change below)">
          Custom
        </button>
      </div>
      {bws.length > 0 && (
        <div className="seg txbw" role="group" aria-label="TX bandwidth">
          {bws.map((b) => (
            <button
              key={b.label}
              className={bwNow === b ? 'on' : ''}
              title={`${b.title}. The profile stays as it is; its button again gives its own passband.`}
              onClick={() => setBw(b)}
            >
              {b.label}
            </button>
          ))}
        </div>
      )}
      {profiles.list.length > 0 && (
        <select
          className={named !== null ? 'on' : ''}
          value={named ?? ''}
          aria-label="Saved TX profile"
          title="Your saved profiles (Audio… to save, export and import them)"
          onChange={(e) => {
            const n = TP.find(profiles, e.target.value);
            if (n) putOn(n);
          }}
        >
          <option value="" disabled>
            Saved…
          </option>
          {profiles.list.map((p) => (
            <option key={p.name} value={p.name}>
              {p.name}
              {TP.familiesOf(profiles, p.name)
                .map((f) => ` · ${f.toUpperCase()}`)
                .join('')}
            </option>
          ))}
        </select>
      )}
    </>
  );
  const driveNum = <Num label="Drive" value={settings?.drive4 ?? 15} min={0} max={15} step={1} unit="" onChange={(v) => setDrive({ drive4: v })} />;
  const drivePart = (
    <>
      {driveNum}
      <Num label="Level" value={settings?.driveDb ?? 0} min={-40} max={0} step={0.5} unit="dB" onChange={(v) => setDrive({ driveDb: v })} />
      {psOn && psCorrect && (
        <span
          className={`ps-adj ${ps?.updates ? 'on' : ''}`}
          title={
            ps?.updates
              ? `PureSignal is on: it straightens the amplifier, and scales the level by ${fmtDb(ps.levelAdjustDb)} so the corrected peak is the amplifier's full output (the most it gives clean, and never more than without it). Drive and Level still set what's sent; CW is sent as keyed`
              : 'PureSignal is on: it learns the amplifier while you transmit (voice, AM or a two-tone) and corrects from then on'
          }
        >
          PS {ps?.updates ? fmtDb(ps.levelAdjustDb) : 'learning'}
        </span>
      )}
      <button
        className={`btn drive-scope ${perBand ? 'on' : ''}`}
        aria-pressed={perBand}
        title={
          perBand
            ? `Drive and level are remembered for each band (now ${bandNow ?? 'no band'}): a band takes its own when you change to it. Click: the same for all bands`
            : 'Drive and level are the same on every band. Click: remember them for each band'
        }
        onClick={() => {
          if (!bandNow) return;
          putBands(DB.setPerBand(bandsNow(), !perBand, bandNow, driveNow));
          lastBand.current = bandNow;
        }}
      >
        {perBand ? 'Per band' : 'All bands'}
      </button>
      <Toggle on={settings?.pa ?? true} label="PA" title="The HL2's power amplifier" onChange={(v) => send({ pa: v })} />
      <Toggle
        on={psOn && psCorrect}
        label="PureSignal"
        title="PureSignal: learn the amplifier from what it sends and correct it as you transmit, for a clean signal at full power (kept for each band and drive)"
        onChange={(v) => {
          setPsOn(v);
          if (v) setPsCorrect(true);
        }}
      />
    </>
  );
  // The test signal (the Tone / Two-tone button's) and the Tune button's level.
  const testPart = (
    <>
      <span className="st-l txtest-l">Test signal</span>
      <Toggle on={!!test?.f2Hz} label="Two tones" title={`A second tone ${TONE_SPACING_HZ} Hz above the first: an ACOM amplifier keys but gives no output for tones 200 Hz or more apart (the second tone also waits half a second, so it counts the first)`} onChange={(v) => sendTest({ f2Hz: v ? (test?.f1Hz ?? 1000) + TONE_SPACING_HZ : 0 })} />
      <Num label="F1" value={test?.f1Hz ?? 1000} min={100} max={3000} step={10} unit="Hz" onChange={(v) => sendTest({ f1Hz: v })} />
      {!!test?.f2Hz && <Num label="F2" value={test.f2Hz} min={100} max={3000} step={10} unit="Hz" onChange={(v) => sendTest({ f2Hz: v })} />}
      <Num label="Peak" value={test?.levelDbfs ?? -6} min={-40} max={0} step={0.5} unit="dB" onChange={(v) => sendTest({ levelDbfs: v })} />
      <Toggle on={test?.processed ?? false} label="Processed" title="Through the audio chain (EQ, compressor, clipper…) instead of straight to the modulator" onChange={(v) => sendTest({ processed: v })} />
      <Num label="Tune level" value={settings?.tuneDb ?? -12} min={-30} max={0} step={0.5} unit="dB" title="The Tune button's carrier (and the antenna tuner's), from the drive's level" onChange={(v) => send({ tuneDb: v })} />
    </>
  );
  const optsPart = (
    <>
      <Toggle on={settings?.rxMute ?? true} label="Mute RX" title="Receivers silent while transmitting (never in loopback)" onChange={(v) => send({ rxMute: v })} />
      <Toggle on={settings?.loopback ?? false} label="Loopback" title="No RF: the receivers hear the transmitter's samples" onChange={(v) => send({ loopback: v })} />
      <Toggle
        on={settings?.pttOut ?? true}
        label="PTT out"
        title="The radio's PTT output (an external amplifier's key) follows transmit. Off: held off, for running barefoot with an amplifier connected"
        onChange={(v) => send({ pttOut: v })}
      />
      <button className={`btn ${up ? 'on' : ''}`} aria-expanded={up} onClick={() => setOpen(!up)}>
        Audio…
      </button>
      <Toggle on={psUp} label="PureSignal…" title="What leaves the radio: its spectrum and two-tone IMD, measured during transmit" onChange={setPsOpen} />
      <button className={`btn ${sweeping ? 'on' : ''}`} onClick={() => swr.useSwr.setState({ open: true })} title="Measure the antenna's SWR across whole bands, at about 50 mW, and chart it">
        VSWR sweep…
      </button>
      <Toggle
        on={monOn}
        label="Monitor"
        title="Hear and see the processed transmit audio (what the modulator gets, before PureSignal)"
        onChange={(v) => {
          if (v) void tx.current?.mon.start();
          monByRehearse.current = false;
          setMonOn(v);
          if (!v) setRehearse(false);
        }}
      />
      <Toggle
        on={rehearse}
        label="Rehearse"
        title="Run the microphone (or the test tone) through the transmit chain without keying the radio, to set the EQ and compressor off air"
        onChange={setRehearseOn}
      />
      <select
        value={codec}
        aria-label="Mic codec"
        onChange={(e) => {
          const c = e.target.value as MicCodec;
          setCodec(c);
          tx.current?.mic.setCodec(c);
        }}
      >
        <option value="opus">Opus 128k</option>
        <option value="pcm">PCM 48k</option>
      </select>
    </>
  );
  const voxSec = (
    <>
      {voxOpen && !cw && (
        <VoxPanel s={vox} set={setVox} vox={voxRef.current} level={() => (tx.current?.mic.running ? tx.current.mic.voxDb : -120)} note={voxNote} through={voxThrough(gateOn, nrOn)} />
      )}
    </>
  );

  const metersSec = (
    <>
      <TxMeters
        st={st ?? undefined}
        keyed={keyed}
        gate={
          !gateOn
            ? null
            : st && (keyed || st.rehearse)
              ? { level: st.gateDbfs, db: st.gateDb, open: st.gateOpen, threshold: gateThr }
              : gateLocal && { level: gateLocal.level, db: null, open: gateLocal.open, threshold: gateThr }
        }
      />
    </>
  );
  const ampAct = (action: AmpAction, arg = 0) => {
    setAmpErr(null);
    ampReq.current = tx.current?.sock.send({ case: 'ampCommand', value: { action, arg } } as never) ?? 0;
  };
  {
    const busy = (why: string | undefined) => (why ? (notify(why), true) : false);
    const amp = st?.amp;
    fnLive.current = {
      'xit.toggle': { on: () => xit.on, setOn: (v) => setXit(v, xit.hz) },
      'tx.splitup': { get: () => splitUp, set: (v) => setSplitUp(v) },
      'tx.atu': {
        run: () => {
          if (atuKind === 'none') return notify('No antenna tuner chosen for this radio (TX options)');
          if (!can || refused || keyed || tune || tones) return notify(refused || 'The tuner tunes from receive: not while transmitting');
          tx.current?.sock.send({ case: 'atuTune', value: { on: true } } as never);
        },
      },
      'tx.tone': { on: () => tones, setOn: (v) => (v ? !busy(startBlock('tones')) && setTonesOn(true) : setTonesOn(false)) },
      'tx.vox': { on: () => vox.on, setOn: (v) => setVox({ on: v }) },
      'tx.voxthr': { get: () => vox.thresholdDb, set: (v) => setVox({ thresholdDb: v }) },
      'tx.mic': { on: () => micOn, setOn: (v) => void (v !== micOn && toggleMic()) },
      'tx.lock': { on: () => lockOn, setOn: (v) => setLock(v) },
      'tx.tunelevel': { get: () => settings?.tuneDb ?? -12, set: (v) => send({ tuneDb: v }) },
      'tx.micgain': { get: () => audio?.micGainDb ?? 0, set: (v) => sendAudio({ micGainDb: v }) },
      'tx.comp': { on: () => audio?.compressorOn ?? false, setOn: (v) => sendAudio({ compressorOn: v }) },
      'tx.compthr': { get: () => audio?.compressorThresholdDbfs ?? -20, set: (v) => sendAudio({ compressorThresholdDbfs: v }) },
      'tx.monitor': { on: () => monOn, setOn: (v) => { monByRehearse.current = false; setMonOn(v); } },
      'tx.monlevel': { get: () => monDb, set: (v) => setMonDb(v) },
      'tx.sidetone': { get: () => sidetoneDb, set: (v) => setSidetoneDb(v) },
      'tx.ps': {
        on: () => psOn && psCorrect,
        setOn: (v) => {
          setPsOn(v);
          if (v) setPsCorrect(true);
        },
      },
      'tx.rehearse': { on: () => rehearse, setOn: (v) => (v && !micOn ? notify('Turn the mic on first to rehearse') : setRehearseOn(v)) },
      'amp.operate': {
        on: () => amp?.state === AmpState.AMP_OPERATE || amp?.state === AmpState.AMP_TRANSMITTING,
        setOn: (v) => (amp ? ampAct(v ? AmpAction.AMP_OPERATE_CMD : AmpAction.AMP_STANDBY_CMD) : notify('No amplifier connected')),
      },
      'amp.antenna': { run: () => (amp ? ampAct(AmpAction.AMP_ANTENNA, 0) : notify('No amplifier connected')) },
    };
  }
  const ampSec = st?.amp && <AmpPanel a={st.amp} keyed={keyed} radioW={st.fwdW} maxDriveW={st.maxPowerW || 5} act={ampAct} err={ampErr} />;
  const psSec = (
    <>
      {psOpen && (
        <PureSignalPanel
          ps={ps}
          on={psOn}
          setOn={setPsOn}
          correct={psCorrect}
          setCorrect={(v) => {
            setPsCorrect(v);
            if (v) setPsOn(true);
          }}
          onReset={psReset}
          auto={psAuto}
          setAuto={(v) => {
            setPsAuto(v);
          }}
          tones={
            settings?.test?.f2Hz && (settings.mode === TxModeKind.TX_USB || settings.mode === TxModeKind.TX_DIGU)
              ? [settings.test.f1Hz, settings.test.f2Hz]
              : settings?.test?.f2Hz && (settings.mode === TxModeKind.TX_LSB || settings.mode === TxModeKind.TX_DIGL)
                ? [-settings.test.f1Hz, -settings.test.f2Hz]
                : null
          }
        />
      )}
    </>
  );
  const monSec = (
    <>
      {monOn && tx.current && (
        <div className="txrow monrow">
          <MonitorScope
            mon={tx.current.mon}
            lo={settings?.mode === TxModeKind.TX_AM || settings?.mode === TxModeKind.TX_FM ? 0 : settings?.lowHz ?? 0}
            hi={settings?.highHz ?? 3000}
          />
          <div className="moncol">
            <Num
              label="Monitor"
              value={monDb}
              min={-60}
              max={0}
              step={1}
              unit="dB"
              onChange={(v) => {
                setMonDb(v);
              }}
            />
            {rehearse && (
              <span className="st-v">
                {rehTone ? 'Rehearsing the test tone: not on air' : micOn ? 'Rehearsing: not on air' : 'Rehearsing: turn the mic on (or the tone)'}
              </span>
            )}
            {!rehearse && !keyed && <span className="st-v">Heard while transmitting, or rehearse</span>}
          </div>
        </div>
      )}
    </>
  );
  const cwRow = (
    <>
      {cw && (
        <div className="txrow">
          <input
            className="cwtext"
            value={cwText}
            placeholder="Type, Enter sends (prosigns: <AR> <SK> <BT>)"
            aria-label="CW text"
            disabled={!can || !!refused}
            onChange={(e) => setCwText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                cwSend(cwText + ' ');
                setCwText('');
              } else if (e.key === 'Escape') {
                cwStop();
                setCwText('');
              }
            }}
          />
          <button className="btn" disabled={!cwText} onClick={() => { cwSend(cwText + ' '); setCwText(''); }}>
            Send
          </button>
          <button className="btn" onClick={cwStop} title="Stop sending (Esc)">
            Stop
          </button>
          {!!status?.cwPending && <span className="st-v">{status.cwPending} to send</span>}
          <Num label="Speed" value={settings?.cw?.wpm ?? 20} min={5} max={50} step={1} unit="wpm" onChange={(v) => cwSet({ wpm: v })} />
          <select
            value={keyerSet.mode}
            aria-label="Keyer mode"
            title="Paddles: iambic A (a squeeze ends when let go), iambic B (one more element after it), or a straight key (either paddle keys)"
            onChange={(e) => setKeyer({ mode: e.target.value as KeyerSettings['mode'] })}
          >
            <option value="iambicB">Iambic B</option>
            <option value="iambicA">Iambic A</option>
            <option value="straight">Straight key</option>
          </select>
          {keyerSet.mode !== 'straight' && (
            <>
              <Num label="Weight" value={keyerSet.weight} min={25} max={75} step={1} unit="" title="Mark against space: 50 is standard; higher, heavier" onChange={(v) => setKeyer({ weight: v })} />
              <Toggle on={keyerSet.autoSpace} label="Auto space" title="A pause longer than a dit after an element becomes a full letter space" onChange={(v) => setKeyer({ autoSpace: v })} />
            </>
          )}
          <Toggle on={keyerSet.reverse} label="Reverse" title="Swap the paddles: dah on the left (Left Ctrl and the left pad)" onChange={(v) => setKeyer({ reverse: v })} />
          {keyerSet.mode !== 'straight' && (
            <Toggle
              on={keyerSet.ctrlPaddles}
              label="Ctrl paddles"
              title="Left and Right Ctrl as the paddles (what USB paddle adapters send). Off: the Ctrl keys stay the browser's"
              onChange={(v) => setKeyer({ ctrlPaddles: v })}
            />
          )}
          <Num label="Break-in" value={settings?.cw?.hangMs ?? 400} min={0} max={2000} step={50} unit="ms" onChange={(v) => cwSet({ hangMs: v })} />
          <Toggle
            on={sidetoneOn}
            label="Sidetone"
            title="Hear the CW you send (from here, the text sender, the radio's key jack and a controller's paddle). Off: silent"
            onChange={(v) => setSidetoneOn(v)}
          />
          {sidetoneOn && (
            <Num
              label="Level"
              value={sidetoneDb}
              min={-60}
              max={0}
              step={1}
              unit="dB"
              onChange={(v) => {
                setSidetoneDb(v);
              }}
            />
          )}
        </div>
      )}
    </>
  );
  const cwMem = (
    <>
      {cw && <CwMemories active={cw} can={can && !refused} onSend={cwSend} onStop={cwStop} />}
    </>
  );
  const stateRow = (
    <>
      <div className="txrow">
        <span className={`txstate ${keyed ? 'on' : ''}`}>{!connected ? 'TX offline' : !status?.canTransmit ? 'Receive only' : keyed ? (tune ? 'Tune' : catKey === 'tci' ? 'Transmitting (TCI)' : catKey ? 'Transmitting (CAT)' : status?.ext ? `Transmitting (${status.ext}, HPSDR)` : 'Transmitting') : RADIO_STATE[st?.radioState ?? ''] ?? 'Idle'}</span>
        <Meter
          label="Lev"
          value={st?.levellerDb ?? 0}
          lo={-10}
          hi={20}
          unit="dB"
          title="Leveller: the gain it gives the voice, over 0 raising quiet speech, under 0 turning loud speech down (0: off, or at its target)"
        />
        <Meter label="Clip" value={st?.clipDb ?? 0} lo={0} hi={15} warnAt={12} title="Clipper: how far the voice's peaks went over the clip level and were cut (0: no clipping; orange from 12 dB)" />
        <Meter label="Out" value={st?.outDbfs ?? -120} lo={-40} hi={0} unit="dBFS" title="Output: the peak of what goes to the radio, dB from full scale (0: the radio's full power at the drive set)" />
        <span className="txsep" />
        <div className="st" title="Reflected power">
          <span className="st-l">Ref</span>
          <span className="st-v">{(st?.revW ?? 0).toFixed(2)} W</span>
        </div>
        <div className={`st ${(st?.tempC ?? 0) >= 45 ? 'warn' : ''}`}>
          <span className="st-l">PA</span>
          <span className="st-v">{st && st.tempC > 0 ? `${st.tempC.toFixed(1)} °C · ${st.currentA.toFixed(2)} A` : '---'}</span>
        </div>
        {(() => {
          // (the filter board's low-pass the radio switches in at key-on: the server's, by the transmit frequency)
          const lpf = status?.canTransmit ? oc.txLpf(filterBoard, st?.filterOc ?? 0) : null;
          if (lpf === null) return null;
          return (
            <div
              className="st"
              title={lpf ? `Low-pass filter used on transmit: ${lpf} m (the filter board's, by the transmit frequency)` : 'No low-pass filter on the filter board covers the transmit frequency: transmit refused'}
            >
              <span className="st-l">LPF</span>
              <span className={`st-v ${lpf ? '' : 'dim'}`}>{lpf || '—'}</span>
            </div>
          );
        })()}
        {keyed && (
          <div className="st" title="Time on air, and the countdown to the transmit time-out (orange from 20 s, red from 10 s)">
            <span className="st-l">Time</span>
            <span className="st-v">{fmtMS(st!.keyedS)}</span>
            {st!.timeoutS > 0 && (() => {
              const left = Math.max(0, st!.timeoutS - st!.keyedS);
              return <span className={`tx-cd ${countdownClass(left)}`}>{fmtMS(Math.ceil(left))} left</span>;
            })()}
          </div>
        )}
        {!!st && st.backoffDb > 0 && <span className="txwarn">Power backed off {st.backoffDb.toFixed(1)} dB</span>}
        {st?.warning && <span className="txwarn">{st.warning}</span>}
        {st?.reason && !keyed && !refusedAll && <span className="txreason">{st.reason}</span>}
        {refusedAll && <span className="txreason">{swrTrip ? `${refusedAll.replace(/: acknowledge to transmit again$/, '')}: automatic transmitting (decoders, programs) held` : refusedAll}</span>}
        {tripHeld && !keyed && (
          <button className="btn" title="Let the decoders and programs transmit again (PTT, Tune, ATU and the key are never held by an SWR trip)" onClick={() => tx.current?.sock.send({ case: 'txClear', value: {} } as never)}>
            Acknowledge
          </button>
        )}
        {!!st && st.faults.length > 0 && (
          <button className="btn" title={`Radio faults: ${st.faults.join(', ')}`} onClick={() => tx.current?.sock.send({ case: 'txClear', value: {} } as never)}>
            Clear faults
          </button>
        )}
        {error && <span className="txwarn">{error}</span>}
      </div>
      {status?.canTransmit && <TxTrend st={st} keyed={keyed} />}
    </>
  );
  // (a voice stage's cut for its card's meter: null unless the chain is running with it in)
  const chainRuns = !!st && (keyed || st.rehearse) && !flat(fam);
  const stageDb = (on: boolean | undefined, db: number | undefined) => (chainRuns && on ? (db ?? 0) : null);
  const chainAny = !!st && (keyed || st.rehearse);
  /** A stage's level for its threshold's meter. */
  const stageLevel = (on: boolean | undefined, db: number | undefined) => () => (chainRuns && on ? (db ?? -120) : -120);
  const stageIdle = (on: boolean | undefined, front = false) => (!on ? 'Off' : fam === 'rade' && !front ? 'Bypassed in RADE (its encoder takes the mic)' : fam === 'data' ? 'Bypassed in data modes' : 'Transmit or rehearse to see it work');
  // (the bass meter's top: the most it lifts, on the quietest lows, where its compressor makes up 12 dB)
  const bassTop = Math.max(6, Math.ceil((20 * Math.log10(1 + 4 * (10 ** ((audio?.bassDb ?? 6) / 20) - 1))) / 3) * 3);
  // (AM's depth with the audio at full: the audio's share against the carrier's)
  const amC = Math.max(0.25, Math.min(0.5, audio?.amCarrier ?? 0.5));
  const amMost = (100 * (1 - amC)) / amC;
  const audioSec = (
    <>
      {open && audio && (
        <div className="txaudio">
          <fieldset className="txprof">
            <legend>Saved profiles</legend>
            <div className="txprof-list" role="group" aria-label="Saved profiles">
              {profiles.list.map((p) => {
                const fams = TP.familiesOf(profiles, p.name).map((f) => f.toUpperCase());
                return (
                  <button
                    key={p.name}
                    className={`btn ${named === p.name ? 'on' : ''}`}
                    aria-pressed={named === p.name}
                    title={`${named === p.name ? 'In use' : 'Use this profile'}${fams.length ? ` (put on by itself for ${fams.join(', ')})` : ''}`}
                    onClick={() => putOn(p)}
                  >
                    {p.name}
                    {fams.map((f) => (
                      <span key={f} className="txprof-fam">
                        {f}
                      </span>
                    ))}
                  </button>
                );
              })}
              {!profiles.list.length && <span className="txa-hint">None yet: name the settings below and Save keeps them all</span>}
            </div>
            <span className="txprof-ctl">
            <input
              className="numin txprof-name"
              value={profName}
              placeholder={named ?? 'New profile’s name'}
              maxLength={40}
              aria-label="Profile name"
              onChange={(e) => setProfName(e.target.value)}
            />
            <button
              className="btn"
              disabled={!TP.cleanName(profName || named || '') || !settings?.audio}
              title="Save these settings under the name (the same name: replaced)"
              onClick={() => {
                const n = TP.capture(profName || named || '', settings);
                if (!n) return;
                setProfiles(TP.put(profiles, n));
                setNamed(n.name);
                setProfName('');
                notify(`Saved TX profile “${n.name}”`);
              }}
            >
              Save
            </button>
            <button
              className="btn"
              disabled={named === null}
              title={named ? `Delete “${named}”` : 'Choose a saved profile first'}
              onClick={() => {
                if (named === null) return;
                setProfiles(TP.remove(profiles, named));
                notify(`Deleted TX profile “${named}”`);
                setNamed(null);
              }}
            >
              Delete
            </button>
            {fam !== 'cw' && (
              <Toggle
                on={named !== null && profiles.byFamily[fam] === named}
                label={`For ${fam.toUpperCase()}`}
                title={named ? `Put “${named}” on whenever the transmitter goes to ${fam.toUpperCase()}` : 'Choose a saved profile first'}
                onChange={(v) => named !== null && setProfiles(TP.setDefault(profiles, fam, v ? named : null))}
              />
            )}
            <button
              className="btn"
              disabled={!profiles.list.length}
              title="Download every saved profile as a file"
              onClick={() => {
                const url = URL.createObjectURL(new Blob([TP.exportText(profiles)], { type: 'application/json' }));
                const a = document.createElement('a');
                a.href = url;
                a.download = 'hl2trx-tx-profiles.json';
                a.click();
                setTimeout(() => URL.revokeObjectURL(url), 1000);
              }}
            >
              Export
            </button>
            <label className="btn" title="Add the profiles from a file (the same names are replaced)">
              Import
              <input
                type="file"
                accept=".json,application/json"
                hidden
                onChange={async (e) => {
                  const f = e.target.files?.[0];
                  e.target.value = '';
                  if (!f) return;
                  try {
                    const r = TP.importText(profiles, await f.text());
                    setProfiles(r.profiles);
                    notify(`Imported ${r.added.length} TX profile${r.added.length === 1 ? '' : 's'}${r.skipped ? ` (${r.skipped} unreadable, skipped)` : ''}`);
                  } catch (err) {
                    notify(`Couldn’t import: ${(err as Error).message}`);
                  }
                }}
              />
            </label>
            </span>
          </fieldset>
          <ChainStrip
            st={st ?? undefined}
            audio={audio}
            running={!!st && (keyed || st.rehearse)}
            data={flat(fam)}
            rade={fam === 'rade'}
            send={sendAudio}
            pick={(id, from) => {
              const el = from.ownerDocument.querySelector<HTMLElement>(`.txaudio [data-stage="${id === 'out' || id === 'alc' ? 'scope' : id}"]`);
              if (!el) return;
              el.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
              el.classList.remove('flash');
              void el.offsetWidth;
              el.classList.add('flash');
            }}
            rehearse={{ on: rehearse, set: setRehearseOn, blocked: !micOn && !rehearse ? 'Turn the mic on first (or rehearse the test tone: Test signal, in the Drive panel)' : undefined }}
          />
          <div className="txa-wide">
          <fieldset data-stage="pass" className="txpass">
            <legend>Passband</legend>
            <Passband
              mode={(['usb', 'lsb', 'digu', 'digl', 'am', 'fm'] as string[])[settings?.mode ?? TxModeKind.TX_USB] ?? 'usb'}
              lo={settings?.lowHz ?? 50}
              hi={settings?.highHz ?? 3000}
              pre={{ hp: audio.prefilterHpHz ?? 0, hpo: audio.prefilterHpOrder ?? 4, lp: audio.prefilterLpHz ?? 0, lpo: audio.prefilterLpOrder ?? 4 }}
              sources={txSources}
              onPass={(lowHz, highHz) => {
                // (the passband, as the panel's bandwidths: the profile stays; its button again for its own)
                send({ lowHz, highHz });
              }}
              onPre={(p) => sendAudio({ prefilterHpHz: p.hp, prefilterHpOrder: p.hpo, prefilterLpHz: p.lp, prefilterLpOrder: p.lpo })}
            />
          </fieldset>
          <fieldset data-stage="eq" className="txeq">
            <legend>Equaliser</legend>
            <EqEditor
              on={audio.eqOn ?? false}
              graphic={audio.eqGraphic ?? false}
              bands={fromWire(audio.eq)}
              maxHz={fam === 'rade' ? 8000 : maxHzFor(settings?.highHz ?? 3000)}
              passband={fam === 'rade' ? [50, 8000] : [settings?.lowHz ?? 50, settings?.highHz ?? 3000]}
              sources={txSources}
              onChange={(c) => sendAudio({ eqOn: c.on, eqGraphic: c.graphic, eq: c.bands ? (toWire(c.bands) as TxAudio['eq']) : [] })}
            />
            {/* (the microphone's correction isn't the profile's: setting it leaves the profile as it is) */}
            <VoiceMatch
              vm={st?.voiceMatch}
              eq={audio.voiceEqOn ? audio.voiceEq : []}
              hearing={!!st && (keyed || st.rehearse)}
              blocked={!connected ? 'Transmit is offline: the transmit connection is down' : fam === 'data' || cw ? 'Voice modes only: switch to SSB, AM or FM' : fam === 'rade' ? 'Measure it in SSB (in RADE its encoder takes the mic): the correction applies in RADE too' : undefined}
              onStart={() => tx.current?.sock.send({ case: 'txVoiceMatch', value: { start: true } } as never)}
              onCancel={() => tx.current?.sock.send({ case: 'txVoiceMatch', value: { start: false } } as never)}
              onApply={(g) => send({ audio: { eq: [], voiceEqOn: true, voiceEq: g } as never })}
              onClear={() => send({ audio: { eq: [], voiceEqOn: false } as never })}
            />
          </fieldset>
          <fieldset data-stage="scope" className="txa-scope">
            <legend>Output</legend>
            <TxScope
              readIn={(out) => (tx.current?.mic.running ? (tx.current.mic.spectrum.db(out), true) : false)}
              readOut={(out) => (tx.current && performance.now() - tx.current.mon.lastAudio < 400 ? (tx.current.mon.audioSpectrum.db(out), true) : false)}
              readSent={(out) => (tx.current && performance.now() - tx.current.mon.lastSent < 400 ? (tx.current.mon.sentSpectrum.db(out), true) : false)}
              lo={fam === 'am' || fm ? 0 : settings?.lowHz ?? 50}
              hi={settings?.highHz ?? 3000}
              maxHz={maxHzFor(settings?.highHz ?? 3000)}
            />
            <span className="txa-hint">{st && (keyed || st.rehearse) ? 'The mic going in, what the modulator gets (the line: its peaks), and the I/Q as sent to the radio (after Level, the back-off and PureSignal)' : 'Transmit or rehearse to see the output'}</span>
          </fieldset>
          </div>
          <Cards className="txa-cards">
          <fieldset data-stage="mic">
            <legend>Gain</legend>
            <ValueBar
              name="Mic"
              value={() => (chainAny ? st.micDbfs : tx.current?.mic.running ? tx.current.mic.level + (audio.micGainDb ?? 0) : null)}
              lo={-50}
              hi={0}
              zone={[-16, -6]}
              most={-1}
              text={(v) => `${v < -99 ? '—' : `${v < 0 ? '−' : ''}${Math.abs(v).toFixed(0)} dB`}`}
              title="The mic’s peaks after the mic gain. Set the gain so that your louder words reach the shaded part (about −10 dBFS); red: it’s about to clip"
            />
            <Num label="Mic gain" value={audio.micGainDb ?? 0} min={-20} max={40} step={0.5} unit="dB" title="The pre gain: the mic into the chain (peaks near −10 dBFS on the Mic bar)" onChange={(v) => sendAudio({ micGainDb: v })} />
            <Num
              label="Post gain"
              value={audio.postGainDb ?? 0}
              min={0}
              max={12}
              step={0.5}
              unit="dB"
              title={
                fam === 'ssb'
                  ? 'The finished audio driven into the ALC (the final look-ahead limiter): more average power with the peaks held. Watch the ALC bar: 3–6 dB is a good drive. For more still, a few dB of clipper depth (with CESSB) raises it most'
                  : 'SSB voice only (AM’s carrier and FM’s deviation would suffer)'
              }
              onChange={(v) => sendAudio({ postGainDb: v })}
            />
            <GainMeter
              db={chainAny ? st.alcDb : null}
              lo={-12}
              hi={0}
              step={3}
              idle="Transmit or rehearse to see the ALC"
              label="ALC gain reduction"
              title="What the ALC (the last limiter) takes off: now (the white mark: the most, held) and over the last 8 seconds. Post gain drives it: 3–6 dB on your peaks is a good drive. ALC release is how quickly each dip comes back to 0"
            />
            <Num label="ALC release" value={audio.alcReleaseMs ?? 100} min={10} max={500} step={5} unit="ms" title="How fast the ALC lets go after a peak: quicker is denser (with post gain), slower is smoother" onChange={(v) => sendAudio({ alcReleaseMs: v })} />
          </fieldset>
          <fieldset data-stage="nr">
            <legend>
              <Toggle
                on={audio.inputNrOn ?? true}
                label="Input NR"
                title="Takes the room’s noise (fans, computers, keyboards, traffic) out of the mic, between words and under them, before the compressor can raise it. Adds 20 ms of delay while on. Voice modes only (not the test tone)"
                onChange={(v) => sendAudio({ inputNrOn: v })}
              />
            </legend>
            <GainMeter
              db={(chainRuns || (fam === 'rade' && chainAny)) && (audio.inputNrOn ?? true) ? (st?.inputNrDb ?? 0) : null}
              lo={-40}
              hi={0}
              step={10}
              idle={stageIdle(audio.inputNrOn ?? true, true)}
              label="Input NR reduction"
              title="What it takes out (the energy removed) over the last 8 seconds: deep in the pauses (the room’s noise going), near 0 while you talk. Always near 0: there’s little noise to remove"
            />
            <Num
              label="Strength"
              value={audio.inputNrStrengthPct ?? 100}
              min={0}
              max={100}
              step={5}
              unit="%"
              title="How much of the noise goes: 100 % all it finds; less mixes the mic back in (a quieter room behind the voice instead of none)"
              onChange={(v) => sendAudio({ inputNrStrengthPct: v })}
            />
            <span className="txa-hint">
              {stageDb(audio.inputNrOn ?? true, st?.inputNrDb) === null ? '' : (st?.inputNrVoice ?? 0) > 0.5 ? `Hearing voice (${Math.round((st?.inputNrVoice ?? 0) * 100)} %)` : 'Hearing noise only'}
            </span>
          </fieldset>
          <fieldset data-stage="gate" className="gatefs">
            <legend>
              <Toggle
                on={audio.gateOn ?? false}
                label="Noise gate"
                title="Every transmit audio source (mic, voice keyer, CAT/TCI audio) turned down between words, so the room's noise doesn't go out; after Input NR, so the noise that takes out doesn't open it; VOX hears the mic through both. Not in data modes"
                onChange={(v) => sendAudio({ gateOn: v })}
              />
            </legend>
            <ThresholdMeter
              lo={GATE_LIMITS.thresholdDb[0]}
              hi={0}
              level={() => tx.current?.mic.gateReading?.level ?? -120}
              threshold={audio.gateThresholdDbfs ?? GATE_DEFAULTS.thresholdDb}
              dashed={() => (audio.gateThresholdDbfs ?? GATE_DEFAULTS.thresholdDb) - HYSTERESIS_DB}
              active={() => gateOn && !!tx.current?.mic.gateReading?.open}
              strip={() => 0}
              set={(db) => sendAudio({ gateThresholdDbfs: db })}
              label="Noise gate threshold"
              title="The mic's voice band after the mic gain and Input NR, as the server reads it (red: the gate open) against the threshold (white: it opens there; dashed: it closes again under that). Click or drag to set it: just above the room's noise, under your quietest speech"
            />
            <GainMeter
              db={stageDb(audio.gateOn, st?.gateDb)}
              lo={Math.min(-12, (audio.gateRangeDb ?? GATE_DEFAULTS.rangeDb) * 1.1)}
              hi={0}
              step={(audio.gateRangeDb ?? GATE_DEFAULTS.rangeDb) < -40 ? 20 : 10}
              limit={audio.gateRangeDb ?? GATE_DEFAULTS.rangeDb}
              idle={stageIdle(audio.gateOn)}
              label="Noise gate gain"
              title="The gate closing (the audio turned down) over the last 8 seconds: it should sit at 0 while you talk and drop to the Range (dashed) in the pauses. Dropping inside words: a lower threshold or a longer Hold. Release is the slope of each drop"
            />
            <Num label="Threshold" value={audio.gateThresholdDbfs ?? GATE_DEFAULTS.thresholdDb} min={GATE_LIMITS.thresholdDb[0]} max={GATE_LIMITS.thresholdDb[1]} step={1} unit="dBFS" title="Opens when the voice band's level (after the mic gain) passes this" onChange={(v) => sendAudio({ gateThresholdDbfs: v })} />
            <Num label="Range" value={audio.gateRangeDb ?? GATE_DEFAULTS.rangeDb} min={GATE_LIMITS.rangeDb[0]} max={GATE_LIMITS.rangeDb[1]} step={1} unit="dB" title="How far the closed gate turns the audio down (−80: silence)" onChange={(v) => sendAudio({ gateRangeDb: v })} />
            <Num label="Hold" value={audio.gateHoldMs ?? GATE_DEFAULTS.holdMs} min={GATE_LIMITS.holdMs[0]} max={GATE_LIMITS.holdMs[1]} step={10} unit="ms" title="Stays open this long after the voice drops (through the gaps inside words)" onChange={(v) => sendAudio({ gateHoldMs: v })} />
            <Num label="Release" value={audio.gateReleaseMs ?? GATE_DEFAULTS.releaseMs} min={GATE_LIMITS.releaseMs[0]} max={GATE_LIMITS.releaseMs[1]} step={5} unit="ms" title="Once the hold is over, the fall to the range takes this long" onChange={(v) => sendAudio({ gateReleaseMs: v })} />
            <Num
              label="Look-ahead"
              value={audio.gateLookaheadMs ?? GATE_DEFAULTS.lookaheadMs}
              min={GATE_LIMITS.lookaheadMs[0]}
              max={GATE_LIMITS.lookaheadMs[1]}
              step={1}
              unit="ms"
              title="The audio is held back this long so the gate is already open when a word starts: its soft beginning isn't cut. Adds this much delay while the gate is on"
              onChange={(v) => sendAudio({ gateLookaheadMs: v })}
            />
          </fieldset>
          <fieldset data-stage="expander">
            <legend>
              <Toggle on={audio.expanderOn ?? false} label="Expander" onChange={(v) => sendAudio({ expanderOn: v })} />
            </legend>
            <ThresholdMeter
              lo={-90}
              hi={0}
              level={stageLevel(audio.expanderOn, st?.expanderDbfs)}
              threshold={audio.expanderThresholdDbfs ?? -50}
              active={() => (st?.expanderDb ?? 0) < -0.5}
              dashed={() => null}
              strip={() => 0}
              lit="--warn"
              set={(db) => sendAudio({ expanderThresholdDbfs: db })}
              label="Expander threshold"
              title="The voice’s level against the threshold (white; click or drag to set it). Amber: it’s under the threshold and being turned down. Set it just above the room’s noise"
            />
            <GainMeter
              db={stageDb(audio.expanderOn, st?.expanderDb)}
              lo={Math.min(-6, (audio.expanderRangeDb ?? -15) * 1.15)}
              hi={0}
              step={(audio.expanderRangeDb ?? -15) < -20 ? 10 : 5}
              limit={audio.expanderRangeDb ?? -15}
              idle={stageIdle(audio.expanderOn)}
              label="Expander gain"
              title="How far the quiet parts are turned down over the last 8 seconds: 0 while you talk, towards the Range (dashed) in the pauses"
            />
            <Num label="Threshold" value={audio.expanderThresholdDbfs ?? -50} min={-90} max={0} step={1} unit="dBFS" onChange={(v) => sendAudio({ expanderThresholdDbfs: v })} />
            <Num label="Range" value={audio.expanderRangeDb ?? -15} min={-40} max={0} step={1} unit="dB" onChange={(v) => sendAudio({ expanderRangeDb: v })} />
          </fieldset>
          <fieldset data-stage="deesser">
            <legend>
              <Toggle on={audio.deesserOn ?? false} label="De-esser" title="The 's' sounds (heard in the mic's 4.5–9 kHz) turn the voice above the crossover down, so presence and heavy compression don't make them harsh" onChange={(v) => sendAudio({ deesserOn: v })} />
            </legend>
            <ThresholdMeter
              lo={-70}
              hi={0}
              level={stageLevel(audio.deesserOn, st?.deesserDbfs)}
              threshold={audio.deesserThresholdDbfs ?? -30}
              active={() => (st?.deesserDb ?? 0) < -0.5}
              dashed={() => null}
              strip={() => 0}
              lit="--warn"
              set={(db) => sendAudio({ deesserThresholdDbfs: db })}
              label="De-esser threshold"
              title="How loud the 's' sounds are (the mic’s 4.5–9 kHz) against the threshold (white; click or drag to set it): only an 's' should pass it. Amber: it’s turning the top down"
            />
            <GainMeter
              db={stageDb(audio.deesserOn, st?.deesserDb)}
              lo={-Math.max(6, Math.ceil(-(audio.deesserRangeDb ?? -8) * 1.25))}
              hi={0}
              step={(audio.deesserRangeDb ?? -8) < -12 ? 6 : 3}
              limit={audio.deesserRangeDb ?? -8}
              idle={stageIdle(audio.deesserOn)}
              label="De-esser cut"
              title="How far the top is turned down: now (the white mark: its peak, held) and over the last 8 seconds. It should dip on each 's' and sit at 0 between; the dashed line is the Range, the deepest it goes. Dipping all the time: raise the threshold. Never: lower it"
            />
            <Num label="Threshold" value={audio.deesserThresholdDbfs ?? -30} min={-60} max={0} step={1} unit="dBFS" title="The 's' band's level where it starts to act (lower: more often)" onChange={(v) => sendAudio({ deesserThresholdDbfs: v })} />
            <Num label="Range" value={audio.deesserRangeDb ?? -8} min={-20} max={0} step={0.5} unit="dB" title="The deepest cut of the top on an 's'" onChange={(v) => sendAudio({ deesserRangeDb: v })} />
            <BandView
              sources={txSources}
              hz={audio.deesserHz ?? 3000}
              side="above"
              min={1500}
              max={5000}
              step={50}
              set={(hz) => sendAudio({ deesserHz: hz })}
              on={audio.deesserOn ?? false}
              label="De-esser crossover"
              title="What’s turned down on an 's' (shaded), on the live audio: say “sss” and see where it sits. Drag to set the crossover"
            />
            <Num label="Crossover" value={audio.deesserHz ?? 3000} min={1500} max={5000} step={50} unit="Hz" title="What's above this is turned down on an 's'; what's below is never touched" onChange={(v) => sendAudio({ deesserHz: v })} />
          </fieldset>
          <fieldset data-stage="bass">
            <legend>
              <Toggle on={audio.bassOn ?? false} label="Bass enhancer" title="The bass band compressed and added back: a dense, even bottom end (quiet lows raised more than loud ones), the broadcast rack's 'big bottom'" onChange={(v) => sendAudio({ bassOn: v })} />
            </legend>
            <BandView
              sources={txSources}
              hz={audio.bassHz ?? 120}
              side="below"
              min={60}
              max={250}
              step={5}
              set={(hz) => sendAudio({ bassHz: hz })}
              on={audio.bassOn ?? false}
              label="Bass band"
              title="The bass band that’s raised (shaded), on the live audio: your voice’s lowest peak should be in it. Drag to tune it"
            />
            <GainMeter
              db={stageDb(audio.bassOn, st?.bassDb)}
              lo={0}
              hi={bassTop}
              step={bassTop > 12 ? 6 : 3}
              limit={audio.bassDb ?? 6}
              idle={stageIdle(audio.bassOn)}
              label="Bass lift"
              title="How much the bass band is raised over the last 8 seconds: by about the Amount (dashed) on loud lows, more on quiet ones, which is what evens them out"
            />
            <Num label="Tune" value={audio.bassHz ?? 120} min={60} max={250} step={5} unit="Hz" title="The bass band's top" onChange={(v) => sendAudio({ bassHz: v })} />
            <Num label="Amount" value={audio.bassDb ?? 6} min={0} max={12} step={0.5} unit="dB" title="How much it lifts the bass at its reference level" onChange={(v) => sendAudio({ bassDb: v })} />
          </fieldset>
          <fieldset data-stage="exciter">
            <legend>
              <Toggle on={audio.exciterOn ?? false} label="Exciter" title="Harmonics of the band above the tuning added: brightness and presence that follow the voice, without an EQ boost's hiss" onChange={(v) => sendAudio({ exciterOn: v })} />
            </legend>
            <BandView
              sources={txSources}
              hz={audio.exciterHz ?? 1500}
              side="above"
              min={800}
              max={4000}
              step={50}
              set={(hz) => sendAudio({ exciterHz: hz })}
              on={audio.exciterOn ?? false}
              label="Exciter band"
              title="The band whose harmonics are added (shaded), on the live audio: compare the top with the exciter on and off. Drag to tune it"
            />
            <ValueBar
              name="Added"
              value={() => (chainRuns && audio.exciterOn ? Math.max(-60, st?.exciterDbfs ?? -120) : null)}
              lo={-60}
              hi={0}
              text={(v) => (v <= -60 ? 'none' : `−${Math.abs(v).toFixed(0)} dB`)}
              title="The harmonics being added, peak dBFS: they come and go with your voice’s top; more Amount, more of them. 20–30 dB under the voice is audible without being harsh"
            />
            <Num label="Tune" value={audio.exciterHz ?? 1500} min={800} max={4000} step={50} unit="Hz" title="The band that's excited starts here" onChange={(v) => sendAudio({ exciterHz: v })} />
            <Num label="Amount" value={audio.exciterPct ?? 30} min={0} max={100} step={1} unit="%" title="How much of the harmonics is added" onChange={(v) => sendAudio({ exciterPct: v })} />
          </fieldset>
          <fieldset data-stage="leveller">
            <legend>
              <Toggle on={audio.levellerOn ?? false} label="Leveller" onChange={(v) => sendAudio({ levellerOn: v })} />
            </legend>
            <GainMeter
              db={(chainRuns || (fam === 'rade' && chainAny)) && audio.levellerOn ? (st?.levellerDb ?? 0) : null}
              lo={-10}
              hi={20}
              step={10}
              limit={audio.levellerMaxGainDb ?? 10}
              idle={stageIdle(audio.levellerOn, true)}
              label="Leveller gain"
              title="The leveller’s gain over the last 8 seconds: up (green) on a quiet voice, down (amber) on a loud one. At the Max gain (dashed) all the time: raise the mic gain. Decay is how quickly it comes up after something loud"
            />
            <Num label="Max gain" value={audio.levellerMaxGainDb ?? 10} min={0} max={20} step={0.5} unit="dB" onChange={(v) => sendAudio({ levellerMaxGainDb: v })} />
            <Num label="Decay" value={audio.levellerDecayMs ?? 500} min={10} max={5000} step={10} unit="ms" onChange={(v) => sendAudio({ levellerDecayMs: v })} />
          </fieldset>
          <fieldset data-stage="compressor">
            <legend>
              <Toggle on={audio.compressorOn ?? false} label="Compressor" onChange={(v) => sendAudio({ compressorOn: v })} />
            </legend>
            <ThresholdMeter
              lo={-50}
              hi={0}
              level={stageLevel(audio.compressorOn, st?.compressorDbfs)}
              threshold={audio.compressorThresholdDbfs ?? -20}
              active={() => (st?.compressorDb ?? 0) < -0.5}
              dashed={() => null}
              strip={() => 0}
              lit="--warn"
              set={(db) => sendAudio({ compressorThresholdDbfs: db })}
              label="Compressor threshold"
              title="The level going in against the threshold (white; click or drag to set it). What’s over it is compressed by the Ratio: amber while it’s doing so"
            />
            <GainMeter
              db={stageDb(audio.compressorOn, st?.compressorDb)}
              lo={-20}
              hi={0}
              step={5}
              idle={stageIdle(audio.compressorOn)}
              label="Compressor gain reduction"
              title="The gain reduction: now (the white mark: its peak, held) and over the last 8 seconds. 5–10 dB on speech is typical for SSB; more: raise the threshold or lower the ratio"
            />
            <Num label="Threshold" value={audio.compressorThresholdDbfs ?? -20} min={-50} max={0} step={0.5} unit="dBFS" onChange={(v) => sendAudio({ compressorThresholdDbfs: v })} />
            <Num label="Ratio" value={audio.compressorRatio ?? 3} min={1} max={20} step={0.5} unit=":1" onChange={(v) => sendAudio({ compressorRatio: v })} />
            <Num label="Attack" value={audio.compressorAttackMs ?? 5} min={0.1} max={200} step={0.1} unit="ms" onChange={(v) => sendAudio({ compressorAttackMs: v })} />
            <Num label="Release" value={audio.compressorReleaseMs ?? 150} min={10} max={2000} step={10} unit="ms" onChange={(v) => sendAudio({ compressorReleaseMs: v })} />
          </fieldset>
          <fieldset data-stage="clipper">
            <legend>
              <Toggle on={audio.clipperOn ?? false} label="Clipper" onChange={(v) => sendAudio({ clipperOn: v })} />
            </legend>
            <GainMeter
              db={stageDb(audio.clipperOn || fam !== 'ssb', -(st?.clipDb ?? 0))}
              lo={fm ? -24 : -15}
              hi={0}
              step={fm ? 6 : 5}
              limit={audio.clipDb ? -audio.clipDb : undefined}
              idle={stageIdle(audio.clipperOn || fam !== 'ssb')}
              label="Clipping"
              title="How much is cut off the peaks, over the last 8 seconds: about the Depth (dashed) on your loudest. 3–6 dB is clean; more gets rough. (AM and FM always clip at full modulation, FM’s pre-emphasis adding to it.)"
            />
            {fam === 'ssb' && <TalkBar avgDb={chainRuns ? (st?.outAvgDbfs ?? null) : null} at={st} />}
            <Num label="Depth" value={audio.clipDb ?? 0} min={0} max={15} step={0.5} unit="dB" onChange={(v) => sendAudio({ clipDb: v })} />
            <Toggle on={audio.cessb ?? false} label="CESSB" title="Controlled-envelope SSB: the clipper's overshoot removed" onChange={(v) => sendAudio({ cessb: v })} />
          </fieldset>
          {(mode === TxModeKind.TX_AM || fm) && (
            <fieldset>
              <legend>{fm ? 'FM' : 'AM'}</legend>
              {fm ? (
                <ValueBar
                  key="fm"
                  name="Peak"
                  value={() => (chainAny ? (st.modulation * (audio.fmDeviationHz ?? 2500)) / 1000 : null)}
                  lo={0}
                  hi={5}
                  most={(audio.fmDeviationHz ?? 2500) / 1000}
                  text={(v) => `${v.toFixed(1)} kHz`}
                  title="How far your voice swings the carrier now, against the Deviation set (the line: it never goes past it). Well short of it on speech: more mic gain or compression"
                />
              ) : (
                <ValueBar
                  key="am"
                  name="Depth"
                  value={() => (chainAny ? st.modulation * amMost : null)}
                  lo={0}
                  hi={Math.max(120, amMost)}
                  most={100.5}
                  text={(v) => `${v.toFixed(0)}%`}
                  title="The modulation depth now: 80–100% on peaks is loud and clean. Past 100% (red, only with the carrier under 50%) ordinary AM receivers distort"
                />
              )}
              {fm ? (
                <>
                  <Num
                    label="Deviation"
                    value={audio.fmDeviationHz ?? 2500}
                    min={500}
                    max={5000}
                    step={100}
                    unit="Hz"
                    title="Peak deviation: 2.5 kHz for narrow FM (12.5 kHz channels), 5 kHz for wide"
                    onChange={(v) => send({ audio: { eq: [], fmDeviationHz: v } as never })}
                  />
                  <Toggle
                    on={audio.fmPreemphasis ?? true}
                    label="Pre-emphasis"
                    title="6 dB an octave from 300 Hz to 3 kHz, as FM receivers expect (their de-emphasis takes it back)"
                    onChange={(v) => send({ audio: { eq: [], fmPreemphasis: v } as never })}
                  />
                </>
              ) : (
                <Num
                  label="Carrier"
                  value={(audio.amCarrier ?? 0.5) * 100}
                  min={25}
                  max={50}
                  step={1}
                  unit="%"
                  title="The carrier's share of the peak envelope: 50% lets the audio reach full (100%) modulation"
                  onChange={(v) => send({ audio: { eq: [], amCarrier: v / 100 } as never })}
                />
              )}
            </fieldset>
          )}
          </Cards>
          <div data-stage="cfc" className="txa-cfc">
            <CfcEditor cfc={audio.cfc} onChange={(c) => sendAudio({ cfc: c as never })} gains={chainRuns && st.cfcGains.length ? st.cfcGains : null} sources={txMicOnly} idle={stageIdle(audio.cfc?.on)} />
          </div>
        </div>
      )}
    </>
  );
  // (each goes where the dock, or a phone's sheet, is showing it)
  return (
    <>
      <InPanel id="key">
        <section className={`txpanel txp ${keyed ? 'keyed' : ''}`} aria-label="Keying">
          {docked && pttRow}
          <div className="txrow">{keyPart}</div>
          {!docked && <div className="txrow">{micPart}</div>}
        </section>
      </InPanel>
      <InPanel id="drive">
        <section className="txpanel txp" aria-label="Drive">
          <div className="txrow">{drivePart}</div>
          <div className="txrow txtest">{testPart}</div>
        </section>
      </InPanel>
      <InPanel id="profile">
        <section className="txpanel txp" aria-label="TX profile">
          <div className="txrow">{profilePart}</div>
        </section>
      </InPanel>
      <InPanel id="txfreq">
        <section className="txpanel txp" aria-label="TX frequency">
          <div className="txrow">{freqPart}</div>
        </section>
      </InPanel>
      <InPanel id="txopts">
        <section className="txpanel txp" aria-label="TX options">
          <div className="txrow">{optsPart}</div>
          {monSec}
        </section>
      </InPanel>
      <InPanel id="txspec">
        <TxSpectrum st={status} lo={fam === 'am' || fm ? 0 : settings?.lowHz ?? 50} hi={settings?.highHz ?? 3000} />
      </InPanel>
      <InPanel id="txstatus">
        <section className={`txpanel txp ${keyed ? 'keyed' : ''}`} aria-label="TX status">
          {stateRow}
        </section>
      </InPanel>
      <InPanel id="acom">{ampSec && <section className={`txpanel txp ${keyed ? 'keyed' : ''}`} aria-label="Amplifier">{ampSec}</section>}</InPanel>
      <InPanel id="txmeters">
        <section className={`txpanel txp ${keyed ? 'keyed' : ''}`} aria-label="TX meters">
          {metersSec}
        </section>
      </InPanel>
      <InPanel id="txlog">
        <TxSummary st={status} keyed={keyed} />
      </InPanel>
      <InPanel id="cw">{cw && <section className="txpanel txp" aria-label="CW">{cwRow}{cwMem}</section>}</InPanel>
      <InPanel id="vox">
        {voxOpen && (cw ? <span className="st-l">VOX is for voice: not in CW</span> : <section className="txpanel txp">{voxSec}</section>)}
      </InPanel>
      <InPanel id="txaudio">{open && audio && <section className="txpanel txp">{audioSec}</section>}</InPanel>
      <InPanel id="ps">{psOpen && <section className="txpanel txp">{psSec}</section>}</InPanel>
      {/* a phone: the PTT's row always under the sheet's panel, with the meters while transmitting; and the pad's */}
      {!docked && (
        <section className={`txpanel ${keyed ? 'keyed' : ''}`} aria-label="Transmit">
          {keyed && phonePanel !== PAD && phonePanel !== 'txmeters' && metersSec}
          {pttRow}
        </section>
      )}
      <InPanel id="pad-tx">
        <Opener id="drive" name="Drive" value={String(settings?.drive4 ?? 15)} />
        {tuneButtons}
        {splitButton}
      </InPanel>
      <InPanel id="pad-drive">
        <Turn name="Drive" list={DRIVES} value={settings?.drive4 ?? 15} text={String} notch={36} apply={(v) => setDrive({ drive4: v })} />
      </InPanel>
    </>
  );
}

const DRIVES = range(0, 15, 1);

/** The ATU button: lit while tuning; when a tune ends, green (a match) or red (a failure) with the SWR it ended at, for
 * a few seconds. */
function AtuButton({ busy, st, title, onChange }: { busy: boolean; st: TxStatus | null | undefined; title: string; onChange: (v: boolean) => void }) {
  const [flash, setFlash] = useState<atu.Flash | null>(null);
  const was = useRef(busy);
  useEffect(() => {
    const f = st ? atu.flashOf(was.current, st) : null;
    was.current = busy;
    if (busy) setFlash(null);
    if (!f) return;
    setFlash(f);
    const t = window.setTimeout(() => setFlash(null), atu.FLASH_MS);
    return () => window.clearTimeout(t);
  }, [busy, st?.atu]);
  return (
    <button
      className={`btn ${busy ? 'on' : ''} ${flash ? (flash.ok ? 'atu-ok' : 'atu-fail') : ''}`}
      aria-pressed={busy}
      title={`${title}${st?.atu ? ` (last: ${st.atu})` : ''}`}
      onClick={() => onChange(!busy)}
    >
      {flash ? flash.text : 'ATU'}
    </button>
  );
}
