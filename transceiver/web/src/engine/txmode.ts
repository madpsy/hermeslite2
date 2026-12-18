// The transmit mode for the transmitter's receiver, and the kind of mode it is (each kind keeps its own settings).
import { Mode, TxModeKind } from '../wire/gen/control_pb';

/** The transmit mode for a receiver's mode (none: this mode can't transmit). RADE goes out as DIGU or DIGL, the
 *  side its passband is on (below the carrier: LSB, FreeDV's rule: `rade/sideband.ts`). */
export function txMode(m: Mode | undefined, data: boolean, highHz?: number): TxModeKind | null {
  switch (m) {
    case Mode.USB:
      return data ? TxModeKind.TX_DIGU : TxModeKind.TX_USB;
    case Mode.LSB:
      return data ? TxModeKind.TX_DIGL : TxModeKind.TX_LSB;
    case Mode.AM:
    case Mode.SAM:
      return TxModeKind.TX_AM;
    case Mode.FM:
      return TxModeKind.TX_FM;
    case Mode.CWU:
    case Mode.CWL:
      return TxModeKind.TX_CW;
    case Mode.RADE:
      return (highHz ?? 1) <= 0 ? TxModeKind.TX_DIGL : TxModeKind.TX_DIGU;
    default:
      return null;
  }
}

/** The kind of mode: 'cw', 'am', 'fm', 'data', 'rade' or 'ssb'. */
export function family(m: TxModeKind | null, rade = false): string {
  if (rade && m !== null) return 'rade';
  return m === TxModeKind.TX_CW ? 'cw' : m === TxModeKind.TX_AM ? 'am' : m === TxModeKind.TX_FM ? 'fm' : m === TxModeKind.TX_DIGU || m === TxModeKind.TX_DIGL ? 'data' : 'ssb';
}

/** A flat chain: data and RADE (the voice stages bypassed; RADE's mic gain and Input NR are its encoder's). */
export const flat = (fam: string) => fam === 'data' || fam === 'rade';

/** Why RADE can't send this callsign (null: it can), the server's rule (`rade::callsign`): 1 to 8 of letters, digits
 *  and `/` in V1 (its end-of-over frame), up to 32 in V2 (streamed through the over). */
export function radeCallProblem(call: string, version: 1 | 2 = 1): string | null {
  const c = call.trim().toUpperCase();
  if (!c) return 'RADE sends your callsign with each over: set it in Station';
  const bad = [...c].find((ch) => !/[A-Z0-9/]/.test(ch));
  if (bad) return `RADE can’t send ‘${bad}’ in a callsign (${c}): letters, digits and / only`;
  const max = version === 2 ? 32 : 8;
  if (c.length > max) return `RADE${version === 2 ? 'V2' : 'V1'} sends at most ${max} characters of callsign (${c} is ${c.length})`;
  return null;
}
