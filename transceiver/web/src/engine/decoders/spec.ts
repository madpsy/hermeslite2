// What a receiver's decoder is: its kind, its options, whether its audio comes lossless, and its window (where it
// was, whether it was open). Kept with the receiver (engine/kept.ts) and restored with it. One per receiver.
//
// A kind says what it decodes from (its rate) and what it can transmit, so the transmit side (plans: slots at a set
// UTC time for FT8 / FT4; live audio for keyboard modes) can be added without changing what's kept.

import { cleanWin, type WinGeom } from '../panes';

export type FtMode = 'ft8' | 'ft4';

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
  /** This decoder's spots not to PSK Reporter / WSPRnet (WSPR), though the session reports: kept only when set. */
  noPsk?: true;
  noWsprnet?: true;
  /** It muted its receiver (engine/decmute.ts): the sound comes back when it stops. */
  muted?: true;
}

export type FtSpec = Common & { kind: 'ft'; opts: FtOpts };
export type WsprSpec = Common & { kind: 'wspr'; opts: WsprOpts };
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
export type DecoderSpec = FtSpec | WsprSpec | CwSpec | RttySpec | SstvSpec | JttySpec;

export interface KindInfo {
  name: string;
  /** The audio it decodes, Hz (mono). */
  rate: number;
  /** What it can transmit (none yet): a whole transmission at a set time, or live audio. */
  tx: { slots: boolean; live: boolean };
}

export const KINDS: Record<DecoderSpec['kind'], KindInfo> = {
  ft: { name: 'FT8 / FT4', rate: 12000, tx: { slots: true, live: false } },
  wspr: { name: 'WSPR', rate: 12000, tx: { slots: true, live: false } },
  cw: { name: 'CW', rate: 12000, tx: { slots: false, live: true } },
  rtty: { name: 'RTTY', rate: 12000, tx: { slots: false, live: true } },
  sstv: { name: 'SSTV', rate: 12000, tx: { slots: false, live: false } },
  jtty: { name: 'JTTY', rate: 12000, tx: { slots: false, live: true } },
};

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

export const MODE_NAME: Record<FtMode, string> = { ft8: 'FT8', ft4: 'FT4' };

/** A period's length, ms. */
export const PERIOD_MS: Record<FtMode, number> = { ft8: 15000, ft4: 7500 };
/** Where in its period WSJT-X decodes, in samples at 12 kHz: FT8 at half-symbol step 50 (14.4 s; its early passes at
 * 41 and 47 look only at their own first 41 and 47 steps, so they decode the same then), FT4 at 21 (6.05 s). Steps of
 * 3456 samples (half of symspec's 6912). */
export const DECODE_AT: Record<FtMode, number> = { ft8: 50 * 3456, ft4: 21 * 3456 };
/** Where the decoder window decodes, the one that transmits: FT8 at step 47 (13.5 s, WSJT-X's early pass: after every
 * signal starting by 0.9 s into the period has ended, 0.5 s + 12.64 s); at 50 its decodes would arrive after my over
 * in the next period had started. FT4 as above. */
export const OPERATE_AT: Record<FtMode, number> = { ft8: 47 * 3456, ft4: 21 * 3456 };

/** The usual dial frequencies, Hz (USB): 160 m to 10 m, the HL2's range; WSJT-X 3.3.0-beta13's defaults
 * (models/FrequencyList.cpp, all regions; 60 m provisional in both). */
export const DIALS: Record<FtMode, number[]> = {
  ft8: [1.84e6, 3.573e6, 5.357e6, 7.074e6, 10.136e6, 14.074e6, 18.1e6, 21.074e6, 24.915e6, 28.074e6],
  ft4: [3.575e6, 5.357e6, 7.0475e6, 10.14e6, 14.08e6, 18.104e6, 21.14e6, 24.919e6, 28.18e6],
};

/** A dial's band, as a short name: "20 m". */
export function bandOf(hz: number): string {
  const m = [160, 80, 60, 40, 30, 20, 17, 15, 12, 10];
  const lo = [1.8e6, 3.5e6, 5.25e6, 7e6, 10.1e6, 14e6, 18.068e6, 21e6, 24.89e6, 28e6];
  for (let i = lo.length - 1; i >= 0; i--) if (hz >= lo[i]!) return `${m[i]} m`;
  return '';
}

