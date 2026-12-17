// The noise gate's settings as the page shows them. The gate itself is in the server's chain (dsp::gate), after
// Input NR, where every transmit audio source goes through it; VOX hears the microphone through both there too (the
// server's VOX reading: engine/mic.ts), so nothing of the gate runs here.

/** The settings' ranges (the server clamps to the same). */
export const GATE_LIMITS = {
  thresholdDb: [-80, -10],
  rangeDb: [-80, -3],
  holdMs: [0, 1000],
  releaseMs: [5, 1000],
  lookaheadMs: [0, 50],
} as const;

/** The server's defaults, for a field it hasn't reported. */
export const GATE_DEFAULTS = { on: false, thresholdDb: -45, rangeDb: -40, holdMs: 200, releaseMs: 100, lookaheadMs: 10 };

/** Closes this far under the threshold, dB. */
export const HYSTERESIS_DB = 4;
