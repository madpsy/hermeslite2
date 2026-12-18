// The TM-2's settings (what its knobs and keys do, its backlight's colours) and what its LCD, LEDs and backlight show: a function of the transceiver's state now, its settings and the
// driver's own (each small knob's page, a popup, the blink), so it's tested without a page or a device.
//
//   Receiving:    RX ▮▮▮▯▯…  −107 dBm  USB      the S-meter bar and its printed scale, the level, the mode
//                 VFO A     14.074.000 Hz       the receiver (A/B), the frequency, the digit the step moves underlined
//                 [E1] VOL          [E2] HIGH   what each small knob does now
//   Transmitting: TX ▮▮▮▮▮…    5.0 W  DRV       the bar and digits forward power (W), SWR, ALC or compression in turn
//                                              (the main display's popup says which); in split, the TX frequency
//
// The receive segments are the ones Tmate2_C uses on a unit; the transmit ones (tx, drv, w, mw_w/mw_m, xit) are only
// ELAD's names in its bitfields: nobody here has seen them lit, so what they draw is a guess until a TM-2 shows it.

import * as F from './tm2';
import { type Bound, migrate } from './catalogue';

/** Each small knob's pages, stepped by a tap on its push; ELAD's own E1 (volume, squelch, NR, NB, auto notch) and E2
 * (the filter: high, low, shift), with the transmitter's after them. Each page is a catalogue entry. */
export const E1_PAGES = [
  { id: 'vol', fn: 'audio.volume', label: 'VOL', seg: 'vol' },
  { id: 'sql', fn: 'rx.squelch', label: 'SQL', seg: 'sql' },
  { id: 'nr', fn: 'rx.nrlevel', label: 'NR', seg: 'nr' },
  { id: 'nb', fn: 'rx.nblevel', label: 'NB', seg: 'nb' },
  { id: 'rfg', fn: 'rx.rfgain', label: 'RFG', seg: 'rfg' },
  { id: 'drv', fn: 'tx.drive', label: 'DRV', seg: 'drv' },
  { id: 'mic', fn: 'tx.micgain', label: 'MIC', seg: '' },
  { id: 'cmp', fn: 'tx.compthr', label: 'CMP', seg: '' },
  { id: 'mon', fn: 'tx.monlevel', label: 'MON', seg: '' },
] as const;
export const E2_PAGES = [
  { id: 'high', fn: 'rx.high', label: 'HI', seg: 'high' },
  { id: 'low', fn: 'rx.low', label: 'LO', seg: 'low' },
  { id: 'shift', fn: 'rx.shift', label: 'SH', seg: 'shift' },
  { id: 'rit', fn: 'rx.rit', label: 'RIT', seg: 'rit' },
  { id: 'xit', fn: 'tx.xit', label: 'XIT', seg: 'xit' },
  { id: 'wpm', fn: 'cw.wpm', label: 'WPM', seg: '' },
  { id: 'vox', fn: 'tx.voxthr', label: 'VOX', seg: '' },
] as const;
export type Page = { id: string; fn: string; label: string; seg: string };
const PAGE_SEGS = ['vol', 'sql', 'nr', 'nb', 'rfg', 'drv', 'high', 'low', 'shift', 'rit', 'xit'];

/** Mode -> the LCD's annunciators (the proto's mode names; data modes light DIG). */
export const MODE_FIELDS: Record<string, string[]> = {
  LSB: ['lsb'],
  USB: ['usb'],
  AM: ['am'],
  SAM: ['sam'],
  FM: ['fm'],
  CWL: ['cw', 'cw_minus'],
  CWU: ['cw', 'cw_plus'],
  DIGL: ['dig', 'dig_minus'],
  DIGU: ['dig', 'dig_plus'],
  // (FreeDV's digital voice, on USB)
  RADE: ['dig', 'dig_plus'],
};
const ALL_MODE_FIELDS = ['lsb', 'usb', 'am', 'sam', 'dsb', 'fm', 'w_fm', 'cw', 'cw_minus', 'cw_plus', 'drm', 'dig', 'dig_plus', 'dig_minus', 'stereo'];

/** The main knob's own acceleration (counts a click, slow to fast; a count is one tuning step here). */
export const ACCEL: Record<string, [number, number, number]> = { off: [1, 1, 1], mild: [1, 2, 5], strong: [1, 5, 25] };
const TRANS12 = 32;
const TRANS23 = 64;
const TRANS_TIME = 10;

