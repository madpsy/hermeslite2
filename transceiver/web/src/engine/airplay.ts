// A recording played on the air: the recordings window's player hands its audio to the transmit panel, which keys
// the transmitter for it and sends it as the mic's frames (the server's TX chain processes it, as it does speech).
// The panel registers itself while it's there; the player asks it, keys through it, and is told to stop by it
// (another keying, the radio lost, the panel gone).

export interface Air {
  /** Why a recording can't go on the air now ('' if it can): nothing else may be transmitting. */
  why(): string;
  /** Key the transmitter for the recording (on) or let it go. */
  key(on: boolean): void;
  /** A 20 ms frame (960 samples, 48 kHz mono), sent now. */
  inject(frame: Float32Array): void;
}

let air: Air | null = null;
let stopper: (() => void) | null = null;

/** The transmit panel, while it's there (null: gone, and a recording on the air stops). */
export function register(a: Air | null): void {
  air = a;
  if (!a) stop();
}

export function get(): Air | null {
  return air;
}

/** Why a recording can't go on the air now ('' if it can). */
export function why(): string {
  return air ? air.why() : 'There’s no transmitter here: the transmit panel isn’t open';
}

/** The player on the air: told to stop (`stop`) when the transmitter is wanted elsewhere. */
export function playing(stop: (() => void) | null): void {
  stopper = stop;
}

/** Stop the recording on the air, if one is. */
export function stop(): void {
  const s = stopper;
  stopper = null;
  s?.();
}
