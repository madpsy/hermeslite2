// What a receiver's decoder is: its kind, its options, whether its audio comes lossless, and its window (where it
// was, whether it was open). Kept with the receiver (engine/kept.ts) and restored with it. One per receiver.
//
// A kind says what it decodes from (its rate) and what it can transmit, so the transmit side (plans: slots at a set
// UTC time for FT8 / FT4; live audio for keyboard modes) can be added without changing what's kept.

import { cleanWin, type WinGeom } from '../panes';
import { isSpeed, SPEED_IDS, type Speed } from '../js8';
import { cleanPacket, packetRate, PACKET_DEFAULT, type PacketOpts } from './packetopts';

/** FST4's periods here, seconds (WSJT-X has 900 and 1800 too: a QSO of hours). */
export const FST4_PERIODS = [15, 30, 60, 120, 300] as const;
export type Fst4Period = (typeof FST4_PERIODS)[number];
/** FST4 by its period: the sequencer's and the window's modes, as the encoders are named. */
export type Fst4Mode = `fst4-${Fst4Period}`;
export type FtMode = 'ft8' | 'ft4' | 'ft2' | Fst4Mode;

export const isFst4 = (m: string): m is Fst4Mode => FST4_PERIODS.some((p) => m === `fst4-${p}`);
/** Its period, s. */
export const fst4Period = (m: Fst4Mode): Fst4Period => Number(m.slice(5)) as Fst4Period;

/** FST4W's periods, seconds: WSJT-X's. */
export const FST4W_PERIODS = [120, 300, 900, 1800] as const;
export type Fst4wPeriod = (typeof FST4W_PERIODS)[number];
export interface Fst4wOpts {
  /** The period (T/R), s. */
  period: Fst4wPeriod;
  /** WSJT-X's decoding depth, 1–3. */
  depth: number;
}

export interface FtOpts {
  mode: FtMode;
  /** WSJT-X's decoding depth, 1–3. */
  depth: number;
}

export interface WsprOpts {
  /** WSJT-X's decoding depth for WSPR, 1–3: 1 quick (wsprd -qB), 2 normal (-C 500 -o 4), 3 deep (and -d). */
  depth: number;
}

interface Common {
  /** The receiver's audio uncompressed (PCM at the kind's rate) while this decoder is on it. */
  lossless: boolean;
  /** Its window: where it was, and whether it was open (a restore opens it again if the browser lets it). */
  win?: WinGeom;
  shown?: boolean;
  /** This decoder's spots not to PSK Reporter / WSPRnet (WSPR, FST4W), though the session reports: kept only when set. */
  noPsk?: true;
  noWsprnet?: true;
  /** It muted its receiver (engine/decmute.ts): the sound comes back when it stops. */
  muted?: true;
}

export type FtSpec = Common & { kind: 'ft'; opts: FtOpts };
export type WsprSpec = Common & { kind: 'wspr'; opts: WsprOpts };
export type Fst4wSpec = Common & { kind: 'fst4w'; opts: Fst4wOpts };
/** The CW reader: nothing to choose. */
export type CwSpec = Common & { kind: 'cw'; opts: Record<string, never> };

