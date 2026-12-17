// The meter panel's needle meter: an S-meter on receive that swings to a transmit reading (power, SWR, ALC,
// compression or the mic) while keyed, as a rig's front-panel meter does. Its options, its scales, and the face's
// geometry; ui/MeterPanel.tsx draws it.

import { swrText } from './swr';
import { create } from 'zustand';
import type { TxStatus } from '../wire/gen/control_pb';
import { ampOut, powerScale, SWR_FULL, swrPos } from './meters';
import type { Pt } from './analog';

export type TxShow = 'pwr' | 'swr' | 'alc' | 'comp' | 'mic';
export const TX_SHOWS: TxShow[] = ['pwr', 'swr', 'alc', 'comp', 'mic'];
export type Speed = 'fast' | 'normal' | 'slow';
export type Face = 'dark' | 'lamp' | 'paper';

export interface MeterOpts {
  /** A second needle holding the peak for 2 s, then falling back. */
  peak: boolean;
  /** How fast the needle follows (its damping). */
  speed: Speed;
  face: Face;
  /** What the needle reads while transmitting. */
  tx: TxShow;
  /** The VFO's bar meter kept while this panel is shown. */
  vfoBar: boolean;
}

export const METER_DEFAULTS: MeterOpts = { peak: true, speed: 'normal', face: 'dark', tx: 'pwr', vfoBar: true };

/** Stored options made whole (anything missing or wrong: the default). */
export function cleanOpts(v: unknown): MeterOpts | undefined {
  if (!v || typeof v !== 'object') return undefined;
  const o = v as Record<string, unknown>;
  const pick = <T extends string>(x: unknown, all: readonly T[], def: T): T => (all.includes(x as T) ? (x as T) : def);
  return {
    peak: typeof o.peak === 'boolean' ? o.peak : METER_DEFAULTS.peak,
    speed: pick(o.speed, ['fast', 'normal', 'slow'] as const, METER_DEFAULTS.speed),
    face: pick(o.face, ['dark', 'lamp', 'paper'] as const, METER_DEFAULTS.face),
    tx: pick(o.tx, TX_SHOWS, METER_DEFAULTS.tx),
    vfoBar: typeof o.vfoBar === 'boolean' ? o.vfoBar : METER_DEFAULTS.vfoBar,
  };
}

/** The needle's movement time for each speed (ms). */
export const SPEED_MS: Record<Speed, number> = { fast: 60, normal: 160, slow: 420 };
/** How long the peak needle holds (ms), and how fast it then falls (scale per second). */
export const PEAK_HOLD_MS = 2000;
export const PEAK_FALL = 0.5;

/** The transmitter's latest status, for meters outside the transmit panel (set by it as each arrives). */
export const useTxNow = create<{ st: TxStatus | null }>(() => ({ st: null }));
export const setTxNow = (st: TxStatus | null) => useTxNow.setState({ st });

export interface Zone {
  from: number;
  to: number;
  level: 'warn' | 'alarm';
}

/** A transmit reading on the face: its scale's name, the needle's place (0..1), the reading, the scale's ticks
 *  and its warning zones. */
export interface TxScale {
  show: TxShow;
  name: string;
  frac: number;
  text: string;
  /** The reading without its unit (where room is short). */
  short: string;
  ticks: { at: number; label: string }[];
  zones: Zone[];
  /** A second needle (the radio's drive, under an amplifier's output): its place. */
  frac2?: number;
  /** What goes beside the reading (the drive and the gain). */
  sub?: string;
  /** Marks on the scale (the radio's own limit). */
  marks?: { at: number; title: string }[];
}

/** A linear amplifier in line (in Operate, or transmitting): its output, as it reads it or as estimated from its gain,
 *  its rated output and the most it should give. */
export interface AmpIn {
  w: number;
  ratedW: number;
  maxW: number;
  /** Estimated from the gain set (no link to read it). */
  est: boolean;
  model: string;
}

