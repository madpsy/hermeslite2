import { describe, expect, it } from 'vitest';
import { Mode, TxModeKind, TxProfile } from '../wire/gen/control_pb';
import { family, flat, profileDefault, profileFor, profileTakes, profileWhyNot, radeCallProblem, txMode } from './txmode';

describe('txmode', () => {
  it('maps receiver modes', () => {
    expect(txMode(Mode.USB, false)).toBe(TxModeKind.TX_USB);
    expect(txMode(Mode.LSB, true)).toBe(TxModeKind.TX_DIGL);
    expect(txMode(Mode.SAM, false)).toBe(TxModeKind.TX_AM);
    expect(txMode(Mode.CWL, false)).toBe(TxModeKind.TX_CW);
    expect(txMode(undefined, false)).toBeNull();
  });
  it('sends RADE on its passband’s side, whatever the data switch', () => {
    expect(txMode(Mode.RADE, false, 3_000)).toBe(TxModeKind.TX_DIGU);
    expect(txMode(Mode.RADE, true, -100)).toBe(TxModeKind.TX_DIGL);
    expect(txMode(Mode.RADE, false)).toBe(TxModeKind.TX_DIGU);
  });
  it('keeps RADE a family of its own, flat like data', () => {
    expect(family(TxModeKind.TX_DIGU, true)).toBe('rade');
    expect(family(TxModeKind.TX_DIGU)).toBe('data');
    expect(family(TxModeKind.TX_LSB)).toBe('ssb');
    expect(family(null, true)).toBe('ssb');
    expect(flat('rade') && flat('data') && !flat('ssb')).toBe(true);
  });
  it('checks the callsign as the server does', () => {
    expect(radeCallProblem(' m9psy ')).toBeNull();
    expect(radeCallProblem('G4ABC/P')).toBeNull();
    expect(radeCallProblem('')).toMatch(/Station/);
    expect(radeCallProblem('M9PSY-1')).toMatch(/‘-’/);
    expect(radeCallProblem('M9PSY/PORT')).toMatch(/at most 8/);
    // V2 carries compound calls whole, to 32 characters
    expect(radeCallProblem('M9PSY/PORT', 2)).toBeNull();
    expect(radeCallProblem('VE3/KG6AOV/MM', 2)).toBeNull();
    expect(radeCallProblem('A'.repeat(33), 2)).toMatch(/RADEV2 sends at most 32/);
    expect(radeCallProblem('G4 ABC', 2)).toMatch(/‘ ’/);
  });

  // The server's table (dsp::tx::Profile::supports, tested in profiles_by_mode): the same lists.
  const P = TxProfile;
  const BUILT_IN = [P.PROFILE_FULL, P.PROFILE_ESSB, P.PROFILE_RAGCHEW, P.PROFILE_DX, P.PROFILE_CONTEST, P.PROFILE_DATA];
  const takes = (m: TxModeKind) => BUILT_IN.filter((p) => profileTakes(p, m));

  it('has the profiles each mode takes, as the server has them', () => {
    expect(takes(TxModeKind.TX_USB)).toEqual([P.PROFILE_FULL, P.PROFILE_ESSB, P.PROFILE_RAGCHEW, P.PROFILE_DX, P.PROFILE_CONTEST]);
    expect(takes(TxModeKind.TX_LSB)).toEqual(takes(TxModeKind.TX_USB));
    expect(takes(TxModeKind.TX_AM)).toEqual([P.PROFILE_FULL, P.PROFILE_ESSB, P.PROFILE_RAGCHEW, P.PROFILE_DX]);
    expect(takes(TxModeKind.TX_FM)).toEqual([P.PROFILE_FULL, P.PROFILE_RAGCHEW, P.PROFILE_DX, P.PROFILE_DATA]);
    expect(takes(TxModeKind.TX_DIGU)).toEqual([P.PROFILE_DATA]);
    expect(takes(TxModeKind.TX_CW)).toEqual([]);
    for (const m of [TxModeKind.TX_USB, TxModeKind.TX_DIGL, TxModeKind.TX_AM, TxModeKind.TX_FM]) {
      expect(profileTakes(profileDefault(m), m)).toBe(true);
      expect(profileTakes(P.PROFILE_CUSTOM, m)).toBe(true);
    }
    expect(profileFor(P.PROFILE_ESSB, TxModeKind.TX_FM)).toBe(P.PROFILE_FULL);
    expect(profileFor(P.PROFILE_CONTEST, TxModeKind.TX_AM)).toBe(P.PROFILE_FULL);
    expect(profileFor(P.PROFILE_FULL, TxModeKind.TX_DIGU)).toBe(P.PROFILE_DATA);
    expect(profileFor(P.PROFILE_DX, TxModeKind.TX_FM)).toBe(P.PROFILE_DX);
  });

  it('judges each button by the mode it would put the transmitter in', () => {
    // USB: Data is the way into DIGU, the voice profiles back out of it.
    expect(BUILT_IN.map((p) => profileWhyNot(p, Mode.USB))).toEqual([null, null, null, null, null, null]);
    expect(profileWhyNot(P.PROFILE_CONTEST, Mode.AM)).toMatch(/CESSB/);
    expect(profileWhyNot(P.PROFILE_DATA, Mode.SAM)).toMatch(/AM has no data mode/);
    expect(profileWhyNot(P.PROFILE_ESSB, Mode.FM)).toMatch(/12.5 kHz/);
    expect(profileWhyNot(P.PROFILE_DATA, Mode.FM)).toBeNull();
    // RADE: Data alone.
    expect(BUILT_IN.filter((p) => profileWhyNot(p, Mode.RADE) === null)).toEqual([P.PROFILE_DATA]);
    expect(profileWhyNot(P.PROFILE_FULL, Mode.RADE, -1)).toMatch(/RADE/);
    expect(profileWhyNot(P.PROFILE_FULL, Mode.CWU)).toMatch(/CW/);
  });
});
