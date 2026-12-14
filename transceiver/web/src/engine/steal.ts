// Taking a radio another session holds (Steal, in the Radios list), and losing one that way. The server takes the
// holder off the air, unbinds it (RadioUnbound STOLEN, naming the thief) and binds the radio to the thief. The page
// that lost it says who took it and doesn't take it back by itself: it forgets it as the radio it used last, so
// neither a reconnect nor a reload takes it again; the operator steals it back from the list if they want it.

import { Availability, UnbindReason, type RadioInfo, type RadioUnbound } from '../wire/gen/control_pb';
import { macKey } from './kept';

type Unbound = Pick<RadioUnbound, 'reason' | 'by'>;

/** Who took this page's radio (the other session's name), or null when it went any other way. */
export function takenBy(u: Unbound): string | null {
  return u.reason === UnbindReason.STOLEN ? u.by || 'another session' : null;
}

/** The radio the page used last (its MAC; '' none), once its radio has gone: forgotten if it was stolen. */
export function lastAfter(u: Unbound, last: string): string {
  return takenBy(u) === null ? last : '';
}

/** The radio a page takes by itself once connected: the one it used last, if it's free, or still this session's (held
 *  for it a while after its pages went, as after a server restart or a reload: the server gives it straight back). */
export function autoTake(radios: readonly RadioInfo[], last: string): RadioInfo | undefined {
  if (!last) return undefined;
  return radios.find((r) => macKey(r.mac) === last && (r.availability === Availability.AVAILABLE || (r.availability === Availability.IN_USE && !!r.holder?.you)));
}

/** Whether the list offers to steal this radio: another session holds it (not starting) and this page may. */
export function canSteal(r: RadioInfo, access: 'full' | 'listen' | 'none'): boolean {
  return access === 'full' && r.availability === Availability.IN_USE && !r.holder?.you && r.engineReason !== 'starting';
}
