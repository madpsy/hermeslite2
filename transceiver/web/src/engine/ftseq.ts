// FT8/FT4 (and FT2, as FT4) QSO sequencing as WSJT-X does it (3.0.2, widgets/mainwindow.cpp): the standard messages (genStdMsgs),
// what a double-click on a decode selects (processMessage), what a decode does to a QSO in progress
// (auto_sequence and the per-line part of readFromStdout), what happens as a transmission starts (guiUpdate),
// logging, the watchdog, the Tx4 RRR/RR73 choice and the keys. Its quirks are kept on purpose (an operator used to
// WSJT-X gets what they expect): see the notes at each. Fox, MSK144, Q65 and the JT modes are left out;
// the contest activities are kept only as far as their messages. Hound is 3.3.0's (the classic Fox and Hound: see fthound.ts).
//
// Text is matched the way WSJT-X matches it: on its decoder's line ("hhmmss snr  dt freq ~  message"), built here
// from a decode (decodeLine), so its fixed columns (the message from column 24, `.mid(22)`) mean the same.

import { path } from './maidenhead';
import * as H from './fthound';

export type Progress = 'CALLING' | 'REPLYING' | 'REPORT' | 'ROGER_REPORT' | 'ROGERS' | 'SIGNOFF';
const PROG: Progress[] = ['CALLING', 'REPLYING', 'REPORT', 'ROGER_REPORT', 'ROGERS', 'SIGNOFF'];
const CALLING = 0;
const REPLYING = 1;
const REPORT = 2;
const ROGER_REPORT = 3;
const ROGERS = 4;
export const SIGNOFF = 5;
const PROG_OF_TX = [CALLING, REPLYING, REPORT, ROGER_REPORT, ROGERS, SIGNOFF, CALLING];

export type Respond = 'CQ: None' | 'CQ: First' | 'CQ: Max Dist' | 'CQ: Max dB' | 'CQ: Min dB';
export const RESPOND: Respond[] = ['CQ: None', 'CQ: First', 'CQ: Max Dist', 'CQ: Max dB', 'CQ: Min dB'];
export type SpecOp = 'NONE' | 'NA_VHF' | 'EU_VHF' | 'FIELD_DAY' | 'RTTY' | 'WW_DIGI' | 'ARRL_DIGI' | 'HOUND';

/** WSJT-X's settings that change the flow (their defaults are WSJT-X's with FT8 selected). */
export interface SeqSettings {
  mode: 'FT8' | 'FT4' | 'FT2' | 'FST4';
  /** FST4's period, s (FT8's, FT4's and FT2's are their own). */
  trS?: number;
  /** Auto Seq. */
  autoSeq: boolean;
  respondCQ: Respond;
  /** Double-click on call sets Tx enable. */
  quickCall: boolean;
  /** Disable Tx after sending 73. */
  disableTxOn73: boolean;
  /** Calling CQ forces Call 1st. */
  forceCallFirst: boolean;
  promptToLog: boolean;
  autoLog: boolean;
  contestingOnly: boolean;
  /** Clear DX call (and grid) after the QSO is logged. */
  clearDXcall: boolean;
  clearDXgrid: boolean;
  /** Tx watchdog, minutes (0: off). */
  watchdogMin: number;
  /** The operator timeout, minutes (never off; not WSJT-X's): Enable Tx off this long after the operator's last key
   *  or click, however many QSOs the run has made (the watchdog starts again with each new message, so a run finding
   *  station after station never trips it). A QSO in hand is finished first, for at most RUN_GRACE_MS more. */
  operatorMin: number;
  /** The same message to a station this many times in a row, unanswered, and no more (0: no limit; not WSJT-X's: it
   *  has only the watchdog), then Enable Tx off or back to calling CQ. */
  maxCalls: number;
  afterMaxCalls: 'stop' | 'cq';
  /** With Auto Seq, my 73 sent: Enable Tx left on and CQ called next ('cq'), or off as WSJT-X has it ('stop'). */
  afterQso: 'stop' | 'cq';
  /** Not WSJT-X's: my first RRR logs the QSO, as RR73 does (WSJT-X waits for their 73). */
  logOnRrr: boolean;
  /** With nobody calling me, in a period of the other cycle: the best station heard calling CQ answered, rather than
   *  my CQ into silence (not WSJT-X's). */
  hunt: boolean;
  /** `hunt` and the caller queue pass over stations in my own country (its ISO code: England, Scotland, Wales... all
   *  one), as not worth the time; one calling me now is still answered. */
  skipHome: boolean;
  /** A station `hunt` called that didn't answer isn't called by it again for this many minutes. */
  huntAgainMin: number;
  /** What `hunt` ranks by: my report of the CQ ('signal'), or those PSK Reporter says hear me first ('hears'), or
   *  only those ('only'). See candidates.ts. */
  huntBy: 'signal' | 'hears' | 'only';
  /** `hunt` and the queue against the logbook on this band: any not worked ('any'), only a new country or square
   *  ('new'), only a new country ('dxcc'). */
  huntNeed: 'any' | 'new' | 'dxcc';
  /** `hunt` and the queue only to these countries (cty.dat names) and continents, '|' between them; empty: any. */
  huntCountries: string;
  huntContinents: string;
  /** Whom `hunt` calls: stations calling CQ ('cq'), or those and stations just finishing a QSO with another, their
   *  RR73 or 73 sent ('free'). */
  huntWho: 'cq' | 'free';
  /** A station `hunt` called gets this many calls, unanswered, before it's given up on (not maxCalls or dxCalls: a
   *  station I chose, not one that chose me; quick to move on). */
  huntCalls: number;
  /** The hunt's priority, most wanted first: what's new on the band to the logbook ('cont', 'dxcc', 'grid', a comma
   *  between); before signal and hearing me. Empty: none. */
  huntPriority: string;
  /** Locators looked up on QRZ.com for stations heard without one (gridfill.ts): their square and distance known. */
  qrzGrids: boolean;
  /** Given up on this many times by the hunt (0: never) while PSK Reporter says it hears me: ignored (candidates.ts). */
  ignoreAfter: number;
  /** `ignoreAfter`'s attempts counted within this many minutes (however far apart in it). */
  ignoreWithinMin: number;
  /** An ignored station taken off the list after this many minutes on it (0: only by the operator). */
  ignoreForMin: number;
  /** Moving between odd and even, nothing going on, to hear and be heard by the other half (candidates.ts):
   *  never, every `flipAfter` overs, or 'smart'. */
  flip: 'off' | 'smart' | 'every';
  /** 'every': overs on a cycle before moving; 'smart': CQs in a row unanswered before looking at the other. */
  flipAfter: number;
  /** 'smart': overs on a cycle at least, before moving for the stations in the other. */
  flipStay: number;
  /** Give up after this many calls to a DX station (another continent, or over 3000 km) instead of maxCalls. */
  dxCalls: number;
  /** Their RR73 to mine: the QSO logged then and done, no 73 of mine after it (not WSJT-X's, which sends it): the
   *  next caller or CQ in that slot instead. */
  skip73: boolean;
  /** Before the DX's roger: another station calling me in a period of the DX's with nothing from the DX to me in it
   *  is answered instead (the strongest; not WSJT-X's, which keeps to the DX until the operator turns). */
  answerOthers: boolean;
  holdTxFreq: boolean;
  /** Enable Wait features (Wait & Reply). */
  waitFeatures: boolean;
  specOp: SpecOp;
  /** Tx1 used (false: skip Tx1, answer a CQ with a report). */
  tx1Enabled: boolean;
  /** Tx4 sends RR73 (else RRR); FT4 and FT2 always RR73. */
  sendRR73: boolean;
  alternateBindings: boolean;
  /** Tx even/1st frozen (right-click): a double-click on a decode in my own slot is refused. undefined: not frozen. */
  txFirstFrozen?: boolean;
  fdExchange?: string;
  rttyExchange?: string;
  serial?: number;
  myGrid6?: string;
  /** Hound: the whole passband decoded (false: only up to 1000 Hz, where a Fox answers). */
  houndRxAll: boolean;
  /** Hold Tx Freq as it was before Hound (which sets it), put back on leaving. */
  houndHoldWas: boolean;
}

export const DEFAULT_SETTINGS: SeqSettings = {
  mode: 'FT8',
  autoSeq: true,
  respondCQ: 'CQ: None',
  quickCall: true,
  disableTxOn73: true,
  forceCallFirst: false,
  promptToLog: false,
  autoLog: true,
  contestingOnly: true,
  clearDXcall: false,
  clearDXgrid: false,
  watchdogMin: 6,
  operatorMin: 30,
  maxCalls: 5,
  afterMaxCalls: 'cq',
  afterQso: 'cq',
  logOnRrr: true,
  hunt: false,
  skipHome: false,
  huntAgainMin: 10,
  huntBy: 'signal',
  huntNeed: 'any',
  huntCountries: '',
  huntContinents: '',
  huntWho: 'cq',
  huntCalls: 2,
  huntPriority: '',
  qrzGrids: false,
  ignoreAfter: 0,
  ignoreWithinMin: 720,
  ignoreForMin: 0,
  flip: 'off',
  flipAfter: 6,
  flipStay: 4,
  dxCalls: 5,
  skip73: false,
  answerOthers: true,
  holdTxFreq: false,
  waitFeatures: true,
  specOp: 'NONE',
  tx1Enabled: true,
  sendRR73: false,
  alternateBindings: false,
  houndRxAll: false,
  houndHoldWas: false,
};