export type RttyPolarity = 'auto' | 'normal' | 'reverse';
export interface RttyOpts {
  /** 45.45 (amateur), 50, 75. */
  baud: number;
  /** Hz: 170 (amateur), 200, 425, 450, 850. */
  shift: number;
  /** The higher tone in the audio, Hz (the mark, normally): where it listens, and sends. */
  markHz: number;
  /** Read: whichever polarity frames (auto), or as set. Sent: reversed only if set so. */
  polarity: RttyPolarity;
  /** Back to letters after a space (unshift on space: as most amateur software). */
  usos: boolean;
  /** Follow a drifting station (and, unlocked, look for the tones near where it's set). */
  afc: boolean;
}
export type RttySpec = Common & { kind: 'rtty'; opts: RttyOpts };
export interface SstvOpts {
  /** A mode received without its header, from the sync pulses (its id); '' by the header (or recognised). */
  force: string;
  /** Speck removal (QRM's single-pixel specks taken out). */
  nr: boolean;
  /** The mode a picture is sent in (its id). */
  txMode: string;
  /** The template a picture is sent with (its key on the server); '' none. */
  tpl: string;
}
export type SstvSpec = Common & { kind: 'sstv'; opts: SstvOpts };
/** JTTY (WSJT-X's keyboard mode): what its window sets for this receiver, with WSJT-X's defaults. */
export interface JttyOpts {
  /** Where it listens most keenly, and the QSO frequency pane's centre: tone 0, Hz in the audio. */
  rxHz: number;
  /** Where it sends: tone 0, Hz in the audio. */
  txHz: number;
  /** The Rx frequency's tolerance, Hz (WSJT-X's steps). */
  ftol: number;
  /** A click on a call on the waterfall sets the Tx frequency too. */
  txOnCall: boolean;
  /** Received text shown in lower case. */
  lowerCase: boolean;
}
export type JttySpec = Common & { kind: 'jtty'; opts: JttyOpts };
/** PSK's modes, as the receiver numbers them. */
export const PSK_MODES = ['psk31', 'psk63', 'qpsk31'] as const;
export type PskMode = (typeof PSK_MODES)[number];
export const PSK_NAME: Record<PskMode, string> = { psk31: 'PSK31', psk63: 'PSK63', qpsk31: 'QPSK31' };
export interface PskOpts {
  mode: PskMode;
  /** The signal's middle in the audio, Hz: where it listens, and sends. */
  hz: number;
  /** QPSK31's phases: whichever way round reads (auto; sent as the station is read), or as set. */
  sense: RttyPolarity;
  /** Follow a drifting station (and, not reading, look for the signal near where it's set). */
  afc: boolean;
  /** Shown: everything (noise too), what's readable, or only what's solid. */
  squelch: 'open' | 'normal' | 'tight';
}
export type PskSpec = Common & { kind: 'psk'; opts: PskOpts };
export const PSK_DEFAULT: PskOpts = { mode: 'psk31', hz: 1000, sense: 'auto', afc: true, squelch: 'normal' };
/** Where a PSK signal may be here (the server's encoder's range), Hz in the audio. */
export const PSK_HZ: [number, number] = [200, 3000];
/** PSK31's usual dials, Hz (USB), 160 m to 6 m; 40 m's two (Europe's, then the Americas'). */
export const PSK_DIALS = [1.838e6, 3.58e6, 7.04e6, 7.07e6, 10.142e6, 14.07e6, 18.1e6, 21.07e6, 24.92e6, 28.12e6, 50.29e6];

/** A PSK dial's name in the Decode menu: its band, or its MHz for a band's second. */
export function pskDialName(hz: number): string {
  const band = (h: number) => (h >= 50e6 ? '6' : bandOf(h).replace(' m', ''));
  return PSK_DIALS.find((h) => band(h) === band(hz)) === hz ? band(hz) : (hz / 1e6).toFixed(2);
}
/** JS8: what its window sets for this receiver. */
export interface Js8Opts {
  /** The speed sent at. */
  speed: Speed;
  /** The speeds listened to. */
  listen: Speed[];
  /** Where it sends: the lowest tone, Hz in the audio. */
  txHz: number;
}
export type Js8Spec = Common & { kind: 'js8'; opts: Js8Opts };
/** AX.25 packet: its modem and its TNC's settings (packetopts.ts); and that it's the packet decoder that transmits (one
 * at a time: `packetTx`). */
export type PacketSpec = Common & { kind: 'packet'; opts: PacketOpts; tx?: true };
export type DecoderSpec = FtSpec | WsprSpec | Fst4wSpec | CwSpec | RttySpec | SstvSpec | JttySpec | PskSpec | Js8Spec | PacketSpec;

export interface KindInfo {
  name: string;
  /** The audio it decodes, Hz (mono). */
  rate: number;
  /** What it can transmit (none yet): a whole transmission at a set time, or live audio. */
  tx: { slots: boolean; live: boolean };
}

