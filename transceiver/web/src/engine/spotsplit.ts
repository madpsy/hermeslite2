// Where a spotted station listens, from the spot's comment: "UP 2", "UP 5-10", "DN 1.5", "5 UP", "QSX 14025.5",
// "QSX 7.205", "QSX 205", a bare "UP". A wrong split transmits on top of someone, so whatever reads as ordinary words
// ("TNX UP LATE", "QSL UP TO JUNE", "SIG UP 10 DB"), a height, a time, a grid square or a speed gives none, and so
// does anything ambiguous, off the band, or further away than anyone listens.

import { bandOf } from './logfields';
import { spotModeGroup } from './worked';

/** The furthest "UP" or "DOWN" believed (kHz), and the furthest QSX: 40 m's and 80 m's phone splits. */
const MAX_OFFSET_KHZ = 30;
const MAX_QSX_HZ = 300_000;
/** A bare "UP": how far, in CW and in phone (kHz). */
const PLAIN_CW_KHZ = 1;
const PLAIN_PHONE_KHZ = 5;

/** FT8's and FT4's dial frequencies (kHz): a spot there naming no mode is one of theirs. */
const FT_KHZ = [1840, 3573, 3575, 5357, 7047.5, 7074, 10136, 10140, 14074, 14080, 18100, 18104, 21074, 21140, 24915, 24919, 28074, 28180, 50313, 50318];

const DATA_WORDS = /\b(FT8|FT4|FT2|FST4W?|F\/H|HOUND|MSHV|RTTY|PSK\d*|JS8|MFSK|SSTV|DIGI|OLIVIA|JTTY|VARAC)\b/;

/** What can stand beside a bare "UP" and leave it meaning a split. */
const BESIDE =
  /^(5\d\+?|[3-5]\d9\+*|5NN|CW|SSB|USB|LSB|PHONE|CQ|CQING|QRZ\??|SPLIT|TNX|TKS|THX|THANKS|TU|73S?|GL|GUD|GOOD|FB|NICE|LOUD|STRONG|BIG|WEAK|EASY|FAST|PSE|PLS|DX|OP|EU|NA|SA|AF|OC|JA|USA|QRP|POTA|SOTA|WWFF|IOTA|UP|[A-Z]{2}-\d{3}|[A-Z0-9]{1,4}-\d{4,5}|[A-Z0-9]{1,8}\/[A-Z]{2}-\d{3})$/;
const BEFORE = /^(QSX|LISTENING|LISTENS|LISTNING|LISTEN|LSN|LSNG|LSTN|LSTNG|LIS|LSTNS|RX|WKD|WRKD|WORKED|WORKS|WORKING|WKG|QSO)$/;
const AFTER = /^(ONLY|VIA|LISTENING|PILEUP|PILE|HUGE|HVY|NOT|BUT|ES)$/;

/** Words before "UP 5" that make it something else: a move, a level, a mast, the band. */
const NOT_BEFORE =
  /^(QSY|QSYD|QSYED|QSYING|MOVE|MOVED|MOVING|MVD|WENT|GO|GOING|GOES|GONE|SET|SETTING|BACK|WAKE|GET|GOT|PICK|PICKED|SPEED|POWER|PWR|SIG|SIGS|SIGNAL|SIGNALS|SNR|CONDX|BAND|BANDS|COME|COMES|COMING|CAME|START|STARTED|WARM|WARMING|SHOW|SHOWING|ANT|ANTENNA|MAST|TOWER|BEAM|DIPOLE|VERTICAL|WIRE|YAGI|LOOP|QRM|QRN|NOISE|SPLATTER|TUNE|TUNING|TUNER|DRIFT|DRIFTS|DRIFTING|STEP|HOLD|ADD|ADDS|END|ENDED|MAKE|PILE|NOT|NO|IS|WAS|SFI|MUF)$/;
