// The transmitter's controls for other parts of the page (CAT): the Transmit panel registers them.

export interface TxCtl {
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
  swr(): number;
}

let ctl: TxCtl | null = null;

export function register(c: TxCtl | null): void {
  ctl = c;
}

export function get(): TxCtl | null {
  return ctl;
}