export const KINDS: Record<DecoderSpec['kind'], KindInfo> = {
  ft: { name: 'FT8 / FT4 / FT2 / FST4', rate: 12000, tx: { slots: true, live: false } },
  wspr: { name: 'WSPR', rate: 12000, tx: { slots: true, live: false } },
  fst4w: { name: 'FST4W', rate: 12000, tx: { slots: true, live: false } },
  cw: { name: 'CW', rate: 12000, tx: { slots: false, live: true } },
  rtty: { name: 'RTTY', rate: 12000, tx: { slots: false, live: true } },
  sstv: { name: 'SSTV', rate: 12000, tx: { slots: false, live: false } },
  jtty: { name: 'JTTY', rate: 12000, tx: { slots: false, live: true } },
  psk: { name: 'PSK31', rate: 12000, tx: { slots: false, live: true } },
  js8: { name: 'JS8', rate: 12000, tx: { slots: true, live: false } },
  // (the G3RUH modems: 48 kHz, rateOf)
  packet: { name: 'Packet', rate: 12000, tx: { slots: false, live: false } },
};
/** The audio a decoder wants, Hz. */
const rateOf = (s: DecoderSpec): number => (s.kind === 'packet' ? packetRate(s.opts.modem) : KINDS[s.kind].rate);

/** The modes (ids) SSTV may be sent or forced in: the analog ones the sstv crate has. */
export const SSTV_MODES = [
  'r36', 'r72', 's1', 's2', 's3', 's4', 'sdx', 'm1', 'm2', 'm3', 'm4', 'pd50', 'pd90', 'pd120', 'pd160', 'pd180', 'pd240', 'pd290',
  'sc60', 'sc120', 'sc180', 'p3', 'p5', 'p7', 'bw8', 'bw12', 'bw24', 'bw36', 'fax480', 'mp73n', 'mp110n', 'mp140n', 'mc110n', 'mc140n', 'mc180n',
];
export const SSTV_DEFAULT: SstvOpts = { force: '', nr: true, txMode: 'm1', tpl: '' };
/** The usual SSTV frequencies (dial, Hz) and their sideband: lower below 10 MHz. */
export const SSTV_DIALS: { hz: number; lsb: boolean }[] = [
  { hz: 3.845e6, lsb: true },
  { hz: 7.171e6, lsb: true },
  { hz: 14.23e6, lsb: false },
  { hz: 21.34e6, lsb: false },
  { hz: 28.68e6, lsb: false },
];

export const RTTY_BAUDS = [45.45, 50, 75];
export const RTTY_SHIFTS = [170, 200, 425, 450, 850];
export const JTTY_DEFAULT: JttyOpts = { rxHz: 1500, txHz: 1500, ftol: 20, txOnCall: false, lowerCase: false };
/** The Rx and Tx frequencies' range here (tone 0): the encoder's 200–2900 Hz (WSJT-X's goes to 5000, past an HL2 passband). */
export const JTTY_HZ: [number, number] = [200, 2900];
/** WSJT-X's tolerance steps (JTTY_FTol). */
export const JTTY_FTOLS = [2, 5, 10, 20, 50, 100, 150, 200, 250, 300, 350, 400, 450, 500];
/** WSJT-X's JTTY dials, Hz (USB): models/FrequencyList.cpp's Modes::JTTY, every region (none on 60 m); the HL2's
 * range (to 6 m; 2 m through a transverter). And 7.090 on 40 m, beside WSJT-X's 7.078: where JTTY is skimmed and
 * called on 40 m now, as on 20, 15 and 10 m (.090). */
export const JTTY_DIALS = [1.839e6, 3.572e6, 7.078e6, 7.09e6, 10.14e6, 14.09e6, 18.104e6, 21.09e6, 24.92e6, 28.09e6, 50.16e6, 144.16e6];

