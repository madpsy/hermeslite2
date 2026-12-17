// Which receivers' audio this page uses, for the server: a receiver's NR (costly: a good part of a core) runs only
// while someone uses its audio. Used: heard (its level above nothing, played here or on the server computer's own
// device), or taken in the page whatever the mix (a decoder, a transcription: rxtap).

import * as rxtap from './rxtap';

/** The receivers used, in order: heard at `gains`, or listened to. */
export function used(ids: number[], gains: ReadonlyMap<number, { gain: number }>, wanted: (id: number) => boolean = rxtap.wanted): number[] {
  return ids.filter((id) => (gains.get(id)?.gain ?? 0) > 0 || wanted(id)).sort((a, b) => a - b);
}

/** What was last sent on this connection: its receivers and those used (cleared when it's a new one). */
let last = '';

export function reset(): void {
  last = '';
}

/** The page's receivers and those it uses, sent if either changed since last sent (a receiver new since then is
 * used at the server until it's told). */
export function sync(ids: number[], heard: number[], send: (m: { case: 'rxHeard'; value: { receiverIds: number[] } }) => void): void {
  const key = `${[...ids].sort((a, b) => a - b).join(',')}|${heard.join(',')}`;
  if (key === last) return;
  last = key;
  send({ case: 'rxHeard', value: { receiverIds: heard } });
}

/** The NR button's tooltip: its load as the server says (a share of a core; −1 it stood aside; 0 resting, nobody
 * using the receiver's audio), undefined while it says nothing. */
export function nrTitle(on: boolean, load: number | undefined): string {
  if (load === -1) return 'Noise reduction stood aside: this computer couldn’t keep up (it tries again once this receiver has gone unheard for a while, or turn it off and on)';
  if (load === undefined) return 'Noise reduction';
  if (on && load === 0) return 'Noise reduction: resting while nothing uses this receiver’s audio (it starts when it’s heard, decoded or transcribed)';
  return `Noise reduction: ${Math.round(load * 100)}% of a core`;
}