/** The audio the decoder searches (Hz above the dial), and so the passband it wants. */
export const SEARCH: [number, number] = [100, 3200];

export function ftSpec(mode: FtMode): FtSpec {
  return { kind: 'ft', opts: { mode, depth: 3 }, lossless: true };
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

/** A decoder's mode as the menus name it: 'ft8', 'ft4', 'wspr', 'cw', 'rtty', 'sstv' or 'jtty'. */
export type AnyMode = FtMode | 'wspr' | 'cw' | 'rtty' | 'sstv' | 'jtty';

export function modeOf(s: DecoderSpec): AnyMode {
  return s.kind === 'ft' ? s.opts.mode : s.kind;
}

/** The spec for a mode (a new decoder's). */
export function specFor(m: AnyMode): DecoderSpec {
  return m === 'wspr' ? wsprSpec() : m === 'cw' ? cwSpec() : m === 'rtty' ? rttySpec() : m === 'sstv' ? sstvSpec() : m === 'jtty' ? jttySpec() : ftSpec(m);
}

/** What a decoder's name is on a button: FT8, FT4, WSPR, CW, RTTY, SSTV, JTTY. */
export function label(s: DecoderSpec): string {
  return s.kind === 'ft' ? MODE_NAME[s.opts.mode] : s.kind === 'wspr' ? 'WSPR' : s.kind === 'rtty' ? 'RTTY' : s.kind === 'sstv' ? 'SSTV' : s.kind === 'jtty' ? 'JTTY' : 'CW';
}

export function clean(v: unknown): DecoderSpec | null {
  const s = v as Partial<Common & { kind: string; opts: unknown }> | null;
  if (!s || typeof s !== 'object' || (s.kind !== 'ft' && s.kind !== 'wspr' && s.kind !== 'cw' && s.kind !== 'rtty' && s.kind !== 'sstv' && s.kind !== 'jtty')) return null;
  const o = (s.opts ?? {}) as Partial<FtOpts>;
  const depth = Number.isInteger(o.depth) ? Math.max(1, Math.min(3, o.depth as number)) : 3;
  const win = cleanWin(s.win);
  const rest = {
    lossless: s.lossless !== false,
    ...(win ? { win } : {}),
    ...(s.shown === true ? { shown: true } : {}),
    ...(s.muted === true ? { muted: true as const } : {}),
    ...(s.noPsk === true && (s.kind === 'ft' || s.kind === 'wspr' || s.kind === 'jtty') ? { noPsk: true as const } : {}),
    ...(s.noWsprnet === true && s.kind === 'wspr' ? { noWsprnet: true as const } : {}),
  };
  if (s.kind === 'wspr') return { kind: 'wspr', opts: { depth }, ...rest };
  if (s.kind === 'cw') return { kind: 'cw', opts: {}, ...rest };
  if (s.kind === 'rtty') return { kind: 'rtty', opts: cleanRtty(s.opts), ...rest };
  if (s.kind === 'sstv') return { kind: 'sstv', opts: cleanSstv(s.opts), ...rest };
  if (s.kind === 'jtty') return { kind: 'jtty', opts: cleanJtty(s.opts), ...rest };
  const mode: FtMode = o.mode === 'ft4' ? 'ft4' : 'ft8';
  return { kind: 'ft', opts: { mode, depth }, ...rest };
}

/** The audio a receiver is subscribed with: the global choice, or PCM at the decoder's rate when it wants it
 * lossless and the global choice is lossy (a higher PCM rate is kept). */
export function codecFor(global: string, spec: DecoderSpec | undefined): string {
  if (!spec?.lossless || global !== 'opus') return global;
  return `pcm${KINDS[spec.kind].rate / 1000}`;
}

/** The dial of this mode the frequency is on (within 500 Hz), if any. */
export function onDial(mode: FtMode, hz: number): number | null {
  return DIALS[mode].find((d) => Math.abs(d - hz) <= 500) ?? null;
}