/** A JTTY dial's name in the Decode menu: its band ("40", "6", "2"), or its MHz ("7.090") for a band's second. */
export function jttyDialName(hz: number): string {
  const band = (h: number) => (h >= 50e6 ? (h >= 144e6 ? '2' : '6') : bandOf(h).replace(' m', ''));
  const first = JTTY_DIALS.find((h) => band(h) === band(hz));
  return first === undefined || first === hz ? band(hz) : (hz / 1e6).toFixed(3);
}

export const JS8_DEFAULT: Js8Opts = { speed: 'normal', listen: ['slow', 'normal', 'fast', 'turbo'], txHz: 1500 };
/** Where it may send, the lowest tone, Hz: the encoder's range. */
export const JS8_HZ: [number, number] = [300, 2800];
/** The usual JS8 dials, Hz (USB): JS8Call's defaults, 160 m to 2 m. (None on 60 m: its own have not settled.) */
export const JS8_DIALS = [1.8435e6, 3.578e6, 7.078e6, 10.13e6, 14.078e6, 18.104e6, 21.078e6, 24.922e6, 28.078e6, 50.318e6, 144.178e6];

export const RTTY_DEFAULT: RttyOpts = { baud: 45.45, shift: 170, markHz: 1585, polarity: 'auto', usos: true, afc: true };

/** WSPR's period: two minutes, from each even UTC minute. */
export const WSPR_PERIOD_MS = 120000;
/** Where WSJT-X decodes a WSPR period: half-symbol step 396 (396 × 3456 samples, 114.05 s). */
export const WSPR_DECODE_AT = 396 * 3456;
/** WSJT-X's WSPR dials, Hz (USB): 160 m to 10 m. The signals are 1400–1600 Hz above. */
export const WSPR_DIALS = [1.8366e6, 3.5686e6, 5.2872e6, 7.0386e6, 10.1387e6, 14.0956e6, 18.1046e6, 21.0946e6, 24.9246e6, 28.1246e6];

/** The WSPR dial the frequency is on (within 500 Hz), if any. */
export function onWsprDial(hz: number): number | null {
  return WSPR_DIALS.find((d) => Math.abs(d - hz) <= 500) ?? null;
}

/** FST4's half of a table by mode: `f(its period, s)` for each. */
const byPeriod = <T>(f: (p: Fst4Period) => T): Record<Fst4Mode, T> => ({ 'fst4-15': f(15), 'fst4-30': f(30), 'fst4-60': f(60), 'fst4-120': f(120), 'fst4-300': f(300) });

/** The mode, as a log and a spot have it. */
export const MODE_NAME: Record<FtMode, string> = { ft8: 'FT8', ft4: 'FT4', ft2: 'FT2', ...byPeriod(() => 'FST4') };

/** A period's length, ms. */
export const PERIOD_MS: Record<FtMode, number> = { ft8: 15000, ft4: 7500, ft2: 3750, ...byPeriod((p) => p * 1000) };
/** How long back "lately" goes in a mode, ms: two minutes, or four periods. */
export const recentMs = (m: FtMode): number => Math.max(120_000, 4 * PERIOD_MS[m]);
/** FST4's and FST4W's decode points, in WSJT-X's half-symbol steps (3456 samples at 12 kHz), by the period. */
const FST4_STEPS: Record<Fst4Period | Fst4wPeriod, number> = { 15: 39, 30: 85, 60: 187, 120: 387, 300: 1003, 900: 3107, 1800: 6232 };
const FST4_AT = byPeriod((p) => FST4_STEPS[p] * 3456);

/** Where in its period WSJT-X decodes, in samples at 12 kHz: FT8 at half-symbol step 50 (14.4 s; its early passes at
 * 41 and 47 look only at their own first 41 and 47 steps, so they decode the same then), FT4 at 21 (6.05 s). Steps of
 * 3456 samples (half of symspec's 6912). */
