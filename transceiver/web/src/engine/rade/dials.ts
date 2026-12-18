// FreeDV's RADE calling frequencies (Hz, USB dials), as its users meet on them. V1's: FreeDV 2's list (its reporting
// configuration's defaults, marked RADE), read off an LSB dial below 10 MHz but 60 m. V2's: FreeDV 3's, where every
// digital mode is on USB: the same list with those below 10 MHz (but 60 m) 3 kHz lower, the same passband on USB
// (its `ShiftedFrequency`).

export const RADE_DIALS: number[] = [
  1_870_000, 3_625_000, 3_643_000, 3_693_000, 3_697_000, 3_803_000, 5_403_500, 5_368_500, 7_177_000, 7_197_000, 14_236_000, 14_240_000, 18_118_000, 21_313_000, 24_933_000,
  28_330_000, 28_720_000, 10_489_640_000,
];

/** A V1 calling frequency as FreeDV 3 lists it (USB): 3 kHz lower below 10 MHz but 60 m. */
export function shifted(hz: number): number {
  return hz > 3000 && hz < 10e6 && (hz < 5.25e6 || hz > 5.45e6) ? hz - 3000 : hz;
}

export const RADE_DIALS_V2: number[] = RADE_DIALS.map(shifted);

/** The dials a radio can tune for a version: its own range, and what its transverters reach (`covered`: an RF
 *  frequency is). */
export function dialsFor(covered: (hz: number) => boolean, version: 1 | 2 = 1): number[] {
  return [...(version === 2 ? RADE_DIALS_V2 : RADE_DIALS)].sort((a, b) => a - b).filter((hz) => hz <= 38.4e6 || covered(hz));
}
