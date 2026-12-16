import { create } from 'zustand';
import type { ClockShown } from './engine/clock';
import type { MeterOpts } from './engine/smeter';
import * as P from './engine/prefs';
import * as tuning from './engine/tuning';
import * as keys from './engine/keys';
import * as bandplan from './engine/bandplan';
import * as panes from './engine/panes';
import * as spots from './engine/spots';
import * as devices from './engine/devices';
import * as controllers from './engine/controllers';
import * as ecoder from './engine/ecoder';
import type { AudioOut } from './engine/audio';
import type { DecoderSpec } from './engine/decoders/spec';
import type { LatencyNow } from './engine/latency';
import type { SttSpec } from './engine/transcribe/spec';
import type { Mix } from './engine/mixer';
import * as vol from './engine/volume';
import type { AudioStreamState, CtlDevice, ReceiverState, ClientMessage, DdcWindows, RadioInfo, RadioStatus, RxGainState, ViewState, Welcome } from './wire/gen/control_pb';

export interface Store {
  connected: boolean;
  welcome: Welcome | null;
  radios: RadioInfo[];
  scanning: boolean;
  bound: number | null;
  pickerOpen: boolean;
  status: RadioStatus | null;
  /** The band plan in use: this browser's own, or the bound radio's region's default. */
  bandPlan: bandplan.BandPlan;
  bandPlanOpen: boolean;
  /** The band panes and which has the focus (the band buttons, the status bar and the phone's one pane follow it). */
  layout: panes.Layout;
  rxGain: RxGainState | null;
  receivers: Record<number, ReceiverState>;
  streams: Record<number, AudioStreamState>;
  signal: Record<number, number>;
  /** Each receiver's NR load (0..1), or -1 once it couldn't keep up and stood aside. */
  nrLoad: Record<number, number>;
  /** Each receiver's passband SNR (dB; NaN unknown) and whether its squelch is open. */
  snr: Record<number, { db: number; open: boolean }>;
  selectedRx: number | null;
  /** Audio playing (the browser needs a click first). */
  audioOn: boolean;
  volume: number;
  /** What's heard: the selected receiver only (and its pair), or every one, as mixed. */
  hear: 'sel' | 'all';
  /** Each receiver's level, pan, mute and solo. */
  mix: Mix;
  /** The codec new receivers use: 'opus' or a PCM rate. */
  codec: 'opus' | 'pcm48' | 'pcm24' | 'pcm12';
  buffered: number;
  /** Send a control message on /ws/rx. */
  send: (m: ClientMessage['msg']) => void;
  /** Receive audio (its spectrum analyser follows the selected receiver). */
  rxAudio: AudioOut | null;
  /** What this client may do (from the server), and how it got in. */
  access: 'full' | 'listen' | 'none';
  auth: 'local' | 'token' | 'listen' | 'closed';
  /** The saved session this page runs (everything it remembers is kept there, on the server), and a failure to save
   * to it, if the last save failed. */
  savedSession: { id: string; name: string } | null;
  savedError: string | null;
  windows: DdcWindows | null;
  view: ViewState | null;
  lineRate: number;
  linkKbps: number;
  /** The time to the server, one way (engine/latency.ts); null before it's known. */
  latency: LatencyNow | null;
  desyncs: number;
  error: string | null;
  /** This page's radio was stolen: which, and the session that took it (shown with the radio list until a radio is
   * held again). */
  taken: { radio: string; by: string } | null;
  /** A passing message for the operator (shown a few seconds); `n` counts them, so the same text shows again. */
  notice: { text: string; n: number } | null;
  /** Split: the receiver the transmitter is on (null: the selected one). */
  txRx: number | null;
  /** The tuning step per kind of mode (kept). */
  steps: tuning.Steps;
  keymap: keys.Keymap;
  keysOpen: boolean;
  /** Receivers whose dial is locked (RIT, mode and filter still change). */
  locked: Record<number, true>;
  /** Dual watch: B following A. */
  track: { a: number; b: number; offset: number } | null;
  /** Each receiver's strongest steady carrier in its passband (absolute Hz) and how far it stands over the noise
   * (dB): what "notch it" aims at. Absent: none. */
  carrier: Record<number, { hz: number; db: number }>;
  /** CW decoded on each receiver (with its decoder on): the latest text and the speed it reads. */
  cwText: Record<number, { text: string; wpm: number }>;
  /** The meters drawn as bars or as analog needles (a click on a meter switches; kept in this browser). */
  meterStyle: 'bar' | 'analog';
  /** The meter panel's options. */
  smeter: MeterOpts;
  /** What the VFO's bar meter reads. */
  barMeter: 's' | 'dbfs' | 'snr';
  clock: ClockShown;
  /** The spectrum's wheel: zoom (tuning over a passband), or tune the selected receiver anywhere (Ctrl zooms). */
  wheel: 'zoom' | 'tune';
  /** This browser serves CAT (the server's rigctld port): programs tune its VFOs and key its transmitter. Kept in
   * this browser; off until turned on, so that opening another (a phone) doesn't take CAT over. */
  catOn: boolean;
  /** Spots (every source), their settings, the cluster's state, the sources' last errors, the spot list open. */
  spots: spots.Spot[];
  spotCfg: spots.SpotCfg;
  clusterStatus: { state: string; text: string };
  rbnStatus: { state: string; text: string };
  /** The DX cluster's and RBN's consoles: their last lines, and the commands sent ("> "). */
  clusterLines: Record<spots.Telnet, string[]>;
  /** The session's radio's TCI port (null until told; not available while it holds no radio): each radio has
   * its own, switched on from the TCI button. */
  tci: { available: boolean; on: boolean; listening: boolean; address: string; programs: number; error: string; clients: string[] } | null;
  /** The HPSDR server as it concerns this session's radio (one radio at a time). */
  hpsdr: {
    available: boolean;
    on: boolean;
    other: string;
    listening: boolean;
    address: string;
    program: string;
    slices: number;
    rate: number;
    transmitting: boolean;
    canTransmit: boolean;
    error: string;
  } | null;
  /** The session's radio's CAT ports (each radio has its own; "" off, both "" while it holds no radio), whether
   * this browser serves them or another does, and the programs on them. */
  cat: { rigctld: string; kenwood: string; slot: number; serving: boolean; served: boolean; programs: number; clients: string[] } | null;
  /** Panes in windows of their own (engine/windows.ts), by pane key: the receiver each is for (null until one is
   * chosen). */
  pops: Record<number, { rx: number | null }>;
  /** Each receiver's decoder, by receiver id (one at most): what runs (engine/decoders/host.ts), kept with the
   * receiver. */
  decoders: Record<number, DecoderSpec>;
  /** Each receiver's transcription, by receiver id: what runs (engine/transcribe/runs.ts), kept with the receiver. */
  transcribe: Record<number, SttSpec>;
  spotErr: Partial<Record<spots.Source, string>>;
  spotsOpen: boolean;
  /** The propagation window open. */
  propOpen: boolean;
  /** The audio devices (input: the microphone; output: the receivers' audio), '' the defaults. */
  devices: devices.Devices;
  /** Hardware controllers: MIDI on, the bindings; the last control touched; those connected; the dialog open. */
  ctl: { midi: boolean; bindings: controllers.Binding[] };
  ctlLast: { input: controllers.Input; enc?: controllers.Enc; at: number } | null;
  ctlDevices: string[];
  ctlOpen: boolean;
  /** The E-Coder panel's settings (kept by engine/ecoder.ts); this browser's E-Coder, if one is open (its name). */
  ecoder: ecoder.Settings;
  ecoderHere: string | null;
  /** The server computer's controllers (null until told). */
  ctlServer: { devices: CtlDevice[]; available: boolean; error: string } | null;
  /** The station editor (call and locator) is open. */
  stationOpen: boolean;
  /** A recording running (since when, Unix ms; with the operator's transmissions), the recordings dialog open. */
  recording: { since: number; withTx: boolean } | null;
  recOpen: boolean;
  /** The saved transcripts' dialog open. */
  transcriptsOpen: boolean;
  /** Bumped when the recordings change (the list reads again). */
  recListVersion: number;
  /** The OC pins written now (receive, transmit), from the TX status. */
  /** The transverter in use (by name; '' none): chosen on the band row. */
  xvtr: string;
  ocNow: { rx: number; tx: number; io: { version: number; firmware: string; inputs: number; tuner: number; fault: number } | null } | null;
  /** The transmitter's carrier and occupied band (Hz) for the markers; keyed: on air; refused: why it can't. */
  tx: { freq: number; lo: number; hi: number; keyed: boolean; refused: boolean } | null;
  /** Set the transmitter's passband from a dragged edge (absolute Hz); null when its mode has no edges to set. */
  txEdge: ((edge: 'lo' | 'hi', hz: number) => void) | null;
  set: (p: Partial<Store>) => void;
}

