// When the page follows who hears me (engine/hearing.ts): while any FT8 or FT4 decoder of the page's runs, or a window
// that shows it is open (the FT QSO window), for the call FT goes out as (the logbook's own where it has one, else
// the session's). One follower: the decoders' badges, the candidates, the hunt and the Hearing map all read the same.

import * as host from './decoders/host';
import * as H from './hearing';
import * as LB from './logbook';
import { loadStation, onStation } from './station';

let wants = 0;
let following = '';
let stop: (() => void) | null = null;

/** The call FT goes out as. */
export const ftCall = (): string => LB.myStation(loadStation()).call.trim().toUpperCase();

function check(): void {
  const call = wants > 0 || host.ftInstances().length > 0 ? ftCall() : '';
  if (call === following) return;
  stop?.();
  stop = null;
  following = call;
  if (call) stop = H.follow(call);
}

/** A window wants it followed while it's open: the function given lets go. */
export function want(): () => void {
  wants++;
  check();
  let done = false;
  return () => {
    if (done) return;
    done = true;
    wants--;
    check();
  };
}

/** Followed as the decoders and the station come and go. */
export function start(): () => void {
  const offs = [host.onChange(check), onStation(check), LB.onChange(check)];
  check();
  return () => {
    for (const f of offs) f();
    stop?.();
    stop = null;
    following = '';
  };
}