export const DECODE_AT: Record<Exclude<FtMode, 'ft2'>, number> = { ft8: 50 * 3456, ft4: 21 * 3456, ...FST4_AT };
/** Where the decoder window decodes, the one that transmits: FT8 at step 47 (13.5 s, WSJT-X's early pass: after every
 * signal starting by 0.9 s into the period has ended, 0.5 s + 12.64 s); at 50 its decodes would arrive after my over
 * in the next period had started. FT4 and FST4 as above. FT2: its first window's end (ft2.ts). */
export const OPERATE_AT: Record<FtMode, number> = { ft8: 47 * 3456, ft4: 21 * 3456, ft2: 36_000, ...FST4_AT };

/** WSJT-X's FST4 dials, Hz (USB): 2200 m, 630 m and 160 m, where it's used; the contacts 600–1400 Hz above, under
 * WSPR's and FST4W's 1400–1600. */
const FST4_DIALS = [136e3, 474.2e3, 1.839e6];
/** WSJT-X's FST4W dials, Hz (USB): 2200 m to 10 m, the HL2's range (none on 60 m). The signals are 1400–1600 above. */
export const FST4W_DIALS = [136e3, 474.2e3, 1.8368e6, 3.5686e6, 7.0386e6, 10.1387e6, 14.0956e6, 18.1046e6, 21.0946e6, 24.9246e6, 28.1246e6];

/** The FST4W dial the frequency is on (within 500 Hz), if any. */
export const onFst4wDial = (hz: number): number | null => FST4W_DIALS.find((d) => Math.abs(d - hz) <= 500) ?? null;

/** Where an FST4W period is decoded, in samples at 12 kHz. */
export const fst4wDecodeAt = (p: Fst4wPeriod): number => FST4_STEPS[p] * 3456;

/** Where in its period an FT2 signal starts by the clock, ms (Decodium's; ft2.ts has its windows). */
export const FT2_START_MS = 300;

/** The usual dial frequencies, Hz (USB): 160 m to 10 m, the HL2's range; WSJT-X 3.3.0-beta13's defaults
 * (models/FrequencyList.cpp, all regions; 60 m provisional in both). */
export const DIALS: Record<FtMode, number[]> = {
  ft8: [1.84e6, 3.573e6, 5.357e6, 7.074e6, 10.136e6, 14.074e6, 18.1e6, 21.074e6, 24.915e6, 28.074e6],
  ft4: [3.575e6, 5.357e6, 7.0475e6, 10.14e6, 14.08e6, 18.104e6, 21.14e6, 24.919e6, 28.18e6],
  // (Decodium 1.0.1053's FrequencyList.cpp)
  ft2: [1.843e6, 3.568e6, 5.36e6, 7.062e6, 10.144e6, 14.084e6, 18.108e6, 21.144e6, 24.923e6, 28.184e6],
  ...byPeriod(() => FST4_DIALS),
};

/** A dial's band, as a short name: "20 m". */
export function bandOf(hz: number): string {
  const m = [160, 80, 60, 40, 30, 20, 17, 15, 12, 10];
  const lo = [1.8e6, 3.5e6, 5.25e6, 7e6, 10.1e6, 14e6, 18.068e6, 21e6, 24.89e6, 28e6];
  for (let i = lo.length - 1; i >= 0; i--) if (hz >= lo[i]!) return `${m[i]} m`;
  return '';
}

/** bandOf, with 2200 m and 630 m (FST4's and FST4W's). */
export const bandName = (hz: number): string => (hz >= 1.8e6 ? bandOf(hz) : hz >= 472e3 && hz < 479e3 ? '630 m' : hz >= 135.7e3 && hz < 137.8e3 ? '2200 m' : '');

/** The audio the decoder searches (Hz above the dial), and so the passband it wants. */
export const SEARCH: [number, number] = [100, 3200];
/** FT2's: from Decodium's 200 Hz. */
export const FT2_SEARCH: [number, number] = [200, 3200];

/** Where FST4 is looked for (the signals' lowest tones, Hz), the QSO's Rx frequency `rxHz` in it. */
export function fst4Search(_mode: Fst4Mode, _rxHz: number): [number, number] {
  return [300, 2700];
}
/** FST4W's: the WSPR band, 1400–1600 Hz above the dial. */
export const FST4W_RX_HZ = 1500;
export const FST4W_TOL_HZ = 100;