/** The low end of the twin-needle power scale (W). */
export const LOG_LO = 0.1;
/** The top of the twin-needle power scale: the first of these at or above the amplifier's most. */
const LOG_TOPS = [10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000];

/** Power on a log scale, LOG_LO to `top` W: its place (0..1). */
export function logAt(w: number, top: number): number {
  return w <= LOG_LO ? 0 : clamp01(Math.log10(w / LOG_LO) / Math.log10(top / LOG_LO));
}

/** Watts as the log scale labels them: .1, .5, 1, 5, 10, 500, 1k, 2k. */
export function wattLabel(w: number): string {
  return w >= 1000 ? `${+(w / 1000).toFixed(1)}k` : w < 1 ? `.${Math.round(w * 10)}` : String(+w.toFixed(1));
}

/** The twin-needle power scale: the amplifier's output (the needle) and the radio's drive (the second, shorter one)
 *  on one log scale, LOG_LO to past the amplifier's most; the gap between them is its gain. Its rated output to its
 *  most amber, past that red; the radio's own limit marked. */
export function twinPower(st: TxStatus | null | undefined, keyed: boolean, amp: AmpIn): TxScale {
  const live = keyed && !!st;
  const top = LOG_TOPS.find((t) => t >= amp.maxW) ?? LOG_TOPS.at(-1)!;
  const at = (w: number) => logAt(w, top);
  const drive = live ? (st?.fwdW ?? 0) : 0;
  const out = live ? amp.w : 0;
  // 1-2-5 in each decade: the decades labelled, the 5s and 2s where a decade is wide enough for them, and the top
  const decade = 1 / Math.log10(top / LOG_LO);
  const ticks: { at: number; label: string }[] = [];
  for (let d = LOG_LO; d < top * 1.001; d *= 10)
    for (const m of [1, 2, 5]) {
      const w = +(d * m).toPrecision(3);
      if (w > top * 1.001) break;
      const room = m === 1 || (m === 5 ? decade * Math.log10(2) >= 0.06 : decade * Math.log10(2) >= 0.09);
      ticks.push({ at: at(w), label: room || Math.abs(w - top) < 1e-9 ? wattLabel(w) : '' });
    }
  // (the top labelled: one just under it, too close, isn't)
  const n = ticks.length;
  if (n > 1 && ticks[n - 2]!.label && ticks[n - 1]!.at - ticks[n - 2]!.at < 0.06) ticks[n - 2]!.label = '';
  const gain = drive > 0.05 && out > drive ? 10 * Math.log10(out / drive) : null;
  const sign = amp.est ? '≈' : '';
  return {
    show: 'pwr',
    name: 'PO',
    frac: at(out),
    frac2: at(drive),
    text: `${sign}${out >= 10 ? Math.round(out) : fmtW(out)} W`,
    short: `${sign}${out >= 10 ? Math.round(out) : fmtW(out)}`,
    sub: `IN ${fmtW(drive)} W${gain !== null ? ` · +${gain.toFixed(1)} dB` : ''}`,
    ticks,
    zones: [
      { from: at(amp.ratedW), to: at(amp.maxW), level: 'warn' },
      { from: at(amp.maxW), to: 1, level: 'alarm' },
    ],
    marks: [{ at: at(st?.maxPowerW || 5), title: `The radio's limit, ${st?.maxPowerW || 5} W` }],
  };
}

/** An amplifier estimated from the gain set for it (no link): its output at the radio's power; its rated output as
 *  set (`ratedW`, 0 none: the radio's limit times the gain). */
export function estimatedAmp(st: TxStatus | null | undefined, gainDb: number, ratedW = 0): AmpIn {
  const full = ratedW > 0 ? ratedW : ampOut(st?.maxPowerW || 5, gainDb);
  return { w: ampOut(st?.fwdW ?? 0, gainDb), ratedW: full, maxW: full * 1.15, est: true, model: '' };
}

