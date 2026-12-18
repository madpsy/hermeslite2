// Tuning: the step sizes, a step on the step's grid (as a radio's knob: 14,201,230 up 100 is 14,201,300), the step
// each kind of mode starts with, and the wheel turned into whole steps (a mouse's notches and a trackpad's glide
// alike).

import { Mode } from '../wire/gen/control_pb';

export const F_MAX = 38.4e6;
export const STEPS = [1, 10, 50, 100, 500, 1000, 2500, 5000, 9000, 10000, 12500, 25000];

export type Family = 'cw' | 'ssb' | 'am' | 'fm';

export function family(mode: number | undefined): Family {
  switch (mode) {
    case Mode.CWU:
    case Mode.CWL:
      return 'cw';
    case Mode.AM:
    case Mode.SAM:
      return 'am';
    case Mode.FM:
      return 'fm';
    default:
      return 'ssb';
  }
}

/** The modes a step is kept for, each its own (by the mode's name: "USB", "CWU", …). */
export const STEP_MODES = [Mode.USB, Mode.LSB, Mode.CWU, Mode.CWL, Mode.AM, Mode.SAM, Mode.FM, Mode.RADE, Mode.IQ] as const;
export type Steps = Record<string, number>;

/** What each mode starts with: SSB 500 Hz, CW 100 Hz, AM 5 kHz (the broadcast grid), FM 10 kHz (10 m's channels),
 * RADE 100 Hz (its receiver finds a signal within 100 Hz of where it should be). */
export const DEFAULT_STEPS: Steps = { USB: 500, LSB: 500, CWU: 100, CWL: 100, AM: 5000, SAM: 5000, FM: 10000, RADE: 100, IQ: 1000 };

const name = (mode: number | undefined) => Mode[mode ?? Mode.USB] ?? 'USB';

/** The step a mode tunes by: the operator's choice for it, else its default. */
export function stepFor(steps: Steps, mode: number | undefined): number {
  const n = name(mode);
  return steps[n] ?? DEFAULT_STEPS[n] ?? 500;
}

/** The steps with one mode's changed. */
export function withStep(steps: Steps, mode: number | undefined, step: number): Steps {
  return { ...steps, [name(mode)]: step };
}

/** To the nearest step (a click on the spectrum lands on the grid the knob tunes along). */
export function snap(hz: number, step: number): number {
  const s = Math.max(1, step);
  return Math.max(0, Math.min(F_MAX, Math.round(hz / s) * s));
}

export function fmtStep(step: number): string {
  return step >= 1000 ? `${+(step / 1000).toFixed(3)} kHz` : `${step} Hz`;
}

/** One step up (dir > 0) or down, `n` times, landing on the step's grid; within 0..F_MAX. */
export function stepTo(hz: number, dir: number, step: number, n = 1): number {
  const s = Math.max(1, step);
  let f = hz;
  for (let i = 0; i < Math.max(1, Math.round(n)); i++) f = dir > 0 ? Math.floor(f / s + 1e-9) * s + s : Math.ceil(f / s - 1e-9) * s - s;
  return Math.max(0, Math.min(F_MAX, Math.round(f)));
}

/** The next step size up or down the list (clamped at the ends). */
export function nextStep(step: number, dir: number): number {
  let i = STEPS.indexOf(step);
  if (i < 0) i = STEPS.findIndex((s) => s >= step);
  if (i < 0) i = STEPS.length - 1;
  return STEPS[Math.max(0, Math.min(STEPS.length - 1, i + Math.sign(dir)))]!;
}

/** Wheel events to whole steps: pixel deltas add up (100 a step: one notch of a mouse wheel; a trackpad's small
 * deltas add up to the same), a line or page delta is a step each. Turning back, or a pause, starts afresh. */
export class Wheel {
  private acc = 0;
  private t = -Infinity;
  constructor(private px = 100, private idleMs = 400) {}
  /** Steps for this event: positive up (the wheel turned away from the user, deltaY < 0). */
  feed(deltaY: number, deltaMode: number, now: number): number {
    if (now - this.t > this.idleMs || Math.sign(deltaY) !== Math.sign(this.acc)) this.acc = 0;
    this.t = now;
    if (deltaY === 0) return 0;
    if (deltaMode !== 0) return deltaY < 0 ? 1 : -1;
    this.acc += deltaY;
    const n = Math.trunc(this.acc / this.px);
    this.acc -= n * this.px;
    return n === 0 ? 0 : -n;
  }
}

// (kept per mode; the earlier per-kind steps, "hl2trx.steps", are not carried over: each mode starts from its
// default)
const KEY = 'hl2trx.stepsByMode';

/** Each mode's step: the operator's choice (kept) or the default. */
export function loadSteps(): Steps {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? '{}');
    const out = { ...DEFAULT_STEPS };
    for (const k of Object.keys(out)) if (STEPS.includes(v?.[k])) out[k] = v[k];
    return out;
  } catch {
    return { ...DEFAULT_STEPS };
  }
}

export function saveSteps(s: Steps): void {
  localStorage.setItem(KEY, JSON.stringify(s));
}
