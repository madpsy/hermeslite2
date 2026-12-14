// The operator's transmitted voice for a recogniser: the transmit chain's output (monitor.ts's txTap, 12 kHz) while
// it's on the air in a voice mode, and nothing else (a rehearsal isn't transmitted, nor are a data mode's tones speech).

import { txTap } from '../monitor';
import type { OnAudio } from './host';

const RATE = 12_000;
/** The page hears of the key going down a moment after the first of the audio, and of its going up before the last. */
export const PRE_MS = 400;
export const HANG_MS = 400;
/** Silence given after an over: the audio stops with the key, and it's a pause that ends an utterance. */
export const SILENCE_S = 1.5;

export function txVoice(onAir: () => boolean, tap: Pick<typeof txTap, 'on'> = txTap): OnAudio {
  return (fn) => {
    let held: { x: Float32Array; at: number }[] = [];
    let last = -Infinity;
    let tail: ReturnType<typeof setTimeout> | null = null;
    const send = (x: Float32Array) => fn([x], x.length, RATE);
    const off = tap.on((x) => {
      const now = performance.now();
      if (onAir()) last = now;
      held = held.filter((h) => now - h.at < PRE_MS);
      if (now - last > HANG_MS) {
        held.push({ x: x.slice(), at: now });
        return;
      }
      for (const h of held) send(h.x);
      held = [];
      send(x);
      if (tail) clearTimeout(tail);
      tail = setTimeout(() => {
        tail = null;
        send(new Float32Array(RATE * SILENCE_S));
      }, HANG_MS);
    });
    return () => {
      off();
      if (tail) clearTimeout(tail);
    };
  };
}