const fmtW = (w: number) => (w < 10 ? w.toFixed(2) : w.toFixed(1));
const clamp01 = (x: number) => Math.max(0, Math.min(1, x));

/** The transmit readings as the meter shows them (the same scales as the transmit meters; power on a square-root
 *  scale, as a needle meter reads it). Nothing keyed: each at rest. */
export function txScale(show: TxShow, st: TxStatus | null | undefined, keyed: boolean, amp?: AmpIn | null): TxScale {
  const live = keyed && !!st;
  switch (show) {
    case 'pwr': {
      if (amp) return twinPower(st, keyed, amp);
      const maxW = st?.maxPowerW || 5;
      const ps = powerScale(maxW);
      const w = live ? (st?.fwdW ?? 0) : 0;
      const at = (x: number) => Math.sqrt(clamp01(x / ps.full));
      return {
        show,
        name: 'PO',
        frac: at(w),
        text: `${fmtW(w)} W`,
        short: fmtW(w),
        ticks: ps.ticks.filter((t, i) => i % (ps.ticks.length > 7 ? 2 : 1) === 0 || t === ps.full).map((t) => ({ at: at(t), label: String(t) })),
        zones: [{ from: at(maxW), to: 1, level: 'warn' }],
      };
    }
    case 'swr': {
      const fwd = st?.fwdW ?? 0;
      const swr = live && st?.swr !== undefined && fwd > 0.05 ? st.swr : undefined;
      const bo = st?.swrBackoff || 2;
      const trip = st?.swrTrip || 3;
      return {
        show,
        name: 'SWR',
        frac: swr !== undefined ? swrPos(swr) : 0,
        text: swr !== undefined ? `${swrText(swr)}:1` : '—',
        short: swr !== undefined ? swrText(swr) : '—',
        ticks: [1, 1.5, 2, 3, SWR_FULL].map((v) => ({ at: swrPos(v), label: String(v) })),
        zones: [
          { from: swrPos(bo), to: swrPos(trip), level: 'warn' },
          { from: swrPos(trip), to: 1, level: 'alarm' },
        ],
      };
    }
    case 'alc': {
      const alc = live ? Math.max(0, -(st?.alcDb ?? 0)) : 0;
      return {
        show,
        name: 'ALC',
        frac: clamp01(alc / 10),
        text: `${alc.toFixed(1)} dB`,
        short: alc.toFixed(1),
        ticks: [0, 3, 6, 10].map((v) => ({ at: v / 10, label: String(v) })),
        zones: [{ from: 0.6, to: 1, level: 'warn' }],
      };
    }
    case 'comp': {
      const comp = live ? Math.max(0, -(st?.compressorDb ?? 0)) : 0;
      return {
        show,
        name: 'COMP',
        frac: clamp01(comp / 20),
        text: `${comp.toFixed(1)} dB`,
        short: comp.toFixed(1),
        ticks: [0, 5, 10, 15, 20].map((v) => ({ at: v / 20, label: String(v) })),
        zones: [{ from: 0.75, to: 1, level: 'warn' }],
      };
    }
    case 'mic': {
      const mic = st && (keyed || st.rehearse) ? st.micDbfs : -120;
      return {
        show,
        name: 'MIC',
        frac: clamp01((mic + 40) / 40),
        text: mic > -100 ? `${mic.toFixed(1)} dB` : '—',
        short: mic > -100 ? mic.toFixed(0) : '—',
        ticks: [-40, -30, -20, -10, 0].map((v) => ({ at: (v + 40) / 40, label: String(v) })),
        zones: [
          { from: 34 / 40, to: 39 / 40, level: 'warn' },
          { from: 39 / 40, to: 1, level: 'alarm' },
        ],
      };
    }
  }
}