/** A decode, as the decoder gives it. */
export interface Decode {
  /** "hhmmss" UTC of the period's start. */
  utc: string;
  snr: number;
  dt: number;
  /** Audio frequency, Hz. */
  freq: number;
  message: string;
  /** A standard (structured) message, not free text. */
  isStandard: boolean;
  /** An echo of this station's own transmission (WSJT-X's "Tx" lines). */
  isTxLine?: boolean;
  /** From a SuperFox (Hound). */
  superFox?: boolean;
}

export type Mod = 'shift' | 'ctrl' | 'alt';
/** The modifier keys of a click, as Mods. */
export const modsOf = (e: { shiftKey: boolean; ctrlKey: boolean; altKey: boolean; metaKey: boolean }): Mod[] => [
  ...(e.shiftKey ? (['shift'] as Mod[]) : []),
  ...(e.ctrlKey || e.metaKey ? (['ctrl'] as Mod[]) : []),
  ...(e.altKey ? (['alt'] as Mod[]) : []),
];

/** What the operator would see logged. */
export interface QsoLog {
  dxCall: string;
  dxGrid: string;
  rptSent: string;
  rptRcvd: string;
  /** "dialog": WSJT-X would ask (the defaults); "auto": logged without asking. */
  how: 'dialog' | 'auto';
}

// ---------------------------------------------------------------------------------------------------- helpers

const STD_CALL_RE = /^\s*([A-Z]{0,2}|[A-Z][0-9]|[0-9][A-Z])([0-9][A-Z]{0,3})(\/R|\/P)?\s*$/i;
const VALID_CALL_RE = /\d[A-Za-z]|[A-Za-z]\d/;
const GRID_RE = /^(?![Rr]{2}73)[A-Ra-r]{2}[0-9]{2}([A-Xa-x]{2}){0,1}$/;
const CALLSIGN_ALPHABET_RE = /^[A-Z0-9/]{3,11}$/;
const STRICT_STD_RE = /^([A-Z][0-9]?|[0-9A-Z][A-Z])[0-9][A-Z]{0,3}$/;
const TOKENS_RE =
  /^(?:(?<dual>[A-Z0-9/]+)\sRR73;\s)?(?:(?<word1>(?:CQ|DE|QRZ)(?:\s?DX|\s(?:[A-Z]{1,4}|\d{3}))|[A-Z0-9/]+|\.{3})\s)(?:(?<word2>[A-Z0-9/]+)(?:\s(?<word3>[-+A-Z0-9]+)(?:\s(?<word4>(?:OOO|(?!RR73)[A-R]{2}[0-9]{2}|5[0-9]{5}))(?:\s(?<word5>[A-R]{2}[0-9]{2}[A-X]{2}))?)?)?)?/;

const M_PFX = new Set(
  '1A 1S 3A 3B6 3B8 3B9 3C 3C0 3D2 3D2C 3D2R 3DA 3V 3W 3X 3Y 3YB 3YP 4J 4L 4S 4U1I 4U1U 4W 4X 5A 5B 5H 5N 5R 5T 5U 5V 5W 5X 5Z 6W 6Y 7O 7P 7Q 7X 8P 8Q 8R 9A 9G 9H 9J 9K 9L 9M2 9M6 9N 9Q 9U 9V 9X 9Y A2 A3 A4 A5 A6 A7 A9 AP BS7 BV BV9 BY C2 C3 C5 C6 C9 CE CE0X CE0Y CE0Z CE9 CM CN CP CT CT3 CU CX CY0 CY9 D2 D4 D6 DL DU E3 E4 EA EA6 EA8 EA9 EI EK EL EP ER ES ET EU EX EY EZ F FG FH FJ FK FKC FM FO FOA FOC FOM FP FR FRG FRJ FRT FT5W FT5X FT5Z FW FY M MD MI MJ MM MU MW H4 H40 HA HB HB0 HC HC8 HH HI HK HK0A HK0M HL HM HP HR HS HV HZ I IS IS0 J2 J3 J5 J6 J7 J8 JA JDM JDO JT JW JX JY K KG4 KH0 KH1 KH2 KH3 KH4 KH5 KH5K KH6 KH7 KH8 KH9 KL KP1 KP2 KP4 KP5 LA LU LX LY LZ OA OD OE OH OH0 OJ0 OK OM ON OX OY OZ P2 P4 PA PJ2 PJ7 PY PY0F PT0S PY0T PZ R1F R1M S0 S2 S5 S7 S9 SM SP ST SU SV SVA SV5 SV9 T2 T30 T31 T32 T33 T5 T7 T8 T9 TA TF TG TI TI9 TJ TK TL TN TR TT TU TY TZ UA UA2 UA9 UK UN UR V2 V3 V4 V5 V6 V7 V8 VE VK VK0H VK0M VK9C VK9L VK9M VK9N VK9W VK9X VP2E VP2M VP2V VP5 VP6 VP6D VP8 VP8G VP8H VP8O VP8S VP9 VQ9 VR VU VU4 VU7 XE XF4 XT XU XW XX9 XZ YA YB YI YJ YK YL YN YO YS YU YV YV0 Z2 Z3 ZA ZB ZC4 ZD7 ZD8 ZD9 ZF ZK1N ZK1S ZK2 ZK3 ZL ZL7 ZL8 ZL9 ZP ZS ZS8 KC4 E5'.split(
    ' ',
  ),
);
const M_SFX = new Set(['P', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'A']);

/** A call the 77-bit standard message carries whole (with /R or /P). */
export const stdCall = (w: string) => STD_CALL_RE.test(w);

/** The call without its prefix or suffix (the longer side of the "/"). */
export function baseCallsign(c: string): string {
  const p = c.indexOf('/');
  if (p >= 0) {
    const right = c.length - p - 1;
    c = right >= p ? c.slice(p + 1) : c.slice(0, p);
  }
  return c.toUpperCase();
}

const isCallsign = (c: string) => VALID_CALL_RE.test(c);
const is77bitNonstandard = (c: string) => CALLSIGN_ALPHABET_RE.test(c) && !STRICT_STD_RE.test(c);

function shortList(c: string): boolean {
  const i = c.indexOf('/');
  if (i <= 0) return false;
  return M_PFX.has(c.slice(0, i)) || M_SFX.has(c.slice(i + 1));
}

export const isGrid = (s: string) => GRID_RE.test(s);

/** A message's sender and the locator in it (WSJT-X's deCallAndGrid: "CQ K1ABC FN42", "W9XYZ K1ABC FN42",
 * "W9XYZ K1ABC R FN42"), the locator '' when it has none (a report, RR73...). */
export function senderOf(message: string): { call: string; grid: string } {
  let msg = message.replace(/[<>]/g, '');
  const p = msg.indexOf('; ');
  if (p >= 0) msg = msg.slice(p + 2);
  const m = TOKENS_RE.exec(msg);
  if (!m) return { call: '', grid: '' };
  const call = m.groups!.word2 ?? '';
  let grid = m.groups!.word3 ?? '';
  if (grid === 'R') grid = m.groups!.word4 ?? '';
  return { call, grid: isGrid(grid) && grid.length >= 4 ? grid : '' };
}

/** A message that reads as a standard (structured) one: every word taken by the standard forms, the second a call.
 * (WSJT-X asks its packer; this is for when the server's can't be asked.) */
export function looksStandard(message: string): boolean {
  const t = message.replace(/[<>]/g, '');
  const m = TOKENS_RE.exec(t);
  const w2 = m?.groups?.word2;
  return !!m && m[0] === t && !!w2 && (isCallsign(w2) || w2 === '...');
}

/** QString::toInt: the whole string an integer (optional sign), else 0. */
function qint(s: string): number {
  s = s.trim();
  return /^[+-]?\d+$/.test(s) ? parseInt(s, 10) : 0;
}

const isInt = (s: string) => /^[+-]?\d+$/.test(s);

export const fmtRpt = (n: number) => (n >= 0 ? '+' : '-') + String(Math.abs(n)).padStart(2, '0');

const words = (s: string) => s.split(' ').filter((x) => x);
const noBrackets = (s: string) => s.replace(/[<>]/g, '');

/** The decoder's line for a decode (lib/decoder.f90: i6.6,i4,f5.1,i5,' ~ ',1x,a37,1x,a2), padded or as clicked. */
export function decodeLine(d: Decode, mode: SeqSettings['mode'], padded: boolean): string {
  const ch = mode === 'FT8' ? '~' : mode === 'FT4' || mode === 'FT2' ? '+' : '`';
  if (d.isTxLine) return `${d.utc}  Tx      ${String(d.freq).padStart(4)} ${ch}  ${d.message}`;
  const head = d.utc.padStart(6, '0') + String(d.snr).padStart(4) + d.dt.toFixed(1).padStart(5) + String(d.freq).padStart(5);
  const line = `${head} ${ch}  ${padded ? d.message.padEnd(37) : d.message}`;
  return padded ? line + '   ' : line.trim();
}