export type Colour = 'off' | 'white' | 'green' | 'red' | 'amber' | 'blue' | 'cyan' | 'magenta';
export const COLOURS: Record<Colour, [number, number, number]> = {
  off: [0, 0, 0],
  white: [255, 255, 255],
  green: [0, 255, 40],
  red: [255, 0, 0],
  amber: [255, 120, 0],
  blue: [0, 60, 255],
  cyan: [0, 220, 255],
  magenta: [255, 0, 200],
};
export const COLOUR_NAMES = Object.keys(COLOURS) as Colour[];

export type Readout = 'dbm' | 'snr' | 'off';

export interface Settings {
  /** The backlight receiving, transmitting, warning (SWR over the limit, an amplifier's fault) and tuning (TUNE). */
  rx: Colour;
  tx: Colour;
  warn: Colour;
  tune: Colour;
  contrast: number;
  readout: Readout;
  /** SWR from which the backlight warns. */
  swrWarn: number;
  /** Dim while the radio's link is down. */
  dimWhenDown: boolean;
  accel: 'off' | 'mild' | 'strong';
  /** A click the moment a press becomes a hold. */
  clickOnHold: boolean;
  /** The pages each small knob steps through (ids from E1_PAGES / E2_PAGES), in order. */
  e1: string[];
  e2: string[];
  /** The main knob (the frequency by default), its push and hold; F1–F6 tapped and held (600 ms); E1's and E2's
   * holds (a tap steps the knob's page). */
  dial: Bound;
  invert: boolean;
  main: Bound | null;
  mainHold: Bound | null;
  f: (Bound | null)[];
  fHold: (Bound | null)[];
  e1Hold: Bound | null;
  e2Hold: Bound | null;
}

export const DEFAULTS: Settings = {
  rx: 'green',
  tx: 'red',
  warn: 'amber',
  tune: 'blue',
  contrast: 0,
  readout: 'dbm',
  swrWarn: 2.5,
  dimWhenDown: true,
  accel: 'mild',
  clickOnHold: true,
  e1: ['vol', 'sql', 'nr', 'drv', 'mic'],
  e2: ['high', 'low', 'shift', 'rit', 'wpm'],
  dial: { fn: 'tune.vfo', map: { m: 'adjust' } },
  invert: false,
  main: { fn: 'step.up', map: { m: 'press' } },
  mainHold: { fn: 'step.down', map: { m: 'press' } },
  f: [
    { fn: 'mode.next', map: { m: 'press' } },
    { fn: 'band.down', map: { m: 'press' } },
    { fn: 'band.up', map: { m: 'press' } },
    { fn: 'split', map: { m: 'toggle' } },
    { fn: 'nr', map: { m: 'toggle' } },
    { fn: 'rx.lock', map: { m: 'toggle' } },
  ],
  fHold: [{ fn: 'mode.prev', map: { m: 'press' } }, null, null, { fn: 'vfo.swap', map: { m: 'press' } }, { fn: 'anf', map: { m: 'toggle' } }, null],
  e1Hold: { fn: 'mute', map: { m: 'toggle' } },
  e2Hold: { fn: 'rit.toggle', map: { m: 'toggle' } },
};

export function clean(raw: unknown): Settings {
  const o = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>;
  const col = (v: unknown, d: Colour): Colour => (typeof v === 'string' && v in COLOURS ? (v as Colour) : d);
  const pages = (v: unknown, all: readonly Page[], d: string[]) => {
    const l = Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string' && all.some((p) => p.id === x)) : [];
    return l.length ? [...new Set(l)] : d;
  };
  const btn = (v: unknown, d: Bound | null) => (v === null ? null : v === undefined ? d : (migrate(v, 'button') ?? d));
  const num = (v: unknown, lo: number, hi: number, d: number) => (typeof v === 'number' && Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : d);
  return {
    rx: col(o.rx, DEFAULTS.rx),
    tx: col(o.tx, DEFAULTS.tx),
    warn: col(o.warn, DEFAULTS.warn),
    tune: col(o.tune, DEFAULTS.tune),
    contrast: Math.round(num(o.contrast, 0, 255, 0)),
    readout: o.readout === 'snr' || o.readout === 'off' ? o.readout : 'dbm',
    swrWarn: num(o.swrWarn, 1.2, 10, DEFAULTS.swrWarn),
    dimWhenDown: o.dimWhenDown !== false,
    accel: o.accel === 'off' || o.accel === 'strong' ? o.accel : 'mild',
    clickOnHold: o.clickOnHold !== false,
    e1: pages(o.e1, E1_PAGES, DEFAULTS.e1),
    e2: pages(o.e2, E2_PAGES, DEFAULTS.e2),
    dial: (o.dial !== undefined && migrate(o.dial, 'knob')) || DEFAULTS.dial,
    invert: o.invert === true,
    main: btn(o.main, DEFAULTS.main),
    mainHold: btn(o.mainHold, DEFAULTS.mainHold),
    f: DEFAULTS.f.map((d, i) => btn(Array.isArray(o.f) ? o.f[i] : undefined, d)),
    fHold: DEFAULTS.fHold.map((d, i) => btn(Array.isArray(o.fHold) ? o.fHold[i] : undefined, d)),
    e1Hold: btn(o.e1Hold, DEFAULTS.e1Hold),
    e2Hold: btn(o.e2Hold, DEFAULTS.e2Hold),
  };
}

