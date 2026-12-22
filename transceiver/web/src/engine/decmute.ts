// A receiver is muted while it decodes a digital mode (nobody wants to hear the tones; the decoder hears them all the
// same), and its sound comes back when the decoder goes. Not for CW, which is listened to. The decoder's spec remembers
// that it was this that muted it (`muted`), so one muted already stays so; one unmuted by hand meanwhile is left alone.

import type { AnyMode, DecoderSpec } from './decoders/spec';
import { modeOf } from './decoders/spec';

export const quiets = (m: AnyMode): boolean => m !== 'cw';

/** A decoder for `mode` starting on a receiver (`mute`: muted now) in place of `had`: the receiver's mute from now on,
 * and whether it's the decoder's doing. */
export function started(mode: AnyMode, had: DecoderSpec | undefined, mute: boolean): { mute: boolean; muted: boolean } {
  const mine = !!had?.muted;
  // (from one digital mode to another: as it is, unmuted by hand or not)
  if (quiets(mode)) return had && quiets(modeOf(had)) ? { mute, muted: mine } : { mute: true, muted: mine || !mute };
  return { mute: mine ? false : mute, muted: false };
}

/** The decoder `spec` stopped: the receiver's mute from now on. */
export const stopped = (spec: DecoderSpec | undefined, mute: boolean): boolean => (spec?.muted ? false : mute);