// ---------------------------------------------------------------------------------------------------- DecodedText

class DecodedText {
  readonly string: string;
  readonly clean: string;
  readonly padding: number;
  readonly message: string;
  constructor(
    line: string,
    readonly isStandard: boolean,
  ) {
    // (anything after a no-break space is information the window appended)
    const nb = line.indexOf(' ');
    this.string = nb < 0 ? line : line.slice(0, nb);
    this.clean = this.string.replace(/^([\s\S]*?)(?:\?\s)?[aq][0-9][\s\S]*$/, '$1');
    this.padding = this.string.indexOf(' ') > 4 ? 2 : 0;
    let msg = this.string.slice(22 + this.padding).trim();
    let message = '';
    if (msg.length >= 1) {
      msg = this.clean.slice(22 + this.padding).trim();
      msg = noBrackets(msg.slice(0, 37));
      if (/^(CQ|QRZ)\s/.test(msg)) {
        let eom = msg.indexOf(' ', 16);
        if (eom < 16) eom = msg.length - 1;
        msg = msg.slice(0, eom + 1);
      }
      message = msg;
    }
    this.message = message;
  }

  messageWords(): string[] {
    if (this.isStandard) {
      let t = this.message;
      if (t.slice(0, 4) === 'TU; ') t = t.slice(4);
      const m = TOKENS_RE.exec(t);
      if (!m) return [''];
      const g = m.groups!;
      const groups = [m[0], g.dual, g.word1, g.word2, g.word3, g.word4, g.word5];
      let last = 0;
      groups.forEach((x, i) => {
        if (x !== undefined) last = i;
      });
      return groups.slice(0, last + 1).map((x) => x ?? '');
    }
    return [this.message, '', ...words(this.message)];
  }

  call(): string {
    const m = TOKENS_RE.exec(this.message);
    return m?.groups?.word1 ?? '';
  }

  deCallAndGrid(): [string, string] {
    let msg = this.message;
    const p = msg.indexOf('; ');
    if (p >= 0) msg = msg.slice(p + 2);
    const m = TOKENS_RE.exec(msg);
    if (!m) return ['', ''];
    const call = m.groups!.word2 ?? '';
    let grid = m.groups!.word3 ?? '';
    if (grid === 'R') grid = m.groups!.word4 ?? '';
    return [call, grid];
  }

  timeInSeconds(): number {
    const s = this.string;
    let t = 3600 * parseInt(s.slice(0, 2), 10) + 60 * parseInt(s.slice(2, 4), 10);
    if (this.padding) t += parseInt(s.slice(4, 6), 10);
    return t;
  }

  freq(): number {
    return qint(this.string.slice(14 + this.padding, 18 + this.padding));
  }

  snr(): number {
    const i1 = this.string.indexOf(' ') + 1;
    return qint(this.string.slice(i1, i1 + 3));
  }

  reportStr(): string {
    return fmtRpt(Math.max(-50, Math.min(49, this.snr())));
  }

  /** The report in a message to me (or from my partner), or null. */
  report(myBase: string, dxBase: string): string | null {
    if (this.message.length < 1) return null;
    const w = words(this.message);
    if (w.length <= 2 || !this.isStandard) return null;
    const off = w[1] === 'RR73;' && w.length > 3 ? 2 : 0;
    const a = w[off]!;
    const b = w[off + 1];
    const mine = a === myBase || a.endsWith('/' + myBase) || a.startsWith(myBase + '/');
    const his = b !== undefined && !!dxBase && (b === dxBase || b.endsWith('/' + dxBase) || b.startsWith(dxBase + '/'));
    if (!(mine || his) || w.length <= off + 2) return null;
    const tt = w[off + 2]!;
    if (isInt(tt) && parseInt(tt, 10) >= -50 && parseInt(tt, 10) < 50) return tt;
    const r = tt.slice(1);
    if (tt[0] === 'R' && isInt(r) && parseInt(r, 10) >= -50 && parseInt(r, 10) < 50) return r;
    return null;
  }

  isTx(): boolean {
    const i = this.string.indexOf('Tx');
    return i >= 0 && i < 15;
  }
}

// ---------------------------------------------------------------------------------------------------- the sequencer

/** The state a sequencer starts from (for tests, and to restore one). */
export interface SeqState {
  myCall: string;
  myGrid: string;
  dxCall: string;
  dxGrid: string;
  qsoProgress: Progress;
  ntx: number;
  txEnabled: boolean;
  txFirst: boolean;
  txFreq: number;
  rxFreq: number;
  callingCQ: boolean;
  transmitting: boolean;
  sentFirst73: boolean;
  lastMessageSent: string;
  currentMessage: string;
  doubleClicked: boolean;
  rptSent: string;
  rptRcvd: string;
  idleMinutes: number;
  msgSent0: string;
  /** The base call Tx5 was made for (Tx5 is kept while it's the same station). */
  lastCallsign: string | null;
  rpt: number;
  cqType: string;
  tx5?: string;
}

export class FtSeq {
  s: SeqSettings;
  readonly TR: number;
  myCall: string;
  myGrid: string;
  baseCall: string;
  dxCall: string;
  dxGrid: string;
  qsoProgress: number;
  /** The message selected (1–6). */
  ntx: number;
  /** Enable Tx. */
  auto: boolean;
  /** Tx even/1st. */
  txFirst: boolean;
  txFreq: number;
  rxFreq: number;
  callingCQ: boolean;
  autoReply = false;
  /** In a transmission (set at its start; the caller clears it at its end). */
  transmitting: boolean;
  /** The message must be made again mid-transmission (the rest of it carries the new one). */
  restart = false;
  sentFirst73: boolean;
  lastMessageSent: string;
  currentMessage: string;
  doubleClicked: boolean;
  /** CQ: First's latch (one caller per batch: cleared 6 s later by the caller, see `selectedAt`). */
  selected = false;
  rptSent: string;
  rptRcvd: string;
  idleMinutes: number;
  msgSent0: string;
  watchdogTripped = false;
  halted = false;
  log: 'dialog' | 'auto' | null = null;
  logCount = 0;
  sendRR73: boolean;
  tx1Enabled: boolean;
  lastCallsign: string;
  rpt: number;
  /** Tx1–Tx6 (index 0 unused). */
  tx: string[] = ['', '', '', '', '', '', ''];
  cqType: string;
  /** Hears each logged (or to-be-logged) QSO. */
  onLog: ((q: QsoLog) => void) | null = null;
  /** Where the QSO with the Fox stands (Hound). */
  houndState: H.State = H.NEW;
  /** When Enable Tx was last set (Hound's calls stop CALL_LIMIT_MS after it), ms. */
  autoSetAt = 0;
  /** A calling frequency for a hound (the tests' own). */
  randomHz: () => number = H.callingHz;
  private pendingLog = false;
  private logAfter = false;

  constructor(settings: Partial<SeqSettings> = {}, state: Partial<SeqState> = {}) {
    this.s = { ...DEFAULT_SETTINGS, ...settings };
    this.TR = this.s.mode === 'FT8' ? 15 : this.s.mode === 'FT4' ? 7.5 : this.s.mode === 'FT2' ? 3.75 : (this.s.trS ?? 60);
    this.myCall = state.myCall ?? 'W9XYZ';
    this.myGrid = state.myGrid ?? 'EN37';
    this.baseCall = baseCallsign(this.myCall);
    this.dxCall = state.dxCall ?? '';
    this.dxGrid = state.dxGrid ?? '';
    this.qsoProgress = PROG.indexOf(state.qsoProgress ?? 'CALLING');
    this.ntx = state.ntx ?? (this.hound ? 1 : 6);
    this.auto = state.txEnabled ?? false;
    this.txFirst = state.txFirst ?? false;
    this.txFreq = state.txFreq ?? 1500;
    this.rxFreq = state.rxFreq ?? 1500;
    this.callingCQ = state.callingCQ ?? false;
    this.transmitting = state.transmitting ?? false;
    this.sentFirst73 = state.sentFirst73 ?? false;
    this.lastMessageSent = state.lastMessageSent ?? '';
    this.currentMessage = state.currentMessage ?? '';
    this.doubleClicked = state.doubleClicked ?? false;
    this.rptSent = state.rptSent ?? '';
    this.rptRcvd = state.rptRcvd ?? '';
    this.idleMinutes = state.idleMinutes ?? 0;
    this.msgSent0 = state.msgSent0 ?? '';
    this.sendRR73 = this.s.sendRR73 || this.alwaysRR73;
    this.tx1Enabled = this.s.tx1Enabled;
    const spec = this.s.specOp;
    // (guiUpdate 8239-8249)
    if (['NA_VHF', 'FIELD_DAY', 'RTTY', 'WW_DIGI', 'ARRL_DIGI'].includes(spec)) this.tx1Enabled = false;
    if (spec === 'EU_VHF') this.tx1Enabled = true;
    if (this.elideTx1NotAllowed()) this.tx1Enabled = true;
    this.rpt = state.rpt ?? 0;
    this.cqType = state.cqType ?? 'CQ';
    this.lastCallsign = '';
    this.genStdMsgs(String(this.rpt), true);
    if (state.lastCallsign !== undefined && state.lastCallsign !== null) this.lastCallsign = state.lastCallsign;
    if (state.tx5 !== undefined) this.tx[5] = state.tx5;
  }

