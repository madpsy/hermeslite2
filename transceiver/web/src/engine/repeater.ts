// FM repeater shift: the transmitter the offset above or below the dial (simplex: on it). The offset is kept per
// band, 10 m's 100 kHz and 6 m's 500 kHz to start with. Reverse listens on the input: the receiver moves by the
// shift and the shift turns round, so pressing it again comes back.

/** The standard CTCSS tones (Hz). */
export const CTCSS_TONES = [
  67.0, 69.3, 71.9, 74.4, 77.0, 79.7, 82.5, 85.4, 88.5, 91.5, 94.8, 97.4, 100.0, 103.5, 107.2, 110.9, 114.8, 118.8, 123.0, 127.3, 131.8,
  136.5, 141.3, 146.2, 151.4, 156.7, 159.8, 162.2, 165.5, 167.9, 171.3, 173.8, 177.3, 179.9, 183.5, 186.2, 189.9, 192.8, 196.6, 199.5,
  203.5, 206.5, 210.7, 218.1, 225.7, 229.1, 233.6, 241.8, 250.3, 254.1,
];

export type Dir = -1 | 0 | 1;
export interface Shift {
  dir: Dir;
  /** Offset per band key, kHz. */
  khz: Record<string, number>;
}

const KEY = 'hl2trx.repeater';

export function bandKey(hz: number): string {
  return hz >= 40e6 ? '6m' : hz >= 26e6 ? '10m' : 'hf';
}

export function defaultKhz(key: string): number {
  return key === '6m' ? 500 : 100;
}

export function offsetKhz(s: Shift, hz: number): number {
  const k = bandKey(hz);
  return s.khz[k] ?? defaultKhz(k);
}

/** The transmit frequency's offset from the dial, Hz. */
export function txOffsetHz(s: Shift, hz: number): number {
  return s.dir * offsetKhz(s, hz) * 1000;
}

export function setKhz(s: Shift, hz: number, khz: number): Shift {
  const v = Math.max(0, Math.min(10_000, Math.round(khz * 10) / 10));
  return { ...s, khz: { ...s.khz, [bandKey(hz)]: v } };
}

/** Reverse: where the receiver goes, and the shift after (turned round). Simplex: nothing to do. */
export function reverse(s: Shift, hz: number): { hz: number; shift: Shift } {
  if (s.dir === 0) return { hz, shift: s };
  return { hz: hz + txOffsetHz(s, hz), shift: { ...s, dir: -s.dir as Dir } };
}

export function load(): Shift {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    if (v && (v.dir === -1 || v.dir === 0 || v.dir === 1) && typeof v.khz === 'object') {
      const khz: Record<string, number> = {};
      for (const [k, n] of Object.entries(v.khz)) if (typeof n === 'number' && n >= 0 && n <= 10_000) khz[k] = n;
      return { dir: v.dir, khz };
    }
  } catch {
    /* fall through */
  }
  return { dir: 0, khz: {} };
}

export function save(s: Shift): void {
  localStorage.setItem(KEY, JSON.stringify(s));
}
