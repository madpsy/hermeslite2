// The receiver project's tests (audio_extensions/ft8/parser_test.go), case for case; then the steps (who to, and what).
import { describe, expect, it } from 'vitest';
import { extractCallsignLocator, isCq, isValidCallsign, isValidGridLocator, normalizeCallsign, stepsOf } from './ftmsg';

describe("the receiver project's FT8 message parsing, ported", () => {
  it('TestIsValidCallsign', () => {
    const valid = ['DM4KJ', '4X5JK', '8S7DL', 'DP75BAC', 'EG1UME', '3DA0XY', 'TJ1GD/P', 'R9KC/6', 'HB9SPACE', 'GB2025ROSE', 'OL900CO', 'OZ/DG1ATN', 'ON/DL5RMH', 'F/G4ABC', 'VP2E/K1ABC'];
    for (const c of valid) expect(isValidCallsign(c), c).toBe(true);
    const invalid = ['CQ', 'RR73', 'R-09', 'R+05', 'JN53', 'IN97', '-12', '73', '...0556', '<...0556>', 'POTA', '', 'K'];
    for (const c of invalid) expect(isValidCallsign(c), c).toBe(false);
  });

  it('TestNormalizeCallsign', () => {
    const cases: Record<string, string> = { '<II0LOVE>': 'II0LOVE', 'OZ/DG1ATN': 'OZ/DG1ATN', 'R9KC/6': 'R9KC/6', DM4KJ: 'DM4KJ' };
    for (const [i, want] of Object.entries(cases)) expect(normalizeCallsign(i)).toBe(want);
  });

  it('TestExtractCallsignLocator', () => {
    const cases: [string, string, string][] = [
      ['CQ MM3NDH IO86', 'MM3NDH', 'IO86'],
      ['SV3AUW MM3NDH IO86', 'MM3NDH', 'IO86'],
      ['SV3AUW MM3NDH -15', 'MM3NDH', ''],
      ['SV3AUW MM3NDH R-15', 'MM3NDH', ''],
      ['SV3AUW MM3NDH RR73', 'MM3NDH', ''],
      ['CQ DX DL9SFE JN48', 'DL9SFE', 'JN48'],
      ['CQ OZ/DG1ATN', 'OZ/DG1ATN', ''],
      ['CQ ON/DL5RMH', 'ON/DL5RMH', ''],
      ['EA4CFT TJ1GD/P -10', 'TJ1GD/P', ''],
      ['CQ F/G4ABC IN78', 'F/G4ABC', 'IN78'],
      ['F5RRS <...0556> -09', '', ''],
      ['ON1JP <...FB5E> R-12', '', ''],
      ['<PA1GLD> DP75BAC 73', 'DP75BAC', ''],
      ['CQ HB9SPACE JN47', 'HB9SPACE', 'JN47'],
      ['<...> HB9SPACE RR73', 'HB9SPACE', ''],
      ['K1ABC RR73; W9XYZ <KH1/KH7Z> -08', 'KH1/KH7Z', ''],
      ['K1ABC RR73; W9XYZ <...> -08', '', ''],
      ['K1ABC W9XYZ RR99', 'W9XYZ', ''],
      ['K1ABC W9XYZ jn48', 'W9XYZ', ''],
    ];
    for (const [m, call, grid] of cases) expect(extractCallsignLocator(m), m).toEqual([call, grid]);
  });

  it('TestIsValidGridLocator', () => {
    for (const g of ['IO86', 'JN48', 'AA00', 'RQ99']) expect(isValidGridLocator(g), g).toBe(true);
    for (const g of ['RR73', 'RR99', 'RR00', 'RRR', 'R-15', 'R+05', '73', 'jn48', 'Jn48', 'SS99', 'JN48aa', '']) expect(isValidGridLocator(g), g).toBe(false);
  });
});

describe('the QSO steps in a message', () => {
  it('reads who to, and what', () => {
    expect(stepsOf('CQ MM3NDH IO86')).toEqual([]);
    expect(stepsOf('CQ DX DL9SFE JN48')).toEqual([]);
    expect(stepsOf('SV3AUW MM3NDH IO86')).toEqual([{ from: 'MM3NDH', to: 'SV3AUW', kind: 'grid' }]);
    expect(stepsOf('SV3AUW MM3NDH -15')).toEqual([{ from: 'MM3NDH', to: 'SV3AUW', kind: 'report' }]);
    expect(stepsOf('SV3AUW MM3NDH R-15')).toEqual([{ from: 'MM3NDH', to: 'SV3AUW', kind: 'roger' }]);
    expect(stepsOf('SV3AUW MM3NDH R+02')).toEqual([{ from: 'MM3NDH', to: 'SV3AUW', kind: 'roger' }]);
    expect(stepsOf('K1ABC W9XYZ R EN37')).toEqual([{ from: 'W9XYZ', to: 'K1ABC', kind: 'roger' }]);
    expect(stepsOf('SV3AUW MM3NDH RRR')).toEqual([{ from: 'MM3NDH', to: 'SV3AUW', kind: 'rrr' }]);
    expect(stepsOf('SV3AUW MM3NDH RR73')).toEqual([{ from: 'MM3NDH', to: 'SV3AUW', kind: 'rr73' }]);
    expect(stepsOf('<PA1GLD> DP75BAC 73')).toEqual([{ from: 'DP75BAC', to: 'PA1GLD', kind: '73' }]);
    expect(stepsOf('EA4CFT TJ1GD/P -10')).toEqual([{ from: 'TJ1GD/P', to: 'EA4CFT', kind: 'report' }]);
    // a contest exchange: a step, of no stage
    expect(stepsOf('K1ABC W9XYZ 6A WI')).toEqual([{ from: 'W9XYZ', to: 'K1ABC', kind: 'other' }]);
    // unresolved hashes: no step
    expect(stepsOf('F5RRS <...0556> -09')).toEqual([]);
    expect(stepsOf('<...> HB9SPACE RR73')).toEqual([]);
    // the fox's two
    expect(stepsOf('K1ABC RR73; W9XYZ <KH1/KH7Z> -08')).toEqual([
      { from: 'KH1/KH7Z', to: 'K1ABC', kind: 'rr73' },
      { from: 'KH1/KH7Z', to: 'W9XYZ', kind: 'report' },
    ]);
    // free text: none
    expect(stepsOf('TNX BOB 73 GL')).toEqual([]);
    expect([isCq('CQ POTA K1ABC FN42'), isCq('QRZ K1ABC'), isCq('K1ABC CQ1ABC -05')]).toEqual([true, true, false]);
  });
});