  get progress(): Progress {
    return PROG[this.qsoProgress]!;
  }

  // ------------------------------------------------------------------------------------------------ utilities

  /** Working a DXpedition's Fox as a hound (FT8 only). */
  get hound(): boolean {
    return this.s.specOp === 'HOUND' && this.s.mode === 'FT8';
  }

  /** The activity chosen. Hound: Tx1 (the QSO in hand dropped), my overs in the odd periods (a Fox has the even ones),
   *  Hold Tx Freq on (as it was again on leaving). Enable Tx goes off either way. */
  setSpecOp(op: SpecOp): void {
    const was = this.hound;
    this.s.specOp = op;
    if (this.hound !== was) {
      if (this.auto) this.autoTxMode(false);
      if (this.hound) {
        this.s.houndHoldWas = this.s.holdTxFreq;
        this.s.holdTxFreq = true;
        this.s.txFirstFrozen = undefined;
        this.txFirst = false;
      } else this.s.holdTxFreq = this.s.houndHoldWas;
    }
    this.tx1Enabled = this.s.tx1Enabled;
    if (['NA_VHF', 'FIELD_DAY', 'RTTY', 'WW_DIGI', 'ARRL_DIGI'].includes(op)) this.tx1Enabled = false;
    if (op === 'EU_VHF' || this.elideTx1NotAllowed()) this.tx1Enabled = true;
    if (this.hound !== was) this.clearDx();
    else this.genStdMsgs(String(this.rpt));
  }

  /** A compound call of mine that can't skip Tx1 (Q12: /P counts, though the messages treat it as standard). */
  elideTx1NotAllowed(): boolean {
    return this.hound || is77bitNonstandard(this.myCall) || (this.myCall !== this.baseCall && !shortList(this.myCall));
  }

  /** Typing a DX call (on_dxCallEntry_textChanged): the grid goes; the messages aren't made again. */
  setDxCall(c: string): void {
    if (c !== this.dxCall) {
      this.dxCall = c;
      this.dxGrid = '';
    }
  }

  /** This station's whole locator, for distances (CQ: Max Dist; myGrid when ''). */
  myLocator = '';
  /** A call's locator as heard before ('' none): CQ: Max Dist for a caller whose answer carries none. (WSJT-X
   * scores such a caller 1 km; this uses what was heard from it earlier, when anything was.) */
  gridOf: (call: string) => string = () => '';
  /** Stations never answered unless the operator turns to them (never.ts; the driver sets it). */
  never: (call: string) => boolean = () => false;
  // CQ: Max Dist / Max dB / Min dB: the best caller's score so far (reset when Enable Tx goes off and when the DX
  // call is cleared: 3796, 9818)
  private maxDPoints = 0;
  private maxdBPoints = -28;
  private mindBPoints = 99;
  private resetPoints(): void {
    this.maxDPoints = 0;
    this.maxdBPoints = -28;
    this.mindBPoints = 99;
  }

  /** How many times Enable Tx was set (Wait & Reply's timer stops when it's set again: 3778). */
  autoCalls = 0;

  /** Enable Tx on or off (on_autoButton_clicked). */
  autoTxMode(on: boolean): void {
    this.autoCalls += 1;
    this.autoSetAt = Date.now();
    if (on) this.auto = true;
    else {
      this.auto = false;
      this.callingCQ = false;
      this.resetPoints();
    }
    if (on && !this.hound && this.s.autoSeq && this.s.respondCQ !== 'CQ: None' && this.qsoProgress === CALLING) {
      this.autoReply = false;
      this.callingCQ = true;
    }
  }

  ceaseAutoTxAfterQso(): void {
    if (this.s.autoSeq) this.autoTxMode(false);
  }

  /** Whether the Fox being called is a SuperFox; undefined: not known yet. */
  get superFox(): boolean | undefined {
    return this.houndState.superFox;
  }
  /** The Fox's report to me is being answered. */
  get answeringFox(): boolean {
    return this.ntx === 3 && this.houndState.reply !== 'none';
  }
  isSuperFox(): void {
    this.houndState = { ...this.houndState, superFox: true };
  }

  /** Halt Tx: Enable Tx off and the transmission cut (the caller cuts it when `halted` turns true). */
  haltTx(): void {
    if (this.auto) this.autoTxMode(false);
    this.callingCQ = false;
    this.autoReply = false;
    this.halted = true;
  }

  /** A Tx radio button: the message only. */
  setTxMsg(n: number): void {
    this.ntx = n;
    if (n === 1 && !this.tx1Enabled) this.ntx = 2;
  }

  /** The QSO logged; `over`: and over (Enable Tx off, or on to CQ by After a QSO), else it goes on (my RRR: their
   *  73 still waited for, the QSO not cleared). */
  private logQso(over = true): void {
    this.logCount += 1;
    if (over) this.ceaseAutoTxAfterQso();
    const spec = this.s.specOp;
    const contest = ['NA_VHF', 'EU_VHF', 'FIELD_DAY', 'RTTY', 'WW_DIGI', 'ARRL_DIGI'].includes(spec);
    const how = this.s.autoLog && (contest || !this.s.contestingOnly) ? 'auto' : 'dialog';
    this.log = how;
    this.onLog?.({ dxCall: this.dxCall, dxGrid: this.dxGrid, rptSent: this.rptSent, rptRcvd: this.rptRcvd, how });
    if (how === 'auto' && over) this.acceptQso();
    if (over) this.resumeCq();
  }

  /** Not WSJT-X's: a QSO over (my 73 sent, or logged) with Auto Seq and After a QSO "call CQ": Enable Tx kept on, CQ
   * next, and whoever is calling me answered (CQ: First). The DX's call stays, so a repeat of its last message (my
   * 73 not copied) is still answered. A QSO logged as it signs off (their 73 to my RRR: Tx6 selected, the progress
   * left at SIGNOFF, as WSJT-X leaves it) is over too: back to calling. */
  private resumeCq(): void {
    if (this.hound || this.s.afterQso !== 'cq' || !this.s.autoSeq || this.auto || this.ntx !== 6) return;
    if (this.qsoProgress === SIGNOFF) this.qsoProgress = CALLING;
    if (this.qsoProgress === CALLING) this.autoTxMode(true);
  }

  /** The QSO logged (the dialog's OK, or automatically). */
  acceptQso(): void {
    if (this.s.clearDXcall) this.clearDx(true);
    if (this.s.clearDXgrid) this.dxGrid = '';
  }

  /** Back to calling CQ, at once: the QSO dropped, Tx6 selected, Enable Tx on. */
  backToCq(): void {
    // (a hound never calls CQ)
    if (this.hound) return this.clearDx();
    this.clearDx();
    this.setTxMsg(6);
    this.autoTxMode(true);
    this.freshCq = true;
    this.cqPresses += 1;
    if (this.transmitting) this.restart = true;
  }

  /** Tx 6 (not quite WSJT-X's, which keeps the DX): CQ next, the QSO dropped so its station's next message doesn't
   * take Tx back to it; Enable Tx left as it is. */
  callCq(): void {
    if (this.hound) return this.clearDx();
    const on = this.auto;
    this.qsoProgress = CALLING;
    this.clearDx();
    this.setTxMsg(6);
    if (on) this.autoTxMode(true);
    this.freshCq = true;
    this.cqPresses += 1;
    if (this.transmitting) this.restart = true;
  }

  /** CQ asked for by the operator (the CQ button, Tx 6): stations heard calling me before it went out aren't
   * answered, only those answering it (not WSJT-X's). */
  freshCq = false;
  /** Each such CQ asked for, counted (to tell one from the next). */
  cqPresses = 0;

  /** Clear the DX call (F4, Escape): the QSO dropped, back to CQ. */
  clearDx(blocked = false): void {
    if (this.qsoProgress !== CALLING) this.autoTxMode(false);
    this.dxCall = '';
    if (!blocked) this.dxGrid = '';
    if (this.s.clearDXgrid) this.dxGrid = '';
    this.tx[5] = '';
    this.resetPoints();
    this.lastCallsign = '';
    this.rptSent = '';
    this.rptRcvd = '';
    this.genStdMsgs('');
    this.ntx = this.hound ? 1 : 6;
    this.houndState = H.NEW;
    this.qsoProgress = CALLING;
  }

  // ------------------------------------------------------------------------------------------------ buttons, keys