/** Whether a reading is in a warning zone (the worst it's in). */
export function levelOf(s: TxScale): '' | 'warn' | 'alarm' {
  if (s.frac <= 0) return '';
  const z = s.zones.filter((z) => s.frac > z.from + 1e-9);
  return z.some((x) => x.level === 'alarm') ? 'alarm' : z.length ? 'warn' : '';
}

/** The transmit readings' short names (the meter's chips, the VFO's bar). */
export const TX_NAMES: Record<TxShow, string> = { pwr: 'PWR', swr: 'SWR', alc: 'ALC', comp: 'COMP', mic: 'MIC' };

/** The next reading a click on the VFO's bar steps to while transmitting. */
export const nextTx = (s: TxShow): TxShow => TX_SHOWS[(TX_SHOWS.indexOf(s) + 1) % TX_SHOWS.length]!;

/** A transmit reading as a bar (0..1): its filled part in pieces, each its zone's colour ('' the bar's own), and the
 *  zones' starts (marked on the bar). */
export function barOf(s: TxScale): { pieces: { from: number; to: number; level: '' | 'warn' | 'alarm' }[]; marks: number[] } {
  const zones = [...s.zones].sort((a, b) => a.from - b.from);
  const edges: { at: number; level: '' | 'warn' | 'alarm' }[] = [{ at: 0, level: '' }];
  for (const z of zones) {
    const last = edges[edges.length - 1]!;
    if (z.from > last.at + 1e-9) edges.push({ at: z.from, level: z.level });
    else last.level = z.level;
    // (a gap after a zone: the bar's own colour again)
    const next = zones.find((y) => y.from >= z.to - 1e-9 && y !== z);
    if (!next && z.to < 1 - 1e-9) edges.push({ at: z.to, level: '' });
  }
  const f = clamp01(s.frac);
  const pieces = edges
    .map((e, i) => ({ from: e.at, to: Math.min(f, edges[i + 1]?.at ?? 1), level: e.level }))
    .filter((p) => p.to > p.from + 1e-9);
  return { pieces, marks: zones.map((z) => z.from).filter((a) => a > 0) };
}

/** What the VFO's bar shows beside a transmit reading (as the needle meter does): an amplifier's drive in, the SWR
 *  beside the power, the power beside the rest. */
export function txSecond(show: TxShow, st: TxStatus | null | undefined, keyed: boolean, amp?: AmpIn | null): { label: string; value: string } {
  const t = txScale(show, st, keyed, amp);
  if (t.frac2 !== undefined) {
    const p = txScale('pwr', st, keyed, null);
    return { label: 'IN', value: `${p.short} W` };
  }
  if (show === 'pwr') return { label: 'SWR', value: txScale('swr', st, keyed).short };
  return { label: 'PO', value: txScale('pwr', st, keyed, amp).text };
}

/** The face: W×H, the pivot D below its bottom centre (out of sight, as behind a meter's window), the S-scale at
 *  radius R and the transmit scale at R2, over ±SPAN°. */
export const MF = { W: 300, H: 142, D: 120, R: 236, R2: 206, SPAN: 33 } as const;
export const pivot: Pt = { x: MF.W / 2, y: MF.H + MF.D };
/** The needle's angle (degrees from +x) at scale fraction `f`. */
export const angle = (f: number) => 90 + MF.SPAN - 2 * MF.SPAN * clamp01(f);

/** S-units on the S-scale (fractions of S0..S9+60): S1–S9 every 6 dB, then every 10 dB to +60. */
export const S_TICKS: { at: number; label: string; major: boolean; over: boolean }[] = [
  ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map((s) => ({ at: (s * 6) / 114, label: s % 2 ? String(s) : '', major: s % 2 === 1, over: false })),
  ...[10, 20, 30, 40, 50, 60].map((o) => ({ at: (54 + o) / 114, label: o % 20 === 0 ? `+${o}` : '', major: o % 20 === 0, over: true })),
];
export const S9_AT = 54 / 114;
