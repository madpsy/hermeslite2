// "Match my voice": the server measures the microphone's long-term spectrum while the operator talks and reports
// the correction it comes to; the page that started the run sets it, once. Only ever started by the operator.

/** The correction's bands: the graphic EQ's centres, Hz. */
export const VOICE_HZ = [63, 125, 250, 400, 630, 1000, 1600, 2500, 4000, 6300];
/** Its range, dB (the bars' full height). */
export const VOICE_MAX_DB = 12;

export const hzText = (f: number) => (f >= 1000 ? `${f / 1000} kHz` : `${f} Hz`);
export const dbText = (v: number) => {
  const r = Math.round(v);
  return `${r > 0 ? '+' : r < 0 ? '−' : ''}${Math.abs(r)} dB`;
};

/** The correction in a few words: its biggest lift and its deepest cut (a dB or more). */
export function summary(g: readonly number[]): string {
  let up = -1;
  let down = -1;
  g.forEach((v, i) => {
    if (v >= 1 && (up < 0 || v > g[up]!)) up = i;
    if (v <= -1 && (down < 0 || v < g[down]!)) down = i;
  });
  const parts = [up, down].filter((i) => i >= 0).map((i) => `${dbText(g[i]!)} at ${hzText(VOICE_HZ[i]!)}`);
  return parts.length ? parts.join(', ') : 'within a dB of standard speech';
}

/** A run this page started: the count of results when it did, whether the server has said it's running, when. */
export interface Wait {
  from: number;
  seen: boolean;
  at: number;
}

/** How long a run may take to show as running before the page stops waiting for it (the server refused it). */
export const START_MS = 5000;

/** What the page does with a status while it waits: a new result (the count past the one it started at) is set,
 * once; a run that stopped without one (cancelled elsewhere, the radio gone) or never started ends the wait. */
export function step(wait: Wait | null, vm: { running: boolean; done: number; gains: readonly number[] } | undefined, now: number): { wait: Wait | null; apply?: number[] } {
  if (!wait || !vm) return { wait };
  if (vm.done > wait.from && vm.gains.length === VOICE_HZ.length) return { wait: null, apply: [...vm.gains] };
  if (vm.running) return { wait: wait.seen ? wait : { ...wait, seen: true } };
  if (wait.seen || now - wait.at > START_MS) return { wait: null };
  return { wait };
}
