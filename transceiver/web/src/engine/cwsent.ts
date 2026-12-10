// CW sent: text the transmitter is given to send, told to whoever shows it (the CW decoder on the transmitting receiver
// shows it as its own lines, so its text reads as a conversation), with when each character will have gone out.

import { runs } from './sidetone';

export interface Sent {
  /** The receiver the transmitter is on. */
  rx: number;
  text: string;
  wpm: number;
  /** When the text is given to the transmitter, ms (Date.now()). */
  atMs: number;
}

export type SentEvent = { type: 'text'; sent: Sent } | { type: 'stop'; atMs: number };

const subs = new Set<(e: SentEvent) => void>();

export function on(fn: (e: SentEvent) => void): () => void {
  subs.add(fn);
  return () => subs.delete(fn);
}

export function emit(e: SentEvent): void {
  for (const f of subs) f(e);
}

/** Each character's end, ms from the text's start, keyed as the server's keyer does (a prosign `<..>`'s characters
 * end with it; characters with no code take no time). */
export function charEnds(text: string, wpm: number): number[] {
  const dit = 1200 / Math.min(60, Math.max(5, wpm));
  const out: number[] = [];
  let t = 0;
  const cs = [...text];
  for (let i = 0; i < cs.length; i++) {
    let unit = cs[i]!;
    let j = i;
    if (unit === '<') {
      const e = cs.indexOf('>', i);
      if (e > i) {
        unit = cs.slice(i, e + 1).join('');
        j = e;
      }
    }
    t += runs(unit).reduce((a, r) => a + r[1], 0) * dit;
    for (let k = i; k <= j; k++) out.push(t);
    i = j;
  }
  return out;
}
