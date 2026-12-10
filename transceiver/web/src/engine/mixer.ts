// The receivers' mix: each receiver's level, pan, mute and solo, under the master volume. Solo wins: while any
// receiver is soloed, only the soloed ones play.

export interface Strip {
  /** 0..1.5 (1 = as received). */
  level: number;
  /** -1 (left) .. 1 (right). */
  pan: number;
  mute: boolean;
  solo: boolean;
}

export const STRIP: Strip = { level: 1, pan: 0, mute: false, solo: false };

export type Mix = Record<number, Strip>;

export function strip(mix: Mix, id: number): Strip {
  return mix[id] ?? STRIP;
}

/** What each receiver plays at: gain (master × level, 0 when muted or another is soloed) and pan. */
export function gains(mix: Mix, ids: number[], master: number): Map<number, { gain: number; pan: number }> {
  const soloing = ids.some((id) => strip(mix, id).solo);
  const out = new Map<number, { gain: number; pan: number }>();
  for (const id of ids) {
    const s = strip(mix, id);
    const audible = !s.mute && (!soloing || s.solo);
    out.set(id, { gain: audible ? master * Math.max(0, Math.min(1.5, s.level)) : 0, pan: Math.max(-1, Math.min(1, s.pan)) });
  }
  return out;
}

/** The mix without receivers that are gone. */
export function prune(mix: Mix, ids: number[]): Mix {
  const out: Mix = {};
  for (const id of ids) if (mix[id]) out[id] = mix[id]!;
  return out;
}
