// The TX profile panel's common bandwidths, by mode: each sets the passband (and, in FM, the deviation that is its
// width) without leaving the profile, so ESSB stays ESSB at 3 kHz; the profile's button again gives its own.
// CW has none: its width is the keying envelope's (the gateware's), not a filter's.

import { TxModeKind } from '../wire/gen/control_pb';

export interface Bw {
  label: string;
  /** Audio edges, Hz (AM and FM: only `hi` counts, the audio's top). */
  lo: number;
  hi: number;
  /** FM: the peak deviation that goes with it, Hz. */
  dev?: number;
  title: string;
}

const SSB: Bw[] = [
  { label: '1.8k', lo: 300, hi: 2_100, title: '300 Hz – 2.1 kHz: the narrowest still easy to read, for weak-signal DX and a crowded band' },
  { label: '2.1k', lo: 350, hi: 2_500, title: '350 Hz – 2.5 kHz: the most talk power, for pile-ups (as Contest comes)' },
  { label: '2.4k', lo: 300, hi: 2_700, title: '300 Hz – 2.7 kHz: DX, talk power in a narrow channel (as DX comes)' },
  { label: '2.8k', lo: 100, hi: 2_900, title: '100 Hz – 2.9 kHz: the standard SSB channel (as Rag-chew comes)' },
  { label: '3.0k', lo: 50, hi: 3_050, title: '50 Hz – 3.05 kHz: a little more presence, with the low end (as Full comes)' },
  { label: '3.5k', lo: 50, hi: 3_550, title: '50 Hz – 3.55 kHz: eSSB, narrow' },
  { label: '4.0k', lo: 50, hi: 4_000, title: '50 Hz – 4 kHz: eSSB (as ESSB comes)' },
];

const DATA: Bw[] = [
  { label: '2.4k', lo: 300, hi: 2_700, title: '300 Hz – 2.7 kHz: audio tones in the middle of the channel only' },
  { label: '2.9k', lo: 100, hi: 3_000, title: '100 Hz – 3 kHz: the usual data passband (as Data comes)' },
  { label: '3.9k', lo: 100, hi: 4_000, title: '100 Hz – 4 kHz: tones placed high in the audio' },
];

// (AM: the audio's top, twice it on the air)
const AM: Bw[] = [
  { label: '5k', lo: 0, hi: 2_500, title: 'Audio to 2.5 kHz: 5 kHz on the air, for a crowded band' },
  { label: '6k', lo: 0, hi: 3_000, title: 'Audio to 3 kHz: 6 kHz on the air, the usual AM channel' },
  { label: '8k', lo: 0, hi: 4_000, title: 'Audio to 4 kHz: 8 kHz on the air' },
  { label: '10k', lo: 0, hi: 5_000, title: 'Audio to 5 kHz: 10 kHz on the air, broadcast-like' },
];

// (FM: Carson's rule, twice the deviation plus the audio's top)
const FM: Bw[] = [
  { label: 'NFM 12.5', lo: 0, hi: 3_000, dev: 2_500, title: 'Narrow FM for 12.5 kHz channels: 2.5 kHz deviation, audio to 3 kHz (about 11 kHz wide)' },
  { label: 'FM 25', lo: 0, hi: 3_000, dev: 5_000, title: 'Wide FM for 25 kHz channels: 5 kHz deviation, audio to 3 kHz (about 16 kHz wide)' },
];

/** The common bandwidths for a mode (none for CW). */
export function presets(mode: TxModeKind | null | undefined): Bw[] {
  switch (mode) {
    case TxModeKind.TX_USB:
    case TxModeKind.TX_LSB:
      return SSB;
    case TxModeKind.TX_DIGU:
    case TxModeKind.TX_DIGL:
      return DATA;
    case TxModeKind.TX_AM:
      return AM;
    case TxModeKind.TX_FM:
      return FM;
    default:
      return [];
  }
}

/** The preset the passband is at now, if any (AM: its top; FM: its top and the deviation). */
export function current(mode: TxModeKind | null | undefined, lo: number, hi: number, dev: number): Bw | null {
  const am = mode === TxModeKind.TX_AM;
  const fm = mode === TxModeKind.TX_FM;
  return (
    presets(mode).find((b) => (fm ? b.hi === hi && b.dev === dev : am ? b.hi === hi : b.lo === lo && b.hi === hi)) ?? null
  );
}