const KEY = 'hl2trx.tm2';
export function load(): Settings {
  try {
    return clean(JSON.parse(localStorage.getItem(KEY) ?? 'null'));
  } catch {
    return clean(null);
  }
}
export function save(s: Settings): void {
  localStorage.setItem(KEY, JSON.stringify(s));
}

export const pageOf = (which: 'e1' | 'e2', id: string): Page | undefined => (which === 'e1' ? E1_PAGES : E2_PAGES).find((p) => p.id === id);

/** The main-display digit (1 = units) the tuning step moves, for its underline (500 Hz: the hundreds). */
export function stepDigit(stepHz: number): number {
  if (!(stepHz >= 1)) return 0;
  return Math.min(9, Math.floor(Math.log10(stepHz) + 1e-9) + 1);
}

/** A name and a value in the nine places, the value right-aligned: "VOL    45". */
export function label(name: string, value: string | number): string {
  const v = String(value);
  return name + v.padStart(Math.max(1, 9 - name.length), ' ');
}

/** S-units on the bar's 15 segments (S1..S9, then +10..+60): segment n is S-unit n. */
export function bars(dbm: number, hz: number): number {
  const s9 = hz >= 30e6 ? -93 : -73;
  if (!Number.isFinite(dbm)) return 0;
  const s = dbm <= s9 ? 9 + (dbm - s9) / 6 : 9 + (dbm - s9) / 10;
  return Math.max(0, Math.min(15, Math.floor(s + 1e-9)));
}

/** Forward power on the bar: the full 15 at the radio's full output (5 W for an HL2 unless an amplifier says more). */
export function powerBars(w: number, fullW: number): number {
  if (!(w > 0) || !(fullW > 0)) return 0;
  return Math.max(1, Math.min(15, Math.round((15 * w) / fullW)));
}

export interface TxView {
  /** Forward power (W), SWR, ALC (dB of gain reduction) and the compressor's reduction (dB), as known. */
  fwdW: number | null;
  swr: number | null;
  alcDb?: number | null;
  compDb?: number | null;
  /** The drive now, dB (0 the most). */
  driveDb?: number | null;
  /** Full output for the power bar, W. */
  fullW: number;
  tune: boolean;
  /** The transmit frequency when it differs (split, XIT), Hz. */
  txHz?: number | null;
  /** An amplifier's fault or a warning. */
  warn?: boolean;
  /** What the digits show while keyed, in turn (the driver turns it every few seconds). */
  show?: 'power' | 'swr' | 'alc' | 'drive';
}

export interface View {
  /** The link to the radio is up. */
  up: boolean;
  hz: number | null;
  mode: string;
  stepHz: number;
  /** The signal at the antenna, dBm, and its SNR, dB (null: no reading). */
  dbm: number | null;
  snr: number | null;
  squelchOn: boolean;
  squelchOpen: boolean;
  muted: boolean;
  /** Tuning locked (TUNE LOCK). */
  locked: boolean;
  /** The receiver's letter (A, B, …). */
  vfo: string;
  nr: boolean;
  nb: boolean;
  anf: boolean;
  rit: boolean;
  xit: boolean;
  split: boolean;
  /** Keyed (or tuning): what the transmitter reports. */
  tx: TxView | null;
}

export interface Ui {
  e1: string;
  e2: string;
  /** Nine characters over the frequency for a moment (a knob's value, a key's change), or none. */
  popup?: string | null;
  blinkOn?: boolean;
  /** A held-down click. */
  click?: boolean;
}

