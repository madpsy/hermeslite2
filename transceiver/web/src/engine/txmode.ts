// The transmit mode for the transmitter's receiver, and the kind of mode it is (each kind keeps its own settings).
import { Mode, TxModeKind, TxProfile } from '../wire/gen/control_pb';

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

/** Whether a built-in profile suits a transmit mode, the server's table (`dsp::tx::Profile::supports`): SSB every
 *  voice profile; AM all but Contest; FM Full, Rag-chew, DX and Data; the data modes (RADE too) Data alone; CW none.
 *  Custom (the settings as they are) everywhere but CW. */
export function profileTakes(p: TxProfile, m: TxModeKind | null): boolean {
  const P = TxProfile;
  switch (m) {
    case TxModeKind.TX_USB:
    case TxModeKind.TX_LSB:
      return p !== P.PROFILE_DATA;
    case TxModeKind.TX_DIGU:
    case TxModeKind.TX_DIGL:
      return p === P.PROFILE_DATA || p === P.PROFILE_CUSTOM;
    case TxModeKind.TX_AM:
      return p !== P.PROFILE_CONTEST && p !== P.PROFILE_DATA;
    case TxModeKind.TX_FM:
      return p !== P.PROFILE_ESSB && p !== P.PROFILE_CONTEST;
    default:
      return false;
  }
}

/** A mode's own profile: Data in the data modes, Full otherwise. */
export function profileDefault(m: TxModeKind | null): TxProfile {
  return m === TxModeKind.TX_DIGU || m === TxModeKind.TX_DIGL ? TxProfile.PROFILE_DATA : TxProfile.PROFILE_FULL;
}

/** The profile itself if the mode takes it, else the mode's own. */
export function profileFor(p: TxProfile, m: TxModeKind | null): TxProfile {
  return profileTakes(p, m) ? p : profileDefault(m);
}

/** Why a profile's button can't be chosen with the receiver in this mode (null: it can). Data and the voice
 *  profiles move between SSB and its data mode, so each is judged by the mode it would put the transmitter in. */
export function profileWhyNot(p: TxProfile, m: Mode | undefined, highHz?: number): string | null {
  const to = txMode(m, p === TxProfile.PROFILE_DATA, highHz);
  if (to === null) return 'this mode can’t transmit';
  if (profileTakes(p, to)) return null;
  if (to === TxModeKind.TX_CW) return 'CW doesn’t use the audio chain';
  if (m === Mode.RADE) return 'RADE’s encoder takes the voice as it comes (only its mic gain, Input NR and leveller)';
  if (p === TxProfile.PROFILE_DATA) return 'AM has no data mode';
  if (p === TxProfile.PROFILE_CONTEST) return 'its deep clipping needs SSB (AM and FM have no CESSB to keep it clean)';
  if (p === TxProfile.PROFILE_ESSB) return 'its 4 kHz audio overfills a 12.5 kHz FM channel';
  return 'not in this mode';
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