  /** A "Tx N" push button: the message and the progress (and the rest of a transmission). */
  txButton(n: number): void {
    if (n === 1 && !this.tx1Enabled) n = 2;
    this.ntx = n;
    this.qsoProgress = PROG_OF_TX[n]!;
    if (this.transmitting) this.restart = true;
  }

  /** Generate Std Msgs. */
  genStdMsgsButton(): void {
    this.genStdMsgs(String(this.rpt));
    if (!this.doubleClicked && this.dxCall !== '') this.setTxMsg(1);
  }

  /** WSJT-X's keys: Alt+C, F1–F6, Escape, Alt+G, Alt+H, Shift+E, Ctrl+E, Alt+R, Ctrl+R. */
  key(name: string): string {
    const alt = this.s.alternateBindings;
    if (name === 'Alt+C' || (name === 'F6' && alt)) {
      let i = RESPOND.indexOf(this.s.respondCQ) + 1;
      if (i > 2) i = 0;
      this.s.respondCQ = RESPOND[i]!;
      return 'respond';
    }
    if (['F1', 'F2', 'F3', 'F4', 'F5'].includes(name)) {
      const n = parseInt(name[1]!, 10);
      if (alt) {
        this.autoTxMode(true);
        this.txButton(n === 1 ? 6 : n);
        return 'altF';
      }
      if (n === 4) {
        this.clearDx();
        return 'clearDX';
      }
      return 'help/dialog';
    }
    if (name === 'Escape') {
      this.haltTx();
      const b = this.auto;
      this.clearDx();
      if (b) this.autoTxMode(false);
      return 'abort';
    }
    if (name === 'Alt+G') {
      this.genStdMsgs(String(this.rpt), true);
      return 'gen';
    }
    if (name === 'Alt+H') {
      this.haltTx();
      return 'halt';
    }
    if (name === 'Shift+E') {
      this.txFirst = false;
      return 'odd';
    }
    if (name === 'Ctrl+E') {
      this.txFirst = true;
      return 'even';
    }
    if (name === 'Alt+R' || name === 'Ctrl+R') {
      const want = name === 'Alt+R';
      if (this.sendRR73 !== want) this.toggleTx4();
      return 'rr73';
    }
    throw new Error(`no key ${name}`);
  }

  /** Tune: Enable Tx goes off first. */
  tune(): void {
    if (this.auto) this.autoTxMode(false);
    this.sentFirst73 = false;
  }

  /** The band changed: Halt Tx if the Tx audio frequency is outside the new span. */
  bandChange(txOutsideSpan: boolean): string {
    if (txOutsideSpan) this.haltTx();
    return txOutsideSpan ? 'halt' : 'kept';
  }

  // ------------------------------------------------------------------------------------------------ genCQMsg 9466

  private genCqMsg(): void {
    const my = this.myCall;
    if (my && this.myGrid) {
      let t = stdCall(my) ? `${this.cqType} ${my} ${this.myGrid.slice(0, 4)}` : `${this.cqType} ${my}`;
      const spec = this.s.specOp;
      const tl = t.split(' ');
      if (spec !== 'NONE' && spec !== 'HOUND' && (tl[1] === my || tl[2] === my) && stdCall(my)) {
        const cq = ({ NA_VHF: 'TEST', EU_VHF: 'TEST', FIELD_DAY: 'FD', RTTY: 'RU', WW_DIGI: 'WW', ARRL_DIGI: 'TEST' } as Record<string, string>)[spec] ?? '';
        t = 'CQ ' + cq + ' ' + (tl[1] === my ? tl[1] + ' ' + tl[2] : tl[2] + ' ' + tl[3]);
      }
      this.tx[6] = t.toUpperCase();
    } else this.tx[6] = '';
  }

  // ------------------------------------------------------------------------------------------------ genStdMsgs 9564

  /** Make Tx1–Tx6 for the DX call and the report (Tx5 kept while it's for the same station, unless `unconditional`). */
  genStdMsgs(rptIn: string, unconditional = false): void {
    this.genCqMsg();
    const his = this.dxCall;
    if (!his) {
      for (const i of [1, 2, 3, 4]) this.tx[i] = '';
      if (unconditional) this.tx[5] = '';
      return;
    }
    const my = this.myCall;
    const myGrid = this.myGrid.slice(0, 4);
    const hisBase = baseCallsign(his);
    const bMy = stdCall(my);
    const bHis = stdCall(his);
    let t0 = hisBase + ' ' + this.baseCall + ' ';
    const t0s = his + ' ' + my + ' ';
    if (bHis && bMy) t0 = his + ' ' + my + ' ';
    const t0a = '<' + his + '> ' + my + ' ';
    const t0b = his + ' <' + my + '> ';
    let t = t0 + myGrid;
    if (!bMy) t = t0a;
    this.tx[1] = t;
    const n = qint(rptIn);
    const rpt = fmtRpt(n);
    let sent = rpt;
    const nn = Math.max(2, Math.min(9, Math.trunc((n + 36) / 6)));
    const rst = `5${nn}9 `;
    const rs = rst.slice(0, 2);
    t = t0;
    if (!bMy) {
      t = t0b;
      this.tx[1] = t0a;
    }
    if (!bHis) {
      t = t0a;
      this.tx[1] = t0a + myGrid;
    }
    const spec = this.s.specOp;
    if (spec === 'NA_VHF' || spec === 'WW_DIGI' || spec === 'ARRL_DIGI') sent = myGrid;
    if (spec === 'FIELD_DAY') sent = this.s.fdExchange ?? '1A EMA';
    if (spec === 'RTTY') {
      const ex = this.s.rttyExchange ?? 'MA';
      sent = rst + ex;
      if (ex === 'DX' || ex === '#') sent = rst + String(this.s.serial ?? 1).padStart(4, '0');
    }
    if (spec === 'EU_VHF') {
      const p = t0s.split(' ');
      t = '<' + p[0] + '> <' + p[1] + '> ';
      sent = rs + String(this.s.serial ?? 1).padStart(4, '0') + ' ' + (this.s.myGrid6 ?? this.myGrid);
    }
    this.tx[2] = t + sent;
    this.tx[3] = t + (sent === rpt ? 'R' + sent : 'R ' + sent);
    const rr = this.sendRR73 ? 'RR73' : 'RRR';
    let t4 = t0 + rr;
    if (!bHis && bMy) t4 = his + ' <' + my + '> ' + rr;
    if (bHis && !bMy) t4 = '<' + his + '> ' + my + ' ' + rr;
    this.tx[4] = t4;
    let t5 = t0 + '73';
    if (!bHis && bMy) t5 = his + ' <' + my + '> 73';
    if (bHis && !bMy) t5 = '<' + his + '> ' + my + ' 73';
    if (unconditional || hisBase !== this.lastCallsign || !this.lastCallsign) {
      this.tx[5] = t5;
      this.lastCallsign = hisBase;
    }
    // (a hound with a compound call: its whole call sent, the Fox's not)
    if (this.hound && my !== this.baseCall) this.tx[1] = 'DE ' + my;
    for (let i = 1; i <= 5; i++) this.tx[i] = this.tx[i]!.toUpperCase();
  }

  /** The report spin box (the messages are made again, the selection kept). */
  setRpt(n: number): void {
    n = Math.max(-50, Math.min(49, n));
    if (n !== this.rpt) {
      this.rpt = n;
      const ntx0 = this.ntx;
      this.genStdMsgs(String(n));
      this.ntx = ntx0;
    }
  }

  /** FT4, and FT2 as FT4: RR73 whatever's set, and quick to forget a double-click. */
  private get alwaysRR73(): boolean {
    return this.s.mode === 'FT4' || this.s.mode === 'FT2';
  }

  /** 0 for a decode's time in an even period. FT2's periods start on quarters of a second, their times cut to whole
   *  ones (:03, :07, :11): the nearest period's number. */
  private nmod(t: number): number {
    return this.s.mode === 'FT2' ? Math.round(t / this.TR) % 2 : t % (2 * this.TR);
  }

  // ------------------------------------------------------------------------------------------------ doubleClickOnCall 8831

  /** A double-click on a decode: null, 'refused' (Tx even/1st frozen to the other slot), or 'notFox' (Hound: a Fox
   *  sends in the even periods, :00 and :30). */
  doubleClick(d: Decode, mods: Mod[] = []): string | null {
    const line = decodeLine(d, this.s.mode, false);
    const dt = new DecodedText(line.trim().slice(0, 61).replaceAll('TU; ', ''), d.isStandard);
    if (this.hound && !dt.isTx() && dt.timeInSeconds() % 30 !== 0) return 'notFox';
    if (this.s.txFirstFrozen !== undefined) {
      const nmod = this.nmod(dt.timeInSeconds());
      const frozen = this.s.txFirstFrozen;
      if ((nmod !== 0 && !frozen) || (nmod === 0 && frozen)) return 'refused';
    }
    this.doubleClicked = true;
    this.processMessage(dt, mods);
    if (this.hound && !d.isTxLine) this.houndState = { ...this.houndState, superFox: !!d.superFox };
    if (mods.length === 1 && mods[0] === 'alt') {
      this.doubleClicked = false;
      if (this.auto) this.autoTxMode(false);
    }
    return null;
  }

