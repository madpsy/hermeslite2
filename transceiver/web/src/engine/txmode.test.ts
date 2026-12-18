import { describe, expect, it } from 'vitest';
import { Mode, TxModeKind } from '../wire/gen/control_pb';
import { family, flat, radeCallProblem, txMode } from './txmode';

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
});