export function ftSpec(mode: FtMode): FtSpec {
  return { kind: 'ft', opts: { mode, depth: 3 }, lossless: true };
}

export function fst4wSpec(period: Fst4wPeriod = 120): Fst4wSpec {
  return { kind: 'fst4w', opts: { period, depth: 3 }, lossless: true };
}

export function wsprSpec(): WsprSpec {
  return { kind: 'wspr', opts: { depth: 3 }, lossless: true };
}

export function cwSpec(): CwSpec {
  return { kind: 'cw', opts: {}, lossless: true };
}

export function rttySpec(): RttySpec {
  return { kind: 'rtty', opts: { ...RTTY_DEFAULT }, lossless: true };
}

/** RTTY options as kept, made sane. */
export function cleanRtty(v: unknown): RttyOpts {
  const o = (v ?? {}) as Partial<RttyOpts>;
  const d = RTTY_DEFAULT;
  const near = (x: unknown, set: number[], dflt: number) => set.find((s) => Math.abs(s - Number(x)) < 0.01) ?? dflt;
  const mark = Number(o.markHz);
  return {
    baud: near(o.baud, RTTY_BAUDS, d.baud),
    shift: near(o.shift, RTTY_SHIFTS, d.shift),
    markHz: Number.isFinite(mark) ? Math.min(2900, Math.max(300, Math.round(mark * 10) / 10)) : d.markHz,
    polarity: o.polarity === 'normal' || o.polarity === 'reverse' ? o.polarity : 'auto',
    usos: typeof o.usos === 'boolean' ? o.usos : d.usos,
    afc: typeof o.afc === 'boolean' ? o.afc : d.afc,
  };
}

export function jttySpec(): JttySpec {
  return { kind: 'jtty', opts: { ...JTTY_DEFAULT }, lossless: true };
}

/** JTTY options as kept, made sane. */
export function cleanJtty(v: unknown): JttyOpts {
  const o = (v ?? {}) as Partial<JttyOpts>;
  const d = JTTY_DEFAULT;
  const hz = (x: unknown, dflt: number) => (Number.isFinite(Number(x)) && x !== null && x !== '' ? Math.min(JTTY_HZ[1], Math.max(JTTY_HZ[0], Math.round(Number(x)))) : dflt);
  return {
    rxHz: hz(o.rxHz, d.rxHz),
    txHz: hz(o.txHz, d.txHz),
    ftol: JTTY_FTOLS.includes(Number(o.ftol)) ? Number(o.ftol) : d.ftol,
    txOnCall: typeof o.txOnCall === 'boolean' ? o.txOnCall : d.txOnCall,
    lowerCase: typeof o.lowerCase === 'boolean' ? o.lowerCase : d.lowerCase,
  };
}

export function sstvSpec(): SstvSpec {
  return { kind: 'sstv', opts: { ...SSTV_DEFAULT }, lossless: true };
}

/** SSTV options as kept, made sane. */
export function cleanSstv(v: unknown): SstvOpts {
  const o = (v ?? {}) as Partial<SstvOpts>;
  const mode = (x: unknown) => (typeof x === 'string' && SSTV_MODES.includes(x) ? x : null);
  return { force: mode(o.force) ?? '', nr: typeof o.nr === 'boolean' ? o.nr : SSTV_DEFAULT.nr, txMode: mode(o.txMode) ?? SSTV_DEFAULT.txMode, tpl: typeof o.tpl === 'string' ? o.tpl.slice(0, 64) : '' };
}

export function pskSpec(): PskSpec {
  return { kind: 'psk', opts: { ...PSK_DEFAULT }, lossless: true };
}

