// The noise gate's detector, as the server's chain runs it (dsp::gate): the gate itself is on the server, where
// every transmit audio source goes through it (Transmit audio → Noise gate). The page runs the same detector on
// the mic only for VOX, which decides before any audio reaches the server: VOX keys only while the gate would be
// open.
//
// A 5 ms RMS on the voice band (300 Hz to 3 kHz), read as a sine's peak in dBFS after the mic gain; open at the
// threshold, closed 4 dB under it once the hold has run out. gate.test.ts checks the same cases, with the same
// timings, as the server's tests.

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

const RATE = 48_000;

export interface GateDetect {
  on: boolean;
  /** dBFS, after the mic gain. */
  thresholdDb: number;
  holdMs: number;
  /** The mic gain, dB (the detector sees the mic as the server's chain does). */
  micGainDb: number;
}

/** RBJ cookbook biquad, transposed direct form II (as the server's). */
class Biquad {
  private z1 = 0;
  private z2 = 0;
  private constructor(private b0: number, private b1: number, private b2: number, private a1: number, private a2: number) {}
  static pass(kind: 'hp' | 'lp', f: number, q: number): Biquad {
    const w = (2 * Math.PI * f) / RATE;
    const al = Math.sin(w) / (2 * q);
    const c = Math.cos(w);
    const a0 = 1 + al;
    const b = kind === 'hp' ? [(1 + c) / 2, -(1 + c), (1 + c) / 2] : [(1 - c) / 2, 1 - c, (1 - c) / 2];
    return new Biquad(b[0]! / a0, b[1]! / a0, b[2]! / a0, (-2 * c) / a0, (1 - al) / a0);
  }
  run(x: number): number {
    const y = this.b0 * x + this.z1;
    this.z1 = this.b1 * x - this.a1 * y + this.z2;
    this.z2 = this.b2 * x - this.a2 * y;
    return y;
  }
}

export class GateDetector {
  private hp = Biquad.pass('hp', 300, Math.SQRT1_2);
  private lp = Biquad.pass('lp', 3000, Math.SQRT1_2);
  private ms = 0;
  private holdLeft = 0;
  /** Open now. */
  open = false;
  /** The last frame: the loudest level (dBFS), and whether it was open at any point. */
  level = -120;
  anyOpen = false;

  /** One frame of the mic (before the gain): whether the gate was open for any of it. */
  update(x: Float32Array, s: GateDetect): boolean {
    const g = 10 ** (s.micGainDb / 20);
    const hold = (Math.max(0, s.holdMs) * RATE) / 1000;
    const a = 1 - Math.exp(-1 / (0.005 * RATE));
    let level = 0;
    let any = false;
    for (let i = 0; i < x.length; i++) {
      const b = this.lp.run(this.hp.run(x[i]! * g));
      this.ms += a * (b * b - this.ms);
      level = Math.max(level, this.ms);
      const lvl = 10 * Math.log10(Math.max(this.ms, 1e-12)) + 3.01;
      if (!s.on || lvl >= s.thresholdDb) {
        this.open = true;
        this.holdLeft = hold;
      } else if (lvl < s.thresholdDb - HYSTERESIS_DB) {
        if (this.holdLeft > 0) this.holdLeft -= 1;
        else this.open = false;
      }
      any ||= this.open;
    }
    this.level = 10 * Math.log10(Math.max(level, 1e-12)) + 3.01;
    this.anyOpen = any;
    return any;
  }

  reset(): void {
    Object.assign(this, new GateDetector());
  }
}
