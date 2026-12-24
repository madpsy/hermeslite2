// FT2's windows and what its decoder gives, for the decoder window (ft2.ts) and the skimmer's workers (skim/ft2chan.ts).

export interface Ft2Raw {
  snr: number;
  /** The signal's start in the window, s, less 0.5. */
  dt: number;
  freq: number;
  message: string;
  lowConfidence: boolean;
  ap: number;
}

/** Where in a period the windows end, ms: the one an answer waits for, then the rest (in the next period); from the
 *  fourth on, those only a fast computer decodes. */
export const ENDS_MS = [3000, 4250, 5500, 3625, 4875, 6125] as const;