/** PSK options as kept, made sane. */
export function cleanPsk(v: unknown): PskOpts {
  const o = (v ?? {}) as Partial<PskOpts>;
  const d = PSK_DEFAULT;
  const hz = typeof o.hz === 'number' && Number.isFinite(o.hz) ? o.hz : d.hz;
  return {
    mode: PSK_MODES.find((m) => m === o.mode) ?? d.mode,
    hz: Math.min(PSK_HZ[1], Math.max(PSK_HZ[0], Math.round(hz * 10) / 10)),
    sense: o.sense === 'normal' || o.sense === 'reverse' ? o.sense : 'auto',
    afc: typeof o.afc === 'boolean' ? o.afc : d.afc,
    squelch: o.squelch === 'open' || o.squelch === 'tight' ? o.squelch : 'normal',
  };
}

export function js8Spec(): Js8Spec {
  return { kind: 'js8', opts: { ...JS8_DEFAULT, listen: [...JS8_DEFAULT.listen] }, lossless: true };
}

/** JS8 options as kept, made sane: what's sent at is listened to as well. */
export function cleanJs8(v: unknown): Js8Opts {
  const o = (v ?? {}) as Partial<Js8Opts>;
  const d = JS8_DEFAULT;
  const speed = isSpeed(o.speed) ? o.speed : d.speed;
  const listen = Array.isArray(o.listen) ? o.listen : d.listen;
  const hz = typeof o.txHz === 'number' && Number.isFinite(o.txHz) ? Math.min(JS8_HZ[1], Math.max(JS8_HZ[0], Math.round(o.txHz))) : d.txHz;
  return { speed, listen: SPEED_IDS.filter((s) => s === speed || listen.includes(s)), txHz: hz };
}

/** The receiver whose packet decoder transmits (null: none). */
export function packetTx(decoders: Record<number, DecoderSpec>): number | null {
  const e = Object.entries(decoders).find(([, s]) => s.kind === 'packet' && s.tx);
  return e ? Number(e[0]) : null;
}

/** A decoder coming back beside those there: one packet decoder transmits, so not this one if another already does. */
export function besides(s: DecoderSpec, there: Record<number, DecoderSpec>): DecoderSpec {
  if (s.kind !== 'packet' || !s.tx || packetTx(there) === null) return s;
  const { tx: _, ...rest } = s;
  return rest;
}

export function packetSpec(opts: PacketOpts = PACKET_DEFAULT): PacketSpec {
  return { kind: 'packet', opts: { ...opts }, lossless: true };
}

/** A decoder's mode as the menus name it (which of FST4's periods, or of PSK's modes, is its own window's choice). */
export type AnyMode = 'ft8' | 'ft4' | 'ft2' | 'fst4' | 'fst4w' | 'wspr' | 'cw' | 'rtty' | 'sstv' | 'jtty' | 'psk' | 'js8' | 'packet';

export function modeOf(s: DecoderSpec): AnyMode {
  return s.kind !== 'ft' ? s.kind : isFst4(s.opts.mode) ? 'fst4' : s.opts.mode;
}

/** The spec for a mode (a new decoder's); FST4 and FST4W with the period last used. */
export function specFor(m: AnyMode, periods: { fst4: Fst4Period; fst4w: Fst4wPeriod } = { fst4: 60, fst4w: 120 }): DecoderSpec {
  if (m === 'fst4') return ftSpec(`fst4-${periods.fst4}`);
  if (m === 'fst4w') return fst4wSpec(periods.fst4w);
  return m === 'wspr' ? wsprSpec() : m === 'cw' ? cwSpec() : m === 'rtty' ? rttySpec() : m === 'sstv' ? sstvSpec() : m === 'jtty' ? jttySpec() : m === 'psk' ? pskSpec() : m === 'js8' ? js8Spec() : m === 'packet' ? packetSpec() : ftSpec(m);
}