  // ------------------------------------------------------------------------------------------------ processMessage 8918

  private processMessage(msg: DecodedText, mods: Mod[] = []): string {
    const shift = mods.includes('shift');
    const ctrl = mods.includes('ctrl');
    const autoSeq = this.s.autoSeq;
    const parts = words(msg.clean);
    if (parts.length < 5) return 'ret:parts<5';
    const frequency = msg.freq();
    if (msg.isTx()) {
      if (!shift) this.rxFreq = frequency;
      if ((ctrl || shift) && !this.s.holdTxFreq) this.txFreq = frequency;
      return 'ret:isTX';
    }
    const nmod = this.nmod(msg.timeInSeconds());
    this.txFirst = nmod !== 0;
    const mw = msg.messageWords();
    if (mw.length < 3) return 'ret:words<3';
    let [hiscall, hisgrid] = msg.deCallAndGrid();
    if (this.doubleClicked && hiscall === this.baseCall) return 'ret:self';
    const cs = noBrackets(msg.clean);
    if (this.doubleClicked && cs.includes(' ' + this.baseCall + ' ') && cs.includes(' ' + hiscall + ' ') && cs.slice(22).includes(' 73')) return 'ret:own73';
    if (msg.clean.includes(hiscall + '/R')) {
      hiscall += '/R';
      this.setDxCall(hiscall);
    }
    if (msg.clean.includes(hiscall + '/P')) {
      hiscall += '/P';
      this.setDxCall(hiscall);
    }
    const w = words(noBrackets(msg.clean.slice(22)));
    const nw = w.length;
    if (nw >= 4) {
      if (mw.length < 4) return 'ret:w';
      const n = qint(w[nw - 2]!);
      if (n >= 520001 && n <= 592047) {
        hiscall = w[1]!;
        hisgrid = w[nw - 1]!;
      }
    }
    const is73 = mw.some((x) => x === '73' || x === 'RR73');
    if (!is73 && !msg.isStandard && !msg.clean.includes('<')) return 'ret:freetext';
    let firstcall = msg.call();
    if (firstcall.length >= 4 && firstcall.slice(0, 3) === 'CQ ') firstcall = 'CQ';
    if (
      (isCallsign(firstcall) && firstcall !== this.myCall && firstcall !== this.baseCall && firstcall !== 'DE') ||
      firstcall === 'CQ' ||
      firstcall === 'QRZ' ||
      ctrl ||
      shift
    ) {
      if (!this.s.holdTxFreq || shift || ctrl) this.txFreq = frequency;
    }
    const partner = baseCallsign(this.dxCall);
    const baseCall = baseCallsign(hiscall);
    const dtext = noBrackets(' ' + msg.clean + ' ');
    const B = this.baseCall;
    const spec = this.s.specOp;
    const W = (i: number) => mw[i] ?? '';
    if (dtext.includes(' ' + B + ' ') || dtext.includes('/' + B + ' ') || dtext.includes(' ' + B + '/') || firstcall === 'DE') {
      // ---- a message to me
      const w2 = nw >= 3 ? w[2]! : '';
      let nrpt = qint(w2);
      let w34 = '';
      if (nw >= 4) {
        nrpt = qint(w[nw - 2]!);
        w34 = w[nw - 1]!;
      }
      const bRTTY = nrpt >= 529 && nrpt <= 599;
      const bEU = nrpt >= 520001 && nrpt <= 594000;
      const t = words(msg.clean);
      const n = t.length;
      let t0 = t[n - 2]!;
      const t1 = t0.slice(-1);
      let bFD = t1 >= 'A' && t1 <= 'F' && t0.length <= 3 && n >= 9;
      if (qint(t0.replaceAll(t1, '')) < 1) bFD = false;
      if (bFD) t0 = t[n - 3]!;
      if ((spec === 'EU_VHF' || spec === 'RTTY' || spec === 'FIELD_DAY') && msg.string.includes('<...>')) return 'ret:hash-contest';
      if (mw.length > 4 && (W(2).includes(B) || W(2) === 'DE') && (W(3).includes(partner) || this.doubleClicked || bEU || this.qsoProgress === CALLING)) {
        if (isGrid(W(4)) && spec !== 'EU_VHF') {
          if (spec === 'NA_VHF' || spec === 'WW_DIGI' || spec === 'ARRL_DIGI') {
            this.setTxMsg(3);
            this.qsoProgress = ROGER_REPORT;
          } else {
            this.setTxMsg(2);
            this.qsoProgress = REPORT;
          }
        } else if (isGrid(w34) && spec === 'EU_VHF') {
          if (nrpt === 0) {
            this.setTxMsg(2);
            this.qsoProgress = REPORT;
          } else if (w2 === 'R') {
            this.setTxMsg(4);
            this.qsoProgress = ROGERS;
          } else {
            this.setTxMsg(3);
            this.qsoProgress = ROGER_REPORT;
          }
        } else if (spec === 'RTTY' && bRTTY) {
          if (w2 === 'R') {
            this.setTxMsg(4);
            this.qsoProgress = ROGERS;
          } else {
            this.setTxMsg(3);
            this.qsoProgress = ROGER_REPORT;
          }
        } else if (spec === 'FIELD_DAY' && bFD) {
          if (t0 === 'R') {
            this.setTxMsg(4);
            this.qsoProgress = ROGERS;
          } else {
            this.setTxMsg(3);
            this.qsoProgress = ROGER_REPORT;
          }
        } else {
          const w3 = W(4);
          const w3n = qint(w3);
          if (w3 === 'RRR' || (w3n === 73 && this.qsoProgress === ROGERS) || w3 === 'RR73' || (w3 === 'R' && this.qsoProgress !== REPORT)) {
            let done = false;
            if (/^R(?!R73|RR)/.test(w3) && this.qsoProgress !== ROGER_REPORT) this.ntx = 4;
            else if (w3 === 'RR73' && this.s.skip73 && this.s.autoSeq && this.qsoProgress >= ROGER_REPORT) {
              // (their RR73 to my roger: done; logged now, CQ next, no 73)
              if (this.s.promptToLog || this.s.autoLog) this.pendingLog = true;
              else this.ceaseAutoTxAfterQso();
              this.ntx = 6;
              this.qsoProgress = CALLING;
              done = true;
            } else if ((this.qsoProgress > CALLING && this.qsoProgress < ROGERS) || /^RR(?:R|73)$/.test(w3)) this.ntx = 5;
            else if (this.qsoProgress === ROGERS) {
              if (this.s.promptToLog || this.s.autoLog) this.pendingLog = true;
              else this.ceaseAutoTxAfterQso();
              this.ntx = 6;
            } else if (this.tx1Enabled) {
              this.ntx = 1;
              this.qsoProgress = REPLYING;
            } else {
              this.ntx = 2;
              this.qsoProgress = REPORT;
            }
            if (!done && this.qsoProgress >= ROGER_REPORT) this.qsoProgress = SIGNOFF;
          } else if (this.qsoProgress >= REPLYING && w3.startsWith('R')) {
            this.ntx = 4;
            this.qsoProgress = ROGERS;
          } else if (this.qsoProgress >= CALLING) {
            if ((w3n >= -50 && w3n <= 49) || (w3n >= 529 && w3n <= 599)) {
              if (spec === 'EU_VHF' || spec === 'FIELD_DAY' || spec === 'RTTY') {
                this.setTxMsg(2);
                this.qsoProgress = REPORT;
              } else if (w3.startsWith('R-') || w3.startsWith('R+')) {
                this.setTxMsg(4);
                this.qsoProgress = ROGERS;
              } else {
                this.setTxMsg(3);
                this.qsoProgress = ROGER_REPORT;
              }
            }
          }
        }
      } else if (mw.length === 5 && B === W(1)) {
        // ("MYCALL RR73; NEXT <DX> rpt": the multi-stream form)
        if (this.s.promptToLog || this.s.autoLog) this.pendingLog = true;
        else this.ceaseAutoTxAfterQso();
        this.ntx = 6;
      } else if (this.qsoProgress >= ROGERS && mw.length > 3 && W(2).includes(B) && W(3) === '73') {
        this.ntx = 5;
        this.qsoProgress = SIGNOFF;
      } else if (!(this.autoReply && this.qsoProgress > CALLING)) {
        if (mw.length > 5 && W(2).includes(B) && W(5) === 'OOO') {
          this.ntx = 3;
          this.qsoProgress = ROGER_REPORT;
        } else if (!is73) {
          this.ntx = 2;
          this.qsoProgress = REPORT;
        } else return 'ret:73-nothing';
      } else return 'ret:nothing';
    } else if (firstcall === 'DE' && mw.length > 4 && W(4) === '73') {
      if (this.tx1Enabled) {
        this.ntx = 1;
        this.qsoProgress = REPLYING;
      } else {
        this.ntx = 2;
        this.qsoProgress = REPORT;
      }
    } else if (is73 && !msg.isStandard) {
      this.ntx = 5;
      this.qsoProgress = SIGNOFF;
    } else if (!(this.auto && this.ntx === 3 && msg.string.includes('73 '))) {
      // ("just work them": a CQ, a QRZ, a message to someone else)
      if (this.tx1Enabled) {
        this.ntx = 1;
        this.qsoProgress = REPLYING;
      } else {
        this.ntx = 2;
        this.qsoProgress = REPORT;
      }
    }
    // ---- reacting
    if (this.autoReply) this.callingCQ = this.qsoProgress === CALLING;
    if (!shift) this.rxFreq = frequency;
    const s2 = msg.clean.trim();
    if (isCallsign(hiscall) && (baseCall !== partner || baseCall !== hiscall)) {
      if (partner !== baseCall) this.dxGrid = '';
      if (!(s2.includes(' ' + this.myCall + ' ') && s2.slice(22).includes(' 73') && this.s.respondCQ === 'CQ: Max dB')) this.setDxCall(hiscall);
    }
    if (isGrid(hisgrid) && this.dxGrid.slice(0, 4) !== hisgrid) this.dxGrid = hisgrid;
    if (this.doubleClicked) {
      const r = msg.report(B, baseCallsign(this.dxCall));
      if (r !== null) this.rptRcvd = r;
    }
    this.setRpt(qint(msg.reportStr()));
    this.genStdMsgs(String(this.rpt));
    if (this.transmitting) this.restart = true;
    if (!(autoSeq && !this.doubleClicked && !this.alwaysRR73)) {
      if (this.s.quickCall && this.doubleClicked) this.autoTxMode(true);
      this.doubleClicked = false;
    }
    // (logQSOTimer.start(0): after processMessage returns)
    if (this.pendingLog) {
      this.pendingLog = false;
      this.logQso();
    }
    return 'reacted';
  }

