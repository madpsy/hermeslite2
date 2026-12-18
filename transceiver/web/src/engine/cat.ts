// CAT's view of the radio: Hamlib's mode names for ours, and back.

import { Mode } from '../wire/gen/control_pb';

/** A receiver's mode (and the transmitter's data setting, for SSB) as Hamlib names it (`lsb`: RADE on the lower
 *  sideband, its passband below the carrier). */
export function toHamlib(m: Mode | undefined, data: boolean, lsb = false): string {
  switch (m) {
    case Mode.USB:
      return data ? 'PKTUSB' : 'USB';
    case Mode.LSB:
      return data ? 'PKTLSB' : 'LSB';
    case Mode.CWU:
      return 'CW';
    case Mode.CWL:
      return 'CWR';
    case Mode.AM:
      return 'AM';
    case Mode.SAM:
      return 'AMS';
    case Mode.FM:
      return 'FM';
    case Mode.RADE:
      // (programs know nothing of RADE: digital on its sideband, as FreeDV's radios are set)
      return lsb ? 'PKTLSB' : 'PKTUSB';
    default:
      return 'USB';
  }
}

/** A Hamlib mode as ours: the receiver's mode and whether the transmitter sends data (null: not one we have). */
export function fromHamlib(name: string): { mode: Mode; data: boolean } | null {
  switch (name.toUpperCase()) {
    case 'USB':
      return { mode: Mode.USB, data: false };
    case 'LSB':
      return { mode: Mode.LSB, data: false };
    case 'PKTUSB':
      return { mode: Mode.USB, data: true };
    case 'PKTLSB':
      return { mode: Mode.LSB, data: true };
    case 'CW':
      return { mode: Mode.CWU, data: false };
    case 'CWR':
      return { mode: Mode.CWL, data: false };
    case 'AM':
      return { mode: Mode.AM, data: false };
    case 'AMS':
      return { mode: Mode.SAM, data: false };
    case 'FM':
      return { mode: Mode.FM, data: false };
    default:
      return null;
  }
}

/** Hamlib's error codes, as the browser answers them. */
export const OK = 0;
export const EINVAL = -1;
export const ERJCTED = -9;
export const ENAVAIL = -11;