/** What a decoder's name is on a button: FT8, FT4, FST4, WSPR, FST4W, CW, RTTY, SSTV, JTTY, PSK31 (PSK63, QPSK31), JS8, Packet. */
export function label(s: DecoderSpec): string {
  return s.kind === 'ft' ? MODE_NAME[s.opts.mode] : s.kind === 'wspr' ? 'WSPR' : s.kind === 'fst4w' ? 'FST4W' : s.kind === 'rtty' ? 'RTTY' : s.kind === 'sstv' ? 'SSTV' : s.kind === 'jtty' ? 'JTTY' : s.kind === 'psk' ? PSK_NAME[s.opts.mode] : s.kind === 'js8' ? 'JS8' : s.kind === 'packet' ? 'Packet' : 'CW';
}

export function clean(v: unknown): DecoderSpec | null {
  const s = v as Partial<Common & { kind: string; opts: unknown }> | null;
  if (!s || typeof s !== 'object' || (s.kind !== 'ft' && s.kind !== 'wspr' && s.kind !== 'fst4w' && s.kind !== 'cw' && s.kind !== 'rtty' && s.kind !== 'sstv' && s.kind !== 'jtty' && s.kind !== 'psk' && s.kind !== 'js8' && s.kind !== 'packet')) return null;
  const o = (s.opts ?? {}) as Partial<FtOpts>;
  const depth = Number.isInteger(o.depth) ? Math.max(1, Math.min(3, o.depth as number)) : 3;
  const win = cleanWin(s.win);
  const rest = {
    lossless: s.lossless !== false,
    ...(win ? { win } : {}),
    ...(s.shown === true ? { shown: true } : {}),
    ...(s.muted === true ? { muted: true as const } : {}),
    ...(s.noPsk === true && (s.kind === 'ft' || s.kind === 'wspr' || s.kind === 'fst4w' || s.kind === 'jtty' || s.kind === 'js8') ? { noPsk: true as const } : {}),
    ...(s.noWsprnet === true && (s.kind === 'wspr' || s.kind === 'fst4w') ? { noWsprnet: true as const } : {}),
  };
  if (s.kind === 'wspr') return { kind: 'wspr', opts: { depth }, ...rest };
  if (s.kind === 'fst4w') {
    const period = FST4W_PERIODS.find((p) => p === (s.opts as Partial<Fst4wOpts> | undefined)?.period) ?? 120;
    return { kind: 'fst4w', opts: { period, depth }, ...rest };
  }
  if (s.kind === 'cw') return { kind: 'cw', opts: {}, ...rest };
  if (s.kind === 'rtty') return { kind: 'rtty', opts: cleanRtty(s.opts), ...rest };
  if (s.kind === 'sstv') return { kind: 'sstv', opts: cleanSstv(s.opts), ...rest };
  if (s.kind === 'jtty') return { kind: 'jtty', opts: cleanJtty(s.opts), ...rest };
  if (s.kind === 'psk') return { kind: 'psk', opts: cleanPsk(s.opts), ...rest };
  if (s.kind === 'js8') return { kind: 'js8', opts: cleanJs8(s.opts), ...rest };
  if (s.kind === 'packet') return { kind: 'packet', opts: cleanPacket(s.opts), ...rest, ...((s as { tx?: unknown }).tx === true ? { tx: true as const } : {}) };
  const mode: FtMode = o.mode === 'ft4' || o.mode === 'ft2' || isFst4(String(o.mode)) ? (o.mode as FtMode) : 'ft8';
  return { kind: 'ft', opts: { mode, depth }, ...rest };
}

/** The audio a receiver is subscribed with: the global choice, or PCM at the decoder's rate when it wants it
 * lossless and the global choice is lossy (a higher PCM rate is kept). The G3RUH modems read nothing but 48 kHz PCM. */
export function codecFor(global: string, spec: DecoderSpec | undefined): string {
  if (spec && rateOf(spec) > 12000) return `pcm${rateOf(spec) / 1000}`;
  if (!spec?.lossless || global !== 'opus') return global;
  return `pcm${rateOf(spec) / 1000}`;
}

/** The dial of this mode the frequency is on (within 500 Hz), if any. */
export function onDial(mode: FtMode, hz: number): number | null {
  return DIALS[mode].find((d) => Math.abs(d - hz) <= 500) ?? null;
}