  // ------------------------------------------------------------------------------------------------ auto_sequence 7496

  private autoSequence(msg: DecodedText, startTol = 25, stopTol = 50): string {
    const mw = msg.messageWords();
    const is73 = mw.some((x) => x === '73' || x === 'RR73');
    const mnh = noBrackets(msg.clean.slice(22));
    if (!(mw.length > 3 && (msg.isStandard || is73))) return 'skip';
    const df = msg.freq();
    const within = Math.abs(this.rxFreq - df) <= startTol || Math.abs(this.txFreq - df) <= startTol;
    const dx = this.dxCall;
    const dxb = baseCallsign(dx);
    const acceptable73 =
      is73 &&
      this.qsoProgress >= ROGER_REPORT &&
      ((msg.isStandard && (mw.includes(this.baseCall) || mw.includes(this.myCall) || mw.includes(dx) || mw.includes(dxb) || mw.includes('DE'))) || !msg.isStandard);
    const w = words(mnh);
    let w2 = '';
    let nrpt = 0;
    if (w.length > 2) {
      w2 = w[2]!;
      if (w.length > 3) {
        nrpt = qint(w2);
        if (w2 === 'R') nrpt = qint(w[3]!);
      }
    }
    const bEU = nrpt >= 520001 && nrpt <= 594000;
    const W = (i: number) => mw[i] ?? '';
    const esc = this.baseCall.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    // (a) the DX answering someone else on (or near) my Tx frequency, while I call him: Halt Tx
    if (
      this.auto &&
      (this.qsoProgress === REPLYING || (!this.tx1Enabled && this.qsoProgress === REPORT)) &&
      Math.abs(this.txFreq - df) <= stopTol &&
      W(2) !== 'DE' &&
      !new RegExp('(^(CQ|QRZ))|' + esc).test(W(2)) &&
      W(3).includes(dxb)
    ) {
      // (not WSJT-X's with "then call CQ" after unanswered calls: the DX dropped, Enable Tx kept, on with the run)
      if (this.s.afterMaxCalls === 'cq') {
        this.callCq();
        this.freshCq = false;
        return 'dropped';
      }
      this.haltTx();
      return 'halted';
    }
    // (b) the next step of the QSO
    if (
      this.auto &&
      this.s.autoSeq &&
      ((!this.callingCQ &&
        !this.sentFirst73 &&
        ((W(2).includes(this.baseCall) && (W(3).includes(dxb) || bEU)) ||
          W(1) === this.baseCall ||
          (within && (acceptable73 || (W(2) === 'DE' && w2.includes(baseCallsign(this.dxCall))))))) ||
        (this.callingCQ && this.autoReply && ((within && W(2) === 'DE') || W(2).includes(this.baseCall))))
    )
      return 'processed:' + this.processMessage(msg);
    return 'ignored';
  }

  // ------------------------------------------------------------------------------------------------ a decode (readFromStdout)

  /** One decode, as it arrives (Wait & Reply, CQ: First, auto-sequencing, the report received). */
  onDecode(d: Decode): string[] {
    const line = decodeLine(d, this.s.mode, true);
    // (guiUpdate 8180-8183, every 100 ms)
    if (!this.auto && this.sentFirst73) this.sentFirst73 = false;
    const d0 = new DecodedText(line, d.isStandard);
    const dd = new DecodedText(line.replaceAll('TU; ', ''), d.isStandard);
    if (this.neverTo(d.message)) return ['never'];
    if (this.hound) return [this.houndDecode(d, d0)];
    const text = noBrackets(dd.string);
    const out: string[] = [];
    // Wait & Reply 6433: the DX calls me while Enable Tx is off
    if (this.dxCall && text.includes(' ' + this.myCall + ' ' + this.dxCall) && !text.includes('73 ') && this.s.waitFeatures && !this.auto) {
      this.idleMinutes = 0;
      this.doubleClicked = true;
      this.processMessage(d0);
      this.autoTxMode(true);
      out.push('waitReply');
    }
    // CQ: First 7020
    // (not WSJT-X's: a sign-off to me isn't a call; calling CQ straight after a QSO, the last one's 73 comes in then)
    // (nor is my own call as the sender: my signal heard back, or someone using my call)
    const fromMe = (() => {
      const w = d.message.trim().toUpperCase().replace(/[<>]/g, '').split(/\s+/);
      const de = w[0] === this.myCall || w[0] === this.baseCall ? w[1] : undefined;
      return !!de && (baseCallsign(de) === this.baseCall || de === this.myCall);
    })();
    const signOff = /\b(73|RR73|RRR)$/.test(text.trim()) || this.freshCq || fromMe;
    if (this.auto && this.callingCQ && text.includes(' ' + this.myCall + ' ') && !signOff && !this.selected && this.s.autoSeq && this.s.respondCQ === 'CQ: First') {
      this.doubleClicked = true;
      this.selected = true;
      this.autoTxMode(true);
      this.processMessage(d0);
      out.push('cqFirst');
    }
    // CQ: Max Dist 7034, Max dB 7071, Min dB 7103: of the stations answering my CQ, the farthest (the strongest, the
    // weakest) so far takes over (callingCQ holds until my next transmission: the best of the period's callers)
    const pick = this.s.respondCQ;
    if (
      (pick === 'CQ: Max Dist' || pick === 'CQ: Max dB' || pick === 'CQ: Min dB') &&
      this.auto &&
      this.callingCQ &&
      this.s.autoSeq &&
      text.includes(' ' + this.myCall + ' ') &&
      !text.includes('73 ') &&
      !signOff
    ) {
      const [deCall, deGrid] = dd.deCallAndGrid();
      let better = false;
      if (pick === 'CQ: Max Dist') {
        const g = isGrid(deGrid) ? deGrid : this.gridOf(deCall);
        const p = g ? path(this.myLocator || this.myGrid, g) : null;
        const km = p ? Math.round(p.km) : 1;
        if (km > this.maxDPoints) {
          this.maxDPoints = km;
          better = true;
        }
      } else if (pick === 'CQ: Max dB') {
        if (d.snr > this.maxdBPoints) {
          this.maxdBPoints = d.snr;
          better = true;
        }
      } else if (d.snr < this.mindBPoints) {
        this.mindBPoints = d.snr;
        better = true;
      }
      if (better) {
        this.doubleClicked = true;
        this.autoTxMode(true);
        this.processMessage(d0);
        this.setDxCall(deCall);
        this.genStdMsgs(String(d.snr));
        this.rxFreq = Math.round(d.freq);
        this.setTxMsg(this.ntx);
        out.push('cqBest');
      }
    }
    out.push(this.autoSequence(dd, 25, 50));
    // m_rptRcvd 7438
    const r = dd.report(this.baseCall, baseCallsign(this.dxCall));
    const [dc] = dd.deCallAndGrid();
    const t = baseCallsign(this.dxCall);
    const dxCall = dd.call();
    if (r && (this.baseCall === baseCallsign(dxCall) || dxCall === 'DE') && (t === dc || this.dxCall === dc || !t)) this.rptRcvd = r;
    return out;
  }

