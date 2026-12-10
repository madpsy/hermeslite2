// Each receiver's audio, decoded, for whatever wants it (a decoder, a meter, a recorder of one receiver): in any
// window of the app, whether or not it is played. 48 kHz float, interleaved by channel, as the speaker mix gets it
// but before its level, pan and mute (and the master volume). A listener is called once per block, with a block
// valid only during the call (copy what is kept). Each block carries the UTC of its first sample (ms since the epoch,
// by the server's clock: when it was at the antenna), NaN when the server doesn't say.

export type Listener = (data: Float32Array, channels: number, rate: number, discontinuity: boolean, utcMs: number) => void;

const subs = new Map<number, Set<Listener>>();

/** Listen to one receiver's audio until the returned stop. */
export function listen(id: number, fn: Listener): () => void {
  let s = subs.get(id);
  if (!s) subs.set(id, (s = new Set()));
  s.add(fn);
  return () => {
    const t = subs.get(id);
    t?.delete(fn);
    if (t && !t.size) subs.delete(id);
  };
}

/** Whether anything listens to this receiver (its audio is decoded for it even with the speaker off). */
export function wanted(id: number): boolean {
  return subs.has(id);
}

/** A block of a receiver's audio (from the receive audio path). */
export function emit(id: number, data: Float32Array, channels: number, discontinuity: boolean, utcMs = NaN): void {
  const s = subs.get(id);
  if (!s) return;
  for (const fn of [...s]) {
    try {
      fn(data, channels, 48000, discontinuity, utcMs);
    } catch (e) {
      console.warn('receiver audio listener', e);
    }
  }
}
