// What an FT8/FT4 message says: who sent it and the grid they sent, ported from the receiver project's FT8 extension
// (the receiver project's audio_extensions/ft8/parser.go: extractCallsignLocator, isValidCallsign, normalizeCallsign,
// isValidGridLocator), step for step, with its tests; and, for following QSOs, who it's sent to and what it is
// (a grid, a report, a roger, a sign-off), in the same position-based way.

// Callsign pattern (basic validation). Both compound forms are allowed, because both are on the air every day:
// suffix (TJ1GD/P, R9KC/6), the operator's own call, qualified; prefix (OZ/DG1ATN, F/G4ABC), a visitor working from
// another entity. The suffix after the digit runs to seven characters (special event calls: HB9SPACE, GB2025ROSE).
const callsignPattern = /^([A-Z0-9]{1,4}\/)?[A-Z0-9]{1,3}[0-9][A-Z0-9]{0,6}[A-Z](\/[A-Z0-9]{1,4})?$/;

// Grid locator pattern (4 characters for FT8)
const gridPattern = /^[A-R]{2}[0-9]{2}$/;

// Contest exchanges that appear after CQ
const contestExchanges = new Set(['DX', 'NA', 'SA', 'EU', 'AF', 'AS', 'OC', 'FD', 'WW', 'TEST']);

const fieldsOf = (message: string) => message.trim().split(/\s+/).filter(Boolean);

/** The transmitter's callsign and grid locator of an FT8 message (position-based: some strings can be both a
 * callsign and a grid). '' for either it hasn't.
 *
 *   CQ MM3NDH IO86       → MM3NDH, IO86
 *   SV3AUW MM3NDH IO86   → MM3NDH, IO86
 *   SV3AUW MM3NDH -15    → MM3NDH, ''
 *   <...> DL9SFE JN48    → DL9SFE, JN48 */
export function extractCallsignLocator(message: string): [string, string] {
  const fields = fieldsOf(message);
  if (fields.length < 2) return ['', ''];
  let transmitterCall = '';
  let locator = '';
  let callIndex = 1;
  let gridIndex = 2;
  if (fields[0] === 'CQ' || fields[0] === 'CQ_') {
    // A contest exchange after CQ ("CQ DX", "CQ OC"), or anything else that isn't a callsign ("CQ VK LA2JKA"):
    // the transmitter is field[2], the grid field[3]
    if (fields.length >= 3 && contestExchanges.has(fields[1]!.toUpperCase())) {
      callIndex = 2;
      gridIndex = 3;
    } else if (fields.length >= 3 && !isValidCallsign(fields[1]!)) {
      callIndex = 2;
      gridIndex = 3;
    }
  } else if (fields.length >= 4 && fields[1] === 'RR73;') {
    // DXpedition (Fox/Hound): the fox ends one QSO and starts the next in one transmission, "K1ABC RR73; W9XYZ
    // <KH1/KH7Z> -08". The fox is field[3]; there is no grid.
    callIndex = 3;
    gridIndex = -1;
  }
  // (otherwise, "<...>" first or a directed message: the transmitter field[1], the grid field[2])
  if (fields.length > callIndex && isValidCallsign(fields[callIndex]!)) transmitterCall = normalizeCallsign(fields[callIndex]!);
  if (gridIndex >= 0 && fields.length > gridIndex && isValidGridLocator(fields[gridIndex]!)) locator = fields[gridIndex]!;
  return [transmitterCall, locator];
}

/** The angle brackets a hashed callsign is printed in stripped, and nothing else (cty.dat is built for whole
 * callsigns: R9KC/6 and OZ/DG1ATN resolve as they are). */
export function normalizeCallsign(call: string): string {
  return call.replace(/^[<>]+|[<>]+$/g, '');
}

/** Whether a string looks like an amateur radio callsign. */
export function isValidCallsign(s: string): boolean {
  s = s.replace(/^[<>]+|[<>]+$/g, '');
  if (s.length < 3 || s.length > 15) return false;
  return callsignPattern.test(s.toUpperCase());
}

/** Whether a string looks like a Maidenhead locator as FT8 sends one (4 characters, capitals; not the RR field: RR73
 * is a sign-off, and its other squares are at the North Pole). */
export function isValidGridLocator(s: string): boolean {
  if (s.length !== 4) return false;
  if (s.startsWith('RR') || s === 'RRR' || s.startsWith('R-') || s.startsWith('R+') || s === '73') return false;
  return gridPattern.test(s);
}

// -------------------------------------------------------------------------------------- who to, and what it says

/** What a message is in a QSO: CQ; a grid (a call or its answer); a report; a roger (R and a report, or R and a grid);
 * RRR or RR73; 73; or something else (contest exchanges, free text). */
export type Kind = 'cq' | 'grid' | 'report' | 'roger' | 'rrr' | 'rr73' | '73' | 'other';

/** One step of a QSO: `from` to `to`, saying `kind`. */
export interface Step {
  from: string;
  to: string;
  kind: Kind;
}

const kindOfWords = (w: string[]): Kind => {
  const a = w[0] ?? '';
  if (!a) return 'other';
  if (isValidGridLocator(a)) return 'grid';
  if (/^[+-]\d\d$/.test(a)) return 'report';
  if (/^R[+-]\d\d$/.test(a)) return 'roger';
  if (a === 'R' && w[1] && isValidGridLocator(w[1])) return 'roger';
  if (a === 'RRR') return 'rrr';
  if (a === 'RR73') return 'rr73';
  if (a === '73') return '73';
  return 'other';
};

/** The QSO steps in a message: none for a CQ (or one from a call not known); one for a directed message; two for a
 * fox's ("K1ABC RR73; W9XYZ <KH1/KH7Z> -08": RR73 to K1ABC, a report to W9XYZ). A hashed call not resolved ("<...>")
 * is no call: no step. */
export function stepsOf(message: string): Step[] {
  const f = fieldsOf(message);
  const [from] = extractCallsignLocator(message);
  if (!from || f.length < 2) return [];
  if (f[0] === 'CQ' || f[0] === 'CQ_' || f[0] === 'QRZ') return [];
  if (f.length >= 4 && f[1] === 'RR73;') {
    const out: Step[] = [];
    if (isValidCallsign(f[0]!)) out.push({ from, to: normalizeCallsign(f[0]!), kind: 'rr73' });
    if (isValidCallsign(f[2]!)) out.push({ from, to: normalizeCallsign(f[2]!), kind: kindOfWords(f.slice(4)) });
    return out;
  }
  if (!isValidCallsign(f[0]!)) return [];
  return [{ from, to: normalizeCallsign(f[0]!), kind: kindOfWords(f.slice(2)) }];
}

/** Whether a message is a CQ (or QRZ). */
export const isCq = (message: string): boolean => /^(CQ|CQ_|QRZ)\b/.test(message.trim());