  /** A message to me from a station on the never-answer list, which nothing here is to take up: not in the QSO the
   *  operator has with it (to its end: its roger or 73 again, my last not copied, included). */
  private neverTo(message: string): boolean {
    const { call } = senderOf(message);
    if (!call || !this.never(call)) return false;
    const w = message.trim().toUpperCase().replace(/[<>]/g, '').replace(/^.*; /, '').split(/\s+/);
    if (baseCallsign(w[0]!) !== this.baseCall && w[0] !== 'DE') return false;
    const mine = !!this.dxCall && baseCallsign(this.dxCall) === baseCallsign(call);
    return !(mine && (!this.callingCQ || /^(R[+-]\d\d|RRR|RR73|73)$/.test(w.at(-1)!)));
  }

  /** Hound: a decode from the Fox (nothing else moves a hound's QSO). */
  private houndDecode(d: Decode, dt: DecodedText): string {
    if (d.isTxLine) return 'ignored';
    const k = H.react(d.message, { myCall: this.myCall, fox: this.dxCall, hasTx3: !!this.tx[3]!.trim() }, baseCallsign);
    if (!k) return 'ignored';
    this.houndState = { ...this.houndState, superFox: !!d.superFox };
    if (k.done) {
      this.haltTx();
      this.logQso();
      this.houndState = { ...this.houndState, reply: 'none' };
    }
    if (k.report !== null) {
      this.rptRcvd = k.report;
      this.rptSent = dt.reportStr();
      this.houndState = { ...this.houndState, reply: 'pending', foxHz: d.freq };
      this.ntx = 3;
      this.qsoProgress = ROGER_REPORT;
      this.setRpt(dt.snr());
      this.rxFreq = d.freq;
      if (!d.superFox) this.txFreq = d.freq;
      // (logged, or stopped, in this very message: it's the next QSO's report)
      this.halted = false;
      if (!this.auto) this.autoTxMode(true);
      if (this.transmitting) this.restart = true;
      return 'houndReply';
    }
    if (k.other && dt.timeInSeconds() % 30 !== 15) {
      this.processMessage(dt);
      return 'houndOther';
    }
    return k.done ? 'houndDone' : 'ignored';
  }

  /** Whether a decode goes in the Rx Frequency pane (bDisplayRight 7268-7344, FT8/FT4 without Fox): within
   * 10 Hz of the Rx frequency, addressed to me (its first word my call, exactly: 7276-7286), or "my-call DX-call". */
  rxPane(d: Decode): boolean {
    const m = d.message.replace(/[<>]/g, '');
    if (Math.abs(d.freq - this.rxFreq) <= 10) return true;
    if (m.split(' ').filter(Boolean)[0] === this.myCall) return true;
    return !!this.dxCall && m.includes(this.baseCall + ' ' + this.dxCall);
  }

  /** CQ: First's latch released (6 s after it took a caller). */
  release(): void {
    this.selected = false;
  }

  // ------------------------------------------------------------------------------------------------ the start of a transmission (guiUpdate 7880-8215)

  /** My slot's first moment with Enable Tx on (`edge`): the message to send ('' with Halt Tx: none). Without `edge`,
   * the message made again mid-transmission (`restart`, WSJT-X's 4.2: the 73 and log rules run again, the progress
   * and the watchdog don't move). */
  txStart(edge = true): string {
    this.restart = false;
    if (this.hound) {
      const p = H.txStart(this.houndState, { edge, auto: this.auto, ntx: this.ntx, txHz: this.txFreq });
      this.houndState = p.next;
      if (p.hz === 'random') this.txFreq = this.randomHz();
      else if (p.hz !== null) this.txFreq = p.hz;
      if (this.ntx !== 3) this.ntx = 1;
    }
    const txmsg = this.tx[this.ntx]!.trim();
    if (!txmsg) {
      this.haltTx();
      return '';
    }
    if (!this.auto && !this.transmitting) return '';
    const msgsent = txmsg.toUpperCase();
    this.lastMessageSent = this.currentMessage;
    this.currentMessage = msgsent;
    this.callingCQ = this.ntx === 6 || /^(CQ|QRZ) /.test(msgsent);
    const parts = words(msgsent);
    if (parts.length > 2) {
      parts[0] = noBrackets(parts[0]!);
      parts[1] = noBrackets(parts[1]!);
    }
    const is73of = (p: string[]) => p.includes('73') || p.includes('RR73');
    const is73 = is73of(parts);
    this.sentFirst73 = is73 && !is73of(words(this.lastMessageSent));
    if (this.sentFirst73 || (is73 && this.qsoProgress === CALLING)) {
      if ((this.s.promptToLog || this.s.autoLog) && this.qsoProgress !== CALLING) this.logAfter = true;
      else this.ceaseAutoTxAfterQso();
    }
    // (not WSJT-X's: my first RRR to the station in hand logs the QSO, as RR73 does when it goes (the same roger,
    // reports both ways by now): one whose 73 never comes isn't lost. Their 73 later doesn't log it again.)
    const rrrFirst = parts.length === 3 && parts[2] === 'RRR' && !!this.dxCall && parts[0] === this.dxCall && words(this.lastMessageSent)[2] !== 'RRR';
    const b = this.s.autoSeq;
    if (is73 && (this.s.disableTxOn73 || b)) {
      this.autoTxMode(false);
      if (b) {
        this.ntx = 6;
        this.qsoProgress = CALLING;
      }
    }
    if (parts.length >= 3 && (parts[1] === this.myCall || parts[1] === this.baseCall)) {
      const p2 = parts[2]!;
      if (isInt(p2) && parseInt(p2, 10) >= -50 && parseInt(p2, 10) < 50) this.rptSent = p2;
      else if (p2[0] === 'R' && isInt(p2.slice(1)) && parseInt(p2.slice(1), 10) >= -50 && parseInt(p2.slice(1), 10) < 50) this.rptSent = p2.slice(1);
    }
    if (edge) {
      if (this.s.watchdogMin && msgsent !== this.msgSent0) {
        this.idleMinutes = 0;
        this.msgSent0 = msgsent;
      }
      this.qsoProgress = PROG_OF_TX[this.ntx] ?? this.qsoProgress;
      this.transmitting = true;
      // (startTx2 8526: Calling CQ forces Call 1st)
      if (this.ntx === 6 && this.s.forceCallFirst && this.s.respondCQ === 'CQ: None') {
        this.s.autoSeq = true;
        this.s.respondCQ = 'CQ: First';
      }
    }
    if (this.logAfter) {
      this.logAfter = false;
      this.logQso();
    }
    if (rrrFirst && this.s.logOnRrr && (this.s.promptToLog || this.s.autoLog)) this.logQso(false);
    if (is73) this.resumeCq();
    return msgsent;
  }

  /** Double-click on Tx4: RRR ⇄ RR73 (FT4 and FT2: always RR73). */
  toggleTx4(): void {
    const compound = this.myCall !== this.baseCall;
    this.sendRR73 = !((compound && !shortList(this.myCall)) || this.sendRR73);
    if (this.alwaysRR73) this.sendRR73 = true;
    this.genStdMsgs(String(this.rpt));
  }

  /** The Tx watchdog, minutes (0: off): as set, but in FST4 at least four of my overs (six minutes are hardly one of
   *  its longer ones). */
  get watchdog(): number {
    const set = this.s.watchdogMin;
    return set && this.s.mode === 'FST4' ? Math.max(set, Math.ceil((8 * this.TR) / 60)) : set;
  }

  /** Each UTC minute: the watchdog counts while Enable Tx is on. */
  minuteTick(): void {
    if (this.watchdog) {
      if (this.idleMinutes < this.watchdog) this.idleMinutes += 1;
      if (!this.auto) this.idleMinutes = 0;
    } else this.idleMinutes = 0;
  }

  /** The operator's last action (a key, a click, in any of the page's windows), ms. */
  touchedAt = Date.now();

  /** The operator did something (a key, a click): the watchdog starts again, and the operator timeout. */
  touched(): void {
    this.idleMinutes = 0;
    this.touchedAt = Date.now();
  }

  /** The watchdog's check: true when it trips (Enable Tx off, the transmission cut). */
  guiTick(): boolean {
    if ((this.transmitting || this.auto) && this.watchdog && this.idleMinutes >= this.watchdog) {
      this.watchdogTripped = true;
      if (this.auto) this.autoTxMode(false);
      return true;
    }
    return false;
  }

  /** What a case checks (and what a page shows). */
  snap() {
    return {
      ntx: this.ntx,
      qsoProgress: this.progress,
      txEnabled: this.auto,
      txFirst: this.txFirst,
      txFreq: this.txFreq,
      rxFreq: this.rxFreq,
      dxCall: this.dxCall,
      dxGrid: this.dxGrid,
      rpt: fmtRpt(this.rpt),
      callingCQ: this.callingCQ,
      txMessages: Object.fromEntries([1, 2, 3, 4, 5, 6].map((i) => [`tx${i}`, this.tx[i]!.trim()])),
      logPrompt: this.log,
      logCount: this.logCount,
      rptSent: this.rptSent,
      rptRcvd: this.rptRcvd,
      sendRR73: this.sendRR73,
      halted: this.halted,
      restart: this.restart,
      idleMinutes: this.idleMinutes,
      watchdogTripped: this.watchdogTripped,
      doubleClickedFlag: this.doubleClicked,
    };
  }
}
