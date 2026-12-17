// The transmitted audio's spectrum as the TX status carries it (no audio stream): the chain's output and the I/Q as
// sent, each a byte a point, (dBFS + 120) × 2, evenly in log frequency from the status's low to high edge.

export interface SpecPoints {
  /** Each point's middle, Hz. */
  hz: Float32Array;
  db: Float32Array;
}

/** The status's bytes as points (null: none, nothing being transmitted). */
export function decode(b: Uint8Array | undefined, loHz: number, hiHz: number): SpecPoints | null {
  if (!b || b.length === 0 || !(loHz > 0) || !(hiHz > loHz)) return null;
  const n = b.length;
  const hz = new Float32Array(n);
  const db = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    hz[i] = loHz * Math.pow(hiHz / loHz, (i + 0.5) / n);
    db[i] = b[i]! / 2 - 120;
  }
  return { hz, db };
}

/** The graph's top frequency for a passband's high edge (as the Transmit audio window's): 4–12 kHz. */
export const maxHzFor = (highHz: number): number => Math.min(12000, Math.max(4000, Math.ceil((highHz * 1.3) / 500) * 500));
