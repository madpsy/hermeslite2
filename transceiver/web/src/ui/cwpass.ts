// The CW window's waterfall: the audio it shows, and the receiver's passband drawn on it (pure: tested alone).

import { Mode } from '../wire/gen/control_pb';

/** The audio the waterfall shows, Hz. */
export const LO_HZ = 200;
export const HI_HZ = 1400;

/** The receiver's passband in the audio, Hz: in CW around the pitch (CWL's mirrored), else the filter's edges. */
export function passband(p: { mode?: Mode; lowHz?: number; highHz?: number } | undefined, pitch: number): [number, number] | null {
  if (!p || p.lowHz === undefined || p.highHz === undefined) return null;
  const lo = p.lowHz;
  const hi = p.highHz;
  if (p.mode === Mode.CWU) return [pitch + lo, pitch + hi];
  if (p.mode === Mode.CWL) return [pitch - hi, pitch - lo];
  if (p.mode === Mode.LSB) return [-hi, -lo];
  return [lo, hi];
}

/** The part of a passband the waterfall shows (LO_HZ–HI_HZ), or null if none of it. */
export function passInView(pass: [number, number] | null): [number, number] | null {
  if (!pass) return null;
  const lo = Math.max(LO_HZ, Math.min(pass[0], pass[1]));
  const hi = Math.min(HI_HZ, Math.max(pass[0], pass[1]));
  return hi > lo ? [lo, hi] : null;
}

