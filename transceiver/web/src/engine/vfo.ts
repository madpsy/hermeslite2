// A receiver's frequencies: the dial (what it is tuned to: memories, the transmitter, band stacking) and where it
// listens (the dial plus RIT). And the offset controls' steps (RIT and XIT).

export const OFFSET_MAX = 9999;

interface Params {
  freqMhz?: bigint;
  rit?: { on?: boolean; hz?: number };
}

export function dialHz(p: Params | undefined): number {
  return Number(p?.freqMhz ?? 0n) / 1000;
}

/** The RIT in force (0 while off). */
export function ritHz(p: Params | undefined): number {
  return p?.rit?.on ? (p.rit.hz ?? 0) : 0;
}

/** Where the receiver listens: the dial plus the RIT in force. */
export function rxHz(p: Params | undefined): number {
  return dialHz(p) + ritHz(p);
}

export function clampOffset(hz: number): number {
  return Math.round(Math.max(-OFFSET_MAX, Math.min(OFFSET_MAX, hz)));
}

/** One step of an offset: 10 Hz (fine: 1 Hz; coarse: 100 Hz), onto the step's grid. */
export function stepOffset(hz: number, dir: number, size: 'fine' | 'normal' | 'coarse' = 'normal'): number {
  const q = size === 'fine' ? 1 : size === 'coarse' ? 100 : 10;
  const base = dir > 0 ? Math.floor(hz / q) * q + q : Math.ceil(hz / q) * q - q;
  return clampOffset(base);
}

/** "+120", "−1,250", "0": an offset as the control shows it (Hz). */
export function fmtOffset(hz: number): string {
  if (hz === 0) return '0';
  return `${hz > 0 ? '+' : '−'}${Math.abs(hz).toLocaleString('en-GB')}`;
}

/** What the operator typed: "120", "-1.2k", "+1,250", "−300" → Hz (null if it isn't a number). */
export function parseOffset(s: string): number | null {
  const t = s.trim().replace(/[,\s]/g, '').replace('−', '-').toLowerCase();
  const m = /^([+-]?\d*\.?\d+)(k?)(hz)?$/.exec(t);
  if (!m) return null;
  return clampOffset(Number(m[1]) * (m[2] ? 1000 : 1));
}

/** A control's value while its changes travel to the server and back: the latest local change wins for `holdMs`
 * after it (so steps faster than the echo build on each other, not on a stale echo); then the server's. */
export class Pending<T> {
  private v: T | null = null;
  private t = -Infinity;
  constructor(private holdMs = 800) {}
  set(v: T, now: number): void {
    this.v = v;
    this.t = now;
  }
  get(server: T, now: number): T {
    return this.v !== null && now - this.t < this.holdMs ? this.v : server;
  }
}
