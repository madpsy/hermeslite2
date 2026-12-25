// The transmitter's controls for other parts of the page (CAT, hardware controllers): the Transmit panel registers
// them.

import type { KeyerMode, Paddle } from '../engine/keyer';

export interface TxCtl {
  /** Let go of everything that keys ('all'), or of the test tones and the rehearsal ('tests'): the window their
   * controls were in has gone. */
  drop(what: 'all' | 'tests'): void;
  /** The transmitter sends data (DIGU/DIGL: the flat chain). */
  data(): boolean;
  setData(on: boolean): void;
  xitHz(): number;
  setXitHz(hz: number): void;
  /** PTT from CAT (`own`: with the program's own audio, TCI, in place of the microphone): null if done, else why
   * not. */
  catPtt(on: boolean, own: boolean): string | null;
  /** Whether CAT may key now (a radio that transmits; the microphone on for voice). */
  canPtt(): boolean;
  /** Whether a program may key with its own audio (a radio that transmits, not CW). */
  canTx(): boolean;
  tune(): boolean;
  /** The tune carrier from CAT: null if done, else why not. */
  catTune(on: boolean): string | null;
  /** The microphone's stream while it's on (null: off). */
  micStream(): MediaStream | null;
  powerW(): number;
  /** The longest over there may be now, s (NaN: not known). */
  overS(): number;
  swr(): number;
  /** The drive now: the digital level (dB, ≤ 0) and the radio's 4-bit drive (0–15); null: not known yet. */
  drive(): { driveDb: number; drive4: number } | null;
  /** The drive kept for the band `hz` is on, while drive is kept by band and the transmitter is set for another; null:
   * as it's set. */
  driveFor(hz: number): { driveDb: number; drive4: number } | null;
  /** CW text to send at `wpm` (0: the set speed): null if given to the transmitter, else why not. */
  cwSend(text: string, wpm: number): string | null;
  /** Stop sending: what's queued is dropped. */
  cwStop(): void;
  /** The receiver the transmitter sends CW on (null: not in CW). */
  cwOn(): number | null;
  /** The set CW speed, WPM, and setting it. */
  cwWpm(): number;
  setCwWpm(wpm: number): void;
  /** The drive's digital level, dB (−40..0), as its control sets it. */
  setDriveDb(db: number): void;
  /** A controller's paddle contact (swapped already) down or up, keyed by a keyer of its own in `mode`, at the set
   * speed and weight: the same edges, sidetone and refusals as the page's paddles. */
  paddle(p: Paddle, down: boolean, mode: KeyerMode): void;
  /** That keyer let go (both contacts up, anything queued dropped). */
  paddleStop(): void;
  /** What the transmitter is doing, for a controller's lights. */
  lights(): { vox: boolean; cw: boolean; tuning: boolean; amp: boolean; fault: boolean };
}

let ctl: TxCtl | null = null;

export function register(c: TxCtl | null): void {
  ctl = c;
}

export function get(): TxCtl | null {
  return ctl;
}
