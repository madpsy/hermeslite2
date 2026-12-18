// FreeDV's RADE calling frequencies (Hz, USB dials): FreeDV GUI's own list (its reporting configuration's defaults,
// marked RADE), as its users meet on them.

export const RADE_DIALS: number[] = [
  1_870_000, 3_625_000, 3_643_000, 3_693_000, 3_697_000, 3_803_000, 5_403_500, 5_368_500, 7_177_000, 7_197_000, 14_236_000, 14_240_000, 18_118_000, 21_313_000, 24_933_000,
  28_330_000, 28_720_000, 10_489_640_000,
];

/** The dials a radio can tune: its own range, and what its transverters reach (`covered`: an RF frequency is). */
export function dialsFor(covered: (hz: number) => boolean): number[] {
  return [...RADE_DIALS].sort((a, b) => a - b).filter((hz) => hz <= 38.4e6 || covered(hz));
}
