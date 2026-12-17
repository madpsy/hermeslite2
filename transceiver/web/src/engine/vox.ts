// VOX: voice-operated transmit, as a radio's. The mic's level against a threshold keys; it holds through the
// gaps between words for the hang time; anti-VOX raises the threshold by what the speaker is playing (so the
// receiver's audio, heard by the mic, doesn't key it); and the lead (the radio's "VOX delay" turned round: a
// pre-trigger buffer) sends the moment before the trigger, so the first syllable isn't clipped.
//
// And the PTT lock: a tap latches transmit for a set time (a tap releases it), with what's left shown.

export interface VoxSettings {
  on: boolean;
  /** Keys above this, dBFS (the mic's level, before the server's gain; through Input NR and the noise gate while
   * either is on). */
  thresholdDb: number;
  /** Stays keyed this long after the level last crossed the threshold, ms. */
  hangMs: number;
  antiVox: boolean;
  /** Anti-VOX: the speaker's level plus this (dB, ≤ 0: the coupling from speaker to mic) raises the threshold. */
  antiVoxDb: number;
  /** Audio from before the trigger that goes out with it, ms. */
  leadMs: number;
}

export const VOX_DEFAULTS: VoxSettings = { on: false, thresholdDb: -32, hangMs: 700, antiVox: true, antiVoxDb: -18, leadMs: 100 };

/** What's kept of them between pages: all but its being on, which is by hand each time (a page opens its microphone by
 * itself: a noise in the room must not key the radio). */
export type VoxKept = Omit<VoxSettings, 'on'>;
export const voxKept = ({ on: _, ...kept }: VoxSettings): VoxKept => kept;

export const VOX_LIMITS = {
  thresholdDb: [-70, 0],
  hangMs: [100, 3000],
  antiVoxDb: [-60, 0],
  leadMs: [0, 300],
} as const;

const clamp = (v: unknown, [lo, hi]: readonly [number, number], d: number) => {
  const n = typeof v === 'number' && Number.isFinite(v) ? v : d;
  return Math.min(hi, Math.max(lo, n));
};

/** Settings as stored (or from anywhere): every field present and in range. */
export function cleanVox(v: unknown): VoxSettings {
  const o = (v && typeof v === 'object' ? v : {}) as Partial<Record<keyof VoxSettings, unknown>>;
  const d = VOX_DEFAULTS;
  return {
    on: typeof o.on === 'boolean' ? o.on : d.on,
    thresholdDb: clamp(o.thresholdDb, VOX_LIMITS.thresholdDb, d.thresholdDb),
    hangMs: clamp(o.hangMs, VOX_LIMITS.hangMs, d.hangMs),
    antiVox: typeof o.antiVox === 'boolean' ? o.antiVox : d.antiVox,
    antiVoxDb: clamp(o.antiVoxDb, VOX_LIMITS.antiVoxDb, d.antiVoxDb),
    leadMs: clamp(o.leadMs, VOX_LIMITS.leadMs, d.leadMs),
  };
}

/** How fast the speaker's held level falls, dB/s (the room's echo and the audio path's delay outlast the sound). */
const SPEAKER_DECAY = 40;

export class Vox {
  keyed = false;
  /** The threshold in force (anti-VOX may have raised it), dBFS. */
  threshold = VOX_DEFAULTS.thresholdDb;
  /** The speaker's level as anti-VOX holds it, dBFS. */
  speaker = -120;
  /** The last time the mic crossed the threshold, ms. */
  private lastAbove = -Infinity;
  private lastT: number | null = null;

  /** One mic frame: its level (dBFS), the speaker's then, at `t` ms; `gateOpen`: the noise gate let any of the
   * frame through (a closed gate keeps VOX from keying, whatever the level). Returns whether VOX keys. */
  update(micDb: number, speakerDb: number, t: number, s: VoxSettings, gateOpen = true): boolean {
    const dt = this.lastT === null ? 0 : Math.max(0, t - this.lastT) / 1000;
    this.lastT = t;
    this.speaker = Math.max(speakerDb, this.speaker - SPEAKER_DECAY * dt);
    // (Anti-VOX only guards against keying: once keyed, the receiver is muted and the speaker is quiet anyway.)
    this.threshold = s.antiVox && !this.keyed ? Math.max(s.thresholdDb, this.speaker + s.antiVoxDb) : s.thresholdDb;
    if (!s.on) {
      this.keyed = false;
      this.lastAbove = -Infinity;
      return false;
    }
    if (micDb > this.threshold && gateOpen) this.lastAbove = t;
    this.keyed = t - this.lastAbove < s.hangMs;
    return this.keyed;
  }

  /** Let go at once (mic off, VOX off, the transmitter stopped us). */
  reset(): void {
    this.keyed = false;
    this.lastAbove = -Infinity;
  }

  /** What's left of the hang, 0..1 (1: just crossed; 0: not keyed). */
  hangLeft(t: number, s: VoxSettings): number {
    if (!this.keyed) return 0;
    return Math.max(0, Math.min(1, 1 - (t - this.lastAbove) / s.hangMs));
  }
}

/** Whether VOX goes by the server's reading of the mic (through Input NR and the noise gate, which are in its chain):
 * either on, the mic on, a voice mode, and VOX listening (armed) or its panel open (its meter shows what VOX hears,
 * for setting the threshold). Otherwise the mic's own level is the same thing, and no frame goes until sending. */
export function voxThroughServer(o: { micOn: boolean; cw: boolean; gateOn: boolean; nrOn: boolean; armed: boolean; panel: boolean }): boolean {
  return o.micOn && !o.cw && (o.gateOn || o.nrOn) && (o.armed || o.panel);
}

/** Whether the server reads the mic for the noise gate's meter (the gate is in its chain): the mic on, a voice mode,
 * the Transmit audio window open (where the threshold is set). */
export function gateThroughServer(o: { micOn: boolean; voice: boolean; window: boolean }): boolean {
  return o.micOn && o.voice && o.window;
}

/** What VOX hears the mic through, as said beside its settings ('': as it comes). */
export function voxThrough(gateOn: boolean, nrOn: boolean): string {
  return gateOn && nrOn ? 'Input NR and the noise gate' : gateOn ? 'the noise gate' : nrOn ? 'Input NR' : '';
}

/** A frame's VOX level: the loudest 5 ms RMS in it, dBFS (steady against single-sample clicks, quick for speech). */
export function voxLevel(x: Float32Array, win = 240): number {
  let best = 0;
  for (let i = 0; i + win <= x.length; i += win) {
    let e = 0;
    for (let j = i; j < i + win; j++) e += x[j]! * x[j]!;
    best = Math.max(best, e / win);
  }
  // (RMS of a full-scale sine is −3 dBFS: +3 so a tone reads its peak, as the mic meter does.)
  return 10 * Math.log10(Math.max(best, 1e-12)) + 3.01;
}

/** PTT lock times offered, s. */
export const LOCK_PRESETS = [15, 30, 60, 120, 180, 300, 600];

/** The lock's time, as said on the button: "45 s", "2:05". */
export function fmtLock(s: number): string {
  const n = Math.max(0, Math.ceil(s));
  return n < 60 ? `${n} s` : `${Math.floor(n / 60)}:${String(n % 60).padStart(2, '0')}`;
}

/** The lock's time in force: the one chosen, never past the transmitter's time-out (which would cut it anyway). */
export function lockTime(chosenS: number, timeoutS: number | undefined): number {
  const c = Math.max(5, Math.min(3600, Number.isFinite(chosenS) ? chosenS : 60));
  return timeoutS && timeoutS > 0 ? Math.min(c, timeoutS) : c;
}
