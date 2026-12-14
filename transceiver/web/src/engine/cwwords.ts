// A CW word's kind, for the decoder's text: a call sign (letters and a digit, with any /prefix or /suffix); one of the
// words a call is sent with (CQ, DE, TEST, QRZ); another common abbreviation (cwabbr.ts, its meaning shown on hover);
// a report or serial number; or any other word.

import { CW_ABBREVIATIONS } from './cwabbr';

export type WordKind = 'call' | 'key' | 'abbr' | 'report' | 'word';

const KEYS = new Set(['CQ', 'DE', 'TEST', 'QRZ', 'QRZ?']);
const REPORT = /^(5NN|5[1-9][9N]|[0-9TN]{1,4}|5NN[0-9TN]+|599[0-9]+)$/;
const CALL = /^(?:[A-Z0-9]{1,4}\/)?(?:[A-Z]{1,2}\d|\d[A-Z]\d?|[A-Z]\d[A-Z]?)\d?[A-Z]{1,4}(?:\/[A-Z0-9]{1,4})?$/;

export function wordKind(w: string): WordKind {
  if (KEYS.has(w)) return 'key';
  if (Object.prototype.hasOwnProperty.call(CW_ABBREVIATIONS, w)) return 'abbr';
  // (before calls: 5NN is call-shaped)
  if (/\d/.test(w) && REPORT.test(w)) return 'report';
  if (CALL.test(w) && /[A-Z]/.test(w) && /\d/.test(w)) return 'call';
  return 'word';
}

export function meaning(w: string): string | undefined {
  return Object.prototype.hasOwnProperty.call(CW_ABBREVIATIONS, w) ? CW_ABBREVIATIONS[w] : undefined;
}