const fmt1 = (v: number) => (v >= 10 ? String(Math.round(v)) : v.toFixed(1));

/** The digits keyed: forward power, SWR, ALC or drive (the main display names which, in the popup). */
export function txText(t: TxView): string {
  switch (t.show ?? 'power') {
    case 'swr':
      return label('SWR', t.swr == null ? '--' : t.swr.toFixed(1));
    case 'alc':
      return t.compDb != null ? label('CMP', Math.round(t.compDb)) : label('ALC', t.alcDb == null ? '--' : Math.round(t.alcDb));
    case 'drive':
      return label('DRV', t.driveDb == null ? '--' : Math.round(t.driveDb));
    default:
      return label(t.tune ? 'TUNE' : 'PWR', t.fwdW == null ? '--' : `${fmt1(t.fwdW)}W`);
  }
}

/** The backlight for this moment: TX (or tuning), a warning over it, RX; dimmed while the link is down. */
export function backlight(v: View, s: Settings): [number, number, number] {
  let c: Colour = s.rx;
  if (v.tx) {
    c = v.tx.tune ? s.tune : s.tx;
    if (v.tx.warn || (v.tx.swr != null && v.tx.swr >= s.swrWarn)) c = s.warn;
  }
  const rgb = COLOURS[c];
  return s.dimWhenDown && !v.up ? (rgb.map((x) => Math.round(x * 0.25)) as [number, number, number]) : rgb;
}

/** The frame for this moment. */
export function render(v: View, settings: Settings, ui: Ui): F.Frame {
  const f = F.newFrame();
  const s = settings;
  const blinkOn = ui.blinkOn !== false;
  const t = v.tx;
  // The main display: a popup; keyed in split, the TX frequency; else the frequency.
  const hz = t?.txHz ?? v.hz;
  if (ui.popup) F.displayMainText(f, ui.popup);
  else if (hz !== null && Number.isFinite(hz)) {
    F.displayMainNumber(f, hz);
    F.setField(f, 'hz', 1);
    const d = stepDigit(v.stepHz);
    if (d && !t) F.setField(f, `underline_${d}`, 1);
  } else F.displayMainText(f, '');
  for (const n of ALL_MODE_FIELDS) F.setField(f, n, 0);
  for (const n of MODE_FIELDS[v.mode] ?? []) F.setField(f, n, 1);
  F.setSmeterGraph(f, true);
  let digits = 1000;
  if (t) {
    // Keyed: the bar is power (W lit, S off); the digits SWR ×10 when it's shown, else watts.
    F.setSmeterS(f, false);
    F.setBars(f, t.fwdW == null ? 0 : powerBars(t.fwdW, t.fullW));
    const show = t.show ?? 'power';
    if (show === 'swr' && t.swr != null) digits = Math.round(t.swr * 10);
    else if (show === 'drive' && t.driveDb != null) digits = Math.round(t.driveDb);
    else if (show === 'alc' && (t.compDb ?? t.alcDb) != null) digits = Math.round((t.compDb ?? t.alcDb)!);
    else if (t.fwdW != null) digits = Math.round(t.fwdW);
    F.displaySmeterNumber(f, digits);
    F.setField(f, 'dbm', 0);
    F.setField(f, 'drv', show === 'drive' ? 1 : 0);
  } else {
    F.setSmeterS(f, true);
    const level = v.up && v.dbm !== null && Number.isFinite(v.dbm) ? v.dbm : null;
    F.setBars(f, level === null ? 0 : bars(level, v.hz ?? 0));
    if (v.up && s.readout === 'snr' && v.snr !== null && Number.isFinite(v.snr)) digits = v.snr;
    else if (v.up && s.readout === 'dbm' && level !== null) digits = level;
    F.displaySmeterNumber(f, digits);
    F.setField(f, 'dbm', s.readout === 'dbm' && digits !== 1000 ? 1 : 0);
  }
  F.setField(f, 'rx', !t && v.up && (!v.squelchOn || v.squelchOpen) ? 1 : 0);
  F.setField(f, 'tx', t ? 1 : 0);
  F.setField(f, 'err', v.up ? 0 : 1);
  F.setField(f, 'vfo', v.vfo ? 1 : 0);
  F.setField(f, 'a', v.vfo === 'A' ? 1 : 0);
  F.setField(f, 'b', v.vfo === 'B' ? 1 : 0);
  F.setField(f, 'nr2', v.nr ? 1 : 0);
  F.setField(f, 'nb2', v.nb ? 1 : 0);
  F.setField(f, 'an2', v.anf ? 1 : 0);
  // The small knobs: both boxes, each page's label where the LCD has one (RIT and XIT also light while on).
  F.setField(f, 'e1', 1);
  F.setField(f, 'e2', 1);
  for (const n of PAGE_SEGS) F.setField(f, n, 0);
  const p1 = pageOf('e1', ui.e1);
  const p2 = pageOf('e2', ui.e2);
  if (p1?.seg) F.setField(f, p1.seg, p1.id === 'vol' && v.muted && !blinkOn ? 0 : 1);
  if (p2?.seg) F.setField(f, p2.seg, 1);
  if (v.rit) F.setField(f, 'rit', 1);
  if (v.xit || v.split) F.setField(f, 'xit', 1);
  if (t && (t.show ?? 'power') === 'drive') F.setField(f, 'drv', 1);
  // LEDs: green in use (blinking while the link is down), red TUNE LOCK.
  F.setField(f, 'usb_led', v.up ? 1 : blinkOn ? 1 : 0);
  F.setField(f, 'lock_led', v.locked ? 1 : 0);
  F.setRgb(f, ...backlight(v, s));
  F.setField(f, 'contrast', s.contrast);
  F.setField(f, 'click', ui.click ? 1 : 0);
  const [a, b, c] = ACCEL[s.accel]!;
  F.encoderSetup(f, a, b, c, TRANS12, TRANS23, TRANS_TIME);
  return f;
}

