// What the skimmer can listen for: one entry a mode, and nothing outside this table knows a mode by name. An entry
// says where the mode is on each band, the slice of I/Q it needs, when its decoder works, and which decoder it is
// (skim/worker.ts). A mode that isn't slotted (CW in a segment) would be another kind of timing here and another
// decoder there; the grid, the DDCs, the pool and the figures go by this.

import { bandOf, DECODE_AT, DIALS, PERIOD_MS, WSPR_DECODE_AT, WSPR_DIALS, WSPR_PERIOD_MS } from '../decoders/spec';

export type SkimMode = 'ft8' | 'ft4' | 'wspr';

export interface ModeInfo {
  id: SkimMode;
  name: string;
  /** Its dials, Hz (USB). */
  dials: number[];
  /** The slice of I/Q: its middle above the dial, its half-width (both Hz) and its rate (samples a second, a divisor
   * of the decoder's 12 kHz). */
  offset: number;
  half: number;
  rate: number;
  /** A period, ms, from UTC midnight; and how much of it the decoder takes (ms, and samples at 12 kHz). */
  periodMs: number;
  decodeMs: number;
  decodeAt: number;
  /** The decoder it is, for the worker. */
  decoder: 'ft' | 'wspr';
  /** The depth chosen at first (1–3). */
  depth: number;
  wsprnet: boolean;
}

const ft = (id: 'ft8' | 'ft4', name: string, depth: number): ModeInfo => ({
  id,
  name,
  dials: DIALS[id],
  // (the decoder searches 100–3200 Hz above the dial)
  offset: 1650,
  half: 1700,
  rate: 4000,
  periodMs: PERIOD_MS[id],
  decodeMs: Math.ceil(DECODE_AT[id] / 12),
  decodeAt: DECODE_AT[id],
  decoder: 'ft',
  depth,
  wsprnet: false,
});

export const MODES: ModeInfo[] = [
  ft('ft8', 'FT8', 2),
  ft('ft4', 'FT4', 3),
  {
    id: 'wspr',
    name: 'WSPR',
    dials: WSPR_DIALS,
    // (the signals are 1400–1600 Hz above the dial; the decoder looks at 1390–1610)
    offset: 1500,
    half: 250,
    rate: 750,
    periodMs: WSPR_PERIOD_MS,
    decodeMs: Math.ceil(WSPR_DECODE_AT / 12),
    decodeAt: WSPR_DECODE_AT,
    decoder: 'wspr',
    depth: 3,
    wsprnet: true,
  },
];

export const MODE: Record<SkimMode, ModeInfo> = Object.fromEntries(MODES.map((m) => [m.id, m])) as Record<SkimMode, ModeInfo>;

/** The bands, in metres, as the panel first lists them. */
export const BANDS = ['160', '80', '60', '40', '30', '20', '17', '15', '12', '10'];

/** Where a mode is on a band, Hz; null: it isn't. */
export function dialOf(band: string, mode: SkimMode): number | null {
  return MODE[mode].dials.find((d) => bandOf(d) === `${band} m`) ?? null;
}

/** The modes a band has. */
export function modesOn(band: string): SkimMode[] {
  return MODES.filter((m) => dialOf(band, m.id) !== null).map((m) => m.id);
}

/** A band and mode's channel number on the wire (the same every time, so a frame needs no table from the server). */
export function chanId(band: string, mode: SkimMode): number {
  return BANDS.indexOf(band) * 16 + MODES.findIndex((m) => m.id === mode) + 1;
}

/** What a channel number is; null: none of ours. */
export function ofChan(id: number): { band: string; mode: SkimMode } | null {
  const band = BANDS[Math.floor((id - 1) / 16)];
  const mode = MODES[(id - 1) % 16]?.id;
  return band && mode ? { band, mode } : null;
}