/** ...and after its number: a unit that isn't kHz. */
const UNIT =
  /^(M|MM|MTR|MTRS|METER|METERS|METRES|FT|FEET|KM|MI|MILES|MIN|MINS|MINUTES|HR|HRS|H|HOUR|HOURS|S|SEC|SECS|DAY|DAYS|WEEKS?|YEARS?|YRS|AM|PM|Z|UTC|GMT|DB|DBM|DBS|S-UNITS?|UNITS?|W|WATT|WATTS|KW|WPM|HZ|MHZ|EL|ELE|ELEMENTS?|%|DEG|DATE|PTS|POINTS|QSOS?|TIMES|X|STATIONS|BANDS|SPOTS|PARKS?|STNS|CALLERS|U|YOU|ME)$/;
/** Before a number that comes before "UP" ("NR 5 UP"): the number isn't the split's. */
const NUMBERED = /^(NR|NO|NUMBER|ZONE|ZN|AREA|CALL|S|R|RST|DAY|PART|ON|AT|SINCE|OP|OF|CALLING|#)$/;

const NUM = String.raw`\d+(?:\.\d+)?`;
const RANGE = new RegExp(`^(${NUM})(?:(?:-|/)(${NUM}))*(?:KHZ|KCS?|K)?$`);

/** The comment as words: capitals, "UP2" and "5UP" apart, ranges closed up ("5 TO 10" is "5-10"), decimal commas as
 * points, the punctuation gone. */
function words(comment: string): string[] {
  return comment
    .toUpperCase()
    .replace(/[–—~]/g, '-')
    // ("DN70" is a grid square)
    .replace(/\bDN(?=\d\d(?![\d.\-/]))/g, 'GRID')
    .replace(/\b(UP|DN|DOWN|QSX)[:=]?(?=[\d+])/g, '$1 ')
    .replace(new RegExp(String.raw`(^|[\s,;(])(${NUM}(?:-${NUM})?)(UP|DN|DOWN)(?![A-Z0-9])`, 'g'), '$1$2 $3')
    .replace(/(\d{4,5}),(\d{1,2})(?!\d)/g, '$1.$2')
    .replace(/\b(QSX\s+\d{1,2}),(\d{3})(?!\d)/g, '$1.$2')
    .replace(/\b((?:UP|DN|DOWN)\s+\d),5(?!\d)/g, '$1.5')
    .replace(new RegExp(String.raw`\b(UP|DN|DOWN|QSX)\s+(${NUM})\s*(?:-|/|\bTO\b|\.\.+)\s*(?=\d)`, 'g'), '$1 $2-')
    .replace(/[,;:()[\]{}!?"'=*<>|&]/g, ' ')
    .split(/\s+/)
    .map((w) => w.replace(/^\.+|\.+$/g, ''))
    .filter((w) => w && w !== '-' && w !== '/');
}

/** An offset's kHz: the low end of a range; null: not one (a report, a height, a band). */
function offsetKhz(w: string | undefined): number | null {
  const m = w ? RANGE.exec(w) : null;
  // ("UP 0001" is no offset)
  if (!m || /^0\d/.test(m[1]!)) return null;
  const all = (w!.match(new RegExp(NUM, 'g')) ?? []).map(Number);
  const low = Math.min(...all);
  return low > 0 && Math.max(...all) <= 60 && low <= MAX_OFFSET_KHZ ? low : null;
}

const REPORT = /^(5[1-9]\+?|[3-5]\d9\+*|5NN|73|88)$/;

/** QSX's number as a frequency on the spot's band (Hz), or null. */
function qsxHz(w: string, hz: number): number | null {
  if (/^\+\d/.test(w)) {
    const k = offsetKhz(w.slice(1));
    return k === null ? null : hz + k * 1000;
  }
  // (14.025.5: megahertz, kilohertz, and the rest)
  const dots = /^(\d{1,3})\.(\d{3})\.(\d{1,3})$/.exec(w);
  if (dots) return Number(dots[1]) * 1e6 + Number(`${dots[2]}.${dots[3]}`) * 1e3;
  const m = new RegExp(`^(${NUM})(?:[-/][\\d.]+)?(MHZ|KHZ|KCS?)?$`).exec(w);
  if (!m) return null;
  const [, t = '', unit = ''] = m;
  const v = Number(t);
  if (unit === 'MHZ' || (!unit && t.includes('.') && (v < 100 || hz >= 100e6))) return v * 1e6;
  if (v >= 1000) return v * 1000;
  // (three digits: the kilohertz of the spot's megahertz. Fewer could be anything; 599 is a report)
  if (/^\d{3}(\.\d+)?$/.test(t) && !/^[3-5]\d9$/.test(t)) return Math.floor(hz / 1e6) * 1e6 + v * 1e3;
  return null;
}

/** Where the station spotted at `hz` in `mode` ('' none named) listens, as its comment says (Hz), or null: on its own
 * frequency, not said, or not surely. Phone and CW only: FT8 and the other data modes keep to their own ways. */
export function splitOf(comment: string, hz: number, mode: string): number | null {
  const band = bandOf(hz);
  if (!band || !comment) return null;
  const m = mode.trim().toUpperCase();
  const group = spotModeGroup(m, hz);
  if (m === 'AM' || m === 'FM' || (m && group === 'DATA')) return null;
  if (!m && (DATA_WORDS.test(comment.toUpperCase()) || FT_KHZ.some((f) => hz / 1e3 >= f && hz / 1e3 < f + 3))) return null;
  const w = words(comment);
  if (w.some((x, i) => /^(SIMPLEX|SMPLX)$/.test(x) || (/^(NO|NOT)$/.test(x) && /^(SPLIT|QSX|UP|DN|DOWN)$/.test(w[i + 1] ?? '')))) return null;

  const found = new Set<number>();
  let plain = false;
  for (let i = 0; i < w.length; i++) {
    const at = w[i]!;
    const prev = w[i - 1];
    const next = w[i + 1];
    if (at === 'QSX') {
      if (!next || !/\d/.test(next) || (offsetKhz(next) !== null && /^(UP|DN|DOWN)$/.test(w[i + 2] ?? ''))) continue;
      const unit = w[i + 2] ?? '';
      const f = qsxHz(next, hz);
      if (f === null || (unit !== 'MHZ' && UNIT.test(unit))) return null;
      found.add(Math.round(f));
      continue;
    }
    if (at !== 'UP' && at !== 'DN' && at !== 'DOWN') continue;
    const sign = at === 'UP' ? 1 : -1;
    if (prev && NOT_BEFORE.test(prev)) return null;
    // the number after it...
    if (next && /^\d/.test(next) && !REPORT.test(next)) {
      const k = offsetKhz(next);
      if (k === null || UNIT.test(w[i + 2] ?? '')) return null;
      found.add(Math.round(hz + sign * k * 1000));
      continue;
    }
    // ...or before it...
    const k = prev && !REPORT.test(prev) ? offsetKhz(prev) : null;
    const clean = !next || BESIDE.test(next) || AFTER.test(next);
    if (k !== null) {
      if (!clean || NUMBERED.test(w[i - 2] ?? '')) return null;
      found.add(Math.round(hz + sign * k * 1000));
      continue;
    }
    // ...or none: a bare UP (a bare DOWN is hardly ever one), among nothing but what a spot says of a pile-up
    if (sign > 0 && clean && (!prev || BESIDE.test(prev) || BEFORE.test(prev))) plain = true;
  }
  if (!found.size && plain && group !== 'DATA') found.add(Math.round(hz + (group === 'CW' ? PLAIN_CW_KHZ : PLAIN_PHONE_KHZ) * 1000));
  // (two that disagree: neither)
  if (found.size !== 1) return null;
  const f = [...found][0]!;
  return bandOf(f) === band && f !== hz && Math.abs(f - hz) <= MAX_QSX_HZ ? f : null;
}

/** A split said: "UP 2", "DN 1.5" (kHz from the spot's frequency). */
export function splitText(hz: number, splitHz: number): string {
  const k = Math.abs(splitHz - hz) / 1000;
  return `${splitHz > hz ? 'UP' : 'DN'} ${Number(k.toFixed(2))}`;
}