/** The Display test's steps: each lights one group so an owner can see what each segment draws. */
export const TEST_GROUPS: { name: string; fields: string[]; text?: string; rgb?: [number, number, number] }[] = [
  { name: 'All segments', fields: Object.keys(F.FIELDS).filter((n) => F.FIELDS[n]![1] <= 4 && !n.startsWith('encoder') && n !== 'click' && n !== 'refresh'), text: '888888888' },
  { name: 'Main digits', fields: ['dot1', 'dot2', 'hz', 'k', 'mw_m', 'mw_w'], text: '123456789' },
  { name: 'Underlines', fields: Array.from({ length: 9 }, (_, i) => `underline_${i + 1}`) },
  { name: 'S-meter bar and scale', fields: [...F.BAR_FIELDS, 'smeter_line', 'smeter_1', 'smeter_3', 'smeter_5', 'smeter_7', 'smeter_9', 'smeter_10', 'smeter_20', 'smeter_40', 'smeter_60', 's', 'smeter_plus20', 'smeter_plus40', 'smeter_plus60', 'dbm', 'smeter_db_minus'] },
  { name: 'Modes', fields: ALL_MODE_FIELDS },
  { name: 'Status: RX, VFO A/B, ERR, LP', fields: ['rx', 'vfo', 'a', 'b', 'err', 'lp'] },
  { name: 'Transmit (never seen lit: TX, DRV, W, MW, XIT)', fields: ['tx', 'drv', 'w', 'mw_w', 'mw_m', 'xit'] },
  { name: 'E1 and E2 labels', fields: ['e1', 'e2', 'vol', 'sql', 'nr', 'nb', 'an', 'rfg', 'high', 'low', 'shift', 'rit'] },
  { name: 'NR2, NB2, AN2, ATT, PRE', fields: ['nr2', 'nb2', 'an2', 'att', 'att_1', 'att_2', 'pre', 'pre_1', 'pre_2'] },
  { name: 'LEDs', fields: ['usb_led', 'lock_led'] },
  ...(['red', 'green', 'blue', 'white', 'amber'] as Colour[]).map((c) => ({ name: `Backlight ${c}`, fields: [], rgb: COLOURS[c] })),
];

/** The frame for one Display test step. */
export function testFrame(i: number): F.Frame {
  const g = TEST_GROUPS[((i % TEST_GROUPS.length) + TEST_GROUPS.length) % TEST_GROUPS.length]!;
  const f = F.newFrame();
  for (const n of g.fields) F.setField(f, n, (1 << F.FIELDS[n]![1]) - 1);
  if (g.text && g.name !== 'All segments') F.displayMainText(f, g.text);
  F.setRgb(f, ...(g.rgb ?? COLOURS.white));
  return f;
}