export const useStore = create<Store>((set) => ({
  connected: false,
  welcome: null,
  radios: [],
  scanning: false,
  bound: null,
  pickerOpen: false,
  status: null,
  bandPlan: bandplan.load(1),
  bandPlanOpen: false,
  layout: panes.loadLayout(),
  rxGain: null,
  receivers: {},
  streams: {},
  signal: {},
  nrLoad: {},
  snr: {},
  selectedRx: null,
  audioOn: false,
  volume: P.get('volume'),
  hear: P.get('hear'),
  mix: {},
  // (only a codec there is: a stale or spoilt one would ask for no rate at all)
  codec: P.get('codec'),
  buffered: 0,
  send: () => {},
  rxAudio: null,
  access: 'full',
  auth: 'local',
  savedSession: null,
  savedError: null,
  windows: null,
  view: null,
  lineRate: P.get('lineRate'),
  linkKbps: 0,
  latency: null,
  desyncs: 0,
  error: null,
  taken: null,
  notice: null,
  txRx: null,
  steps: tuning.loadSteps(),
  keymap: keys.load(),
  keysOpen: false,
  locked: {},
  track: null,
  carrier: {},
  cwText: {},
  meterStyle: P.get('meterStyle'),
  smeter: P.get('smeter'),
  barMeter: P.get('barMeter'),
  clock: P.get('clock'),
  wheel: P.get('wheel'),
  catOn: P.get('catOn'),
  spots: [],
  spotCfg: spots.loadCfg(),
  clusterStatus: { state: 'off', text: '' },
  rbnStatus: { state: 'off', text: '' },
  clusterLines: { cluster: [], rbn: [] },
  tci: null,
  hpsdr: null,
  cat: null,
  pops: {},
  decoders: {},
  transcribe: {},
  spotErr: {},
  spotsOpen: false,
  propOpen: false,
  devices: devices.load(),
  ctl: controllers.load(),
  ctlLast: null,
  ctlDevices: [],
  ctlOpen: false,
  ecoder: ecoder.load(),
  ecoderHere: null,
  ctlServer: null,
  stationOpen: false,
  recording: null,
  recOpen: false,
  transcriptsOpen: false,
  recListVersion: 0,
  ocNow: null,
  xvtr: P.get('xvtr'),
  tx: null,
  txEdge: null,
  set: (p) => set(p),
}));

/** Tell the operator something in passing (a toast). */
export function notify(text: string): void {
  const n = (useStore.getState().notice?.n ?? 0) + 1;
  useStore.setState({ notice: { text, n } });
}

/** Bars ↔ needles for every meter, remembered. */
export function toggleMeterStyle(): void {
  const next = useStore.getState().meterStyle === 'analog' ? 'bar' : 'analog';
  useStore.getState().set({ meterStyle: next });
}

/** The store's fields that are settings: kept whenever they change, whoever changes them. */
export const STORE_PREFS = ['volume', 'hear', 'lineRate', 'codec', 'meterStyle', 'smeter', 'barMeter', 'clock', 'wheel', 'catOn', 'xvtr'] as const satisfies readonly (keyof Store & P.PrefName)[];
useStore.subscribe((s, prev) => {
  for (const n of STORE_PREFS) if (s[n] !== prev[n]) P.put(n, s[n] as never);
  if (s.volume !== prev.volume) vol.changed(s.volume);
});

/** What window titles end with: the connected radio's name (its default unless renamed), or the app's before one is. */
export function useRadioName(): string {
  return useStore((s) => s.radios.find((r) => r.radioId === s.bound)?.name || 'hl2trx');
}
