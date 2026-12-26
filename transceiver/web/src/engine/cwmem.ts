// CW message memories: text with macros, sent by a button or each one's key (1–8 by default; any key can be set).
//   {MYCALL}  the station's call          {CALL}  the other station's (the call box)
//   {MYLOC}   the station's locator
//   {AUTORST} the report worked out from what the transmitting receiver heard (engine/report.ts), cut as {RST} is
//   {RST}     the report (599 by default) {NR}    the serial number, three digits at least
//   {EXCH}    the exchange as the logbook sends it: its serial (as {NR}), a zone, a state; no logbook's, the serial
//   {INC}     the serial goes up by one once the message is sent (sends nothing)
// Cut numbers (an option): 0 sent as T and 9 as N in the report and serial (599 → 5NN, 001 → TT1).
// Prosigns as for typed text: <AR>, <SK>, <BT>, <BK>.
// RTTY's messages (RTTY_BOOK) are the same, kept apart, with {NL} a new line (CR LF on the air) and no prosigns.
// PSK's (PSK_BOOK) too, in small letters as well as capitals, for a chat rather than a contest:
//   {NAME}    the other operator's name, when the log entry has it (else nothing)
//   {MYNAME} {MYQTH} {MYRIG}  ours, set in the messages' editor
// and a second set for contests (PSK_CONTEST_BOOK), RTTY's messages to start with (engine/pskset.ts says which is used).

import { normalise, RESERVED } from './keys';

export interface Memory {
  label: string;
  text: string;
  /** Its shortcut, a binding as engine/keys reads a key press ("1", "F1", "Alt+q"); '' none. */
  key: string;
}

export interface CwMemories {
  list: Memory[];
  /** The next serial number. */
  nr: number;
  rst: string;
  cut: boolean;
  /** PSK's: {MYNAME}, {MYQTH}, {MYRIG}. */
  about?: About;
}

export interface About {
  name: string;
  qth: string;
  rig: string;
}
const NO_ABOUT: About = { name: '', qth: '', rig: '' };

export const SLOTS = 8;

/** The default keys: 1–8. */
const k = (i: number) => String(i + 1);

// A contest's running and search-and-pounce messages, as the common loggers have them: CQ, the exchange (with cut
// numbers: 5NN), TU (the QSO done, and the call again for the pile), the calls alone, the exchange again, a request to
// repeat, and the check that a frequency is free.
export const DEFAULT_MEMORIES: Memory[] = [
  { label: 'CQ', text: 'CQ TEST {MYCALL} {MYCALL} TEST' },
  { label: 'Exch', text: '{CALL} {RST} {EXCH}' },
  { label: 'TU', text: 'TU {MYCALL} {INC}' },
  { label: 'My call', text: '{MYCALL}' },
  { label: 'His call', text: '{CALL}' },
  { label: 'Repeat', text: '{RST} {EXCH} {RST} {EXCH}' },
  { label: 'AGN?', text: 'AGN?' },
  { label: 'QRL?', text: 'QRL?' },
].map((m, i) => ({ ...m, key: k(i) }));

// RTTY's, as RTTY contests send them: each a line of its own, the call and the exchange twice (a hit on one copy
// leaves the other), the report in full (599: no cut numbers on RTTY), the serial moving on with TU.
export const RTTY_MEMORIES: Memory[] = [
  { label: 'CQ', text: 'CQ TEST {MYCALL} {MYCALL} CQ{NL}' },
  { label: 'Exch', text: '{CALL} {RST} {EXCH} {EXCH} {CALL}{NL}' },
  { label: 'TU', text: 'TU {MYCALL} TEST {INC}{NL}' },
  { label: 'My call', text: '{MYCALL} {MYCALL}{NL}' },
  { label: 'S&P exch', text: '{CALL} TU {RST} {EXCH} {EXCH} {MYCALL}{NL}' },
  { label: 'Repeat', text: '{RST} {EXCH} {EXCH} {RST} {EXCH} {EXCH}{NL}' },
  { label: 'AGN?', text: 'AGN AGN{NL}' },
  { label: 'QRL?', text: 'QRL?{NL}' },
].map((m, i) => ({ ...m, key: k(i) }));

// PSK's: a chat's overs, as they're sent on PSK31: who to whom at both ends, the report twice, short.
export const PSK_MEMORIES: Memory[] = [
  { label: 'CQ', text: 'CQ CQ CQ de {MYCALL} {MYCALL} {MYCALL}{NL}CQ CQ CQ de {MYCALL} {MYCALL} {MYCALL} pse k{NL}' },
  { label: 'Answer', text: '{CALL} {CALL} de {MYCALL} {MYCALL} {MYCALL} pse k{NL}' },
  { label: 'Report', text: '{CALL} de {MYCALL}{NL}Tnx for the call {NAME}. Ur RST {RST} {RST}. My name is {MYNAME} {MYNAME}, QTH {MYQTH}, loc {MYLOC}. How copy?{NL}{CALL} de {MYCALL} k{NL}' },
  { label: 'Station', text: '{CALL} de {MYCALL}{NL}FB {NAME}. My station: {MYRIG}.{NL}BTU {CALL} de {MYCALL} k{NL}' },
  { label: 'BTU', text: 'BTU {NAME}. {CALL} de {MYCALL} k{NL}' },
  { label: '73', text: '{CALL} de {MYCALL}{NL}Tnx for a nice QSO {NAME}, 73 es gd dx.{NL}{CALL} de {MYCALL} sk{NL}' },
  { label: 'Repeat?', text: '{CALL} de {MYCALL}{NL}Sri {NAME}, some lost. Pse rpt? k{NL}' },
  { label: 'QRZ?', text: 'QRZ? de {MYCALL} {MYCALL} k{NL}' },
].map((m, i) => ({ ...m, key: k(i) }));

/** A set of memories: where they're kept and what they start as. */
export interface Book {
  key: string;
  defaults: Memory[];
  /** Its mode, as it's said and logged. */
  mode: string;
  /** {NL} is a new line (RTTY, PSK). */
  lines: boolean;
  /** Cut numbers to start with (CW's contest messages: 5NN). */
  cut: boolean;
  /** Another book it's a set of: one call box and one sender for both. */
  of?: string;
  /** Small letters too, and {NAME} and what's said of oneself (PSK). */
  chat?: true;
}
export const CW_BOOK: Book = { key: 'hl2trx.cwMemories', mode: 'CW', defaults: DEFAULT_MEMORIES, lines: false, cut: true };
export const RTTY_BOOK: Book = { key: 'hl2trx.rttyMemories', mode: 'RTTY', defaults: RTTY_MEMORIES, lines: true, cut: false };
export const PSK_BOOK: Book = { key: 'hl2trx.pskMemories', mode: 'PSK31', defaults: PSK_MEMORIES, lines: true, cut: false, chat: true };
export const PSK_CONTEST_BOOK: Book = { key: 'hl2trx.pskContestMemories', of: PSK_BOOK.key, mode: 'PSK31', defaults: RTTY_MEMORIES, lines: true, cut: false };
/** What its call box and its sender go by. */
export const ownerOf = (b: Book): string => b.of ?? b.key;
export const BOOKS: readonly Book[] = [CW_BOOK, RTTY_BOOK, PSK_BOOK];

export function empty(book: Book = CW_BOOK): CwMemories {
  return { list: book.defaults.map((m) => ({ ...m })), nr: 1, rst: '599', cut: book.cut, ...(book.chat ? { about: NO_ABOUT } : {}) };
}

export interface Expanded {
  text: string;
  /** The serial number goes up once this is sent. */
  inc: boolean;
  /** Macros with nothing to put in (an empty call box, no station call), or unknown. */
  missing: string[];
}

/** The exchange as sent: a logbook's ("#" the serial; its report left out, {RST} sends that), none the serial. */
function exchange(template: string, nr: string, cutIt: boolean): string {
  const t = template.trim().toUpperCase().replace(/^5[1-9N]{1,2}\s+(?=\S)/, '') || '#';
  // (cut as the report and serial are: numbers only, never a locator's or a state's)
  return t.replace(/\S+/g, (w) => (w === '#' || !cutIt || !/^\d+$/.test(w) ? w : cut(w))).replace(/#/g, nr);
}
/** A message with the serial number in it, itself or in the logbook's exchange. */
export const usesSerial = (text: string, exch = ''): boolean => /\{NR\}/i.test(text) || (/\{EXCH\}/i.test(text) && (!exch.trim() || exch.includes('#')));

function cut(s: string): string {
  return s.replace(/0/g, 'T').replace(/9/g, 'N');
}

export function expand(
  text: string,
  ctx: { myCall: string; myLoc?: string; call: string; rst: string; nr: number; /** The logbook's exchange sent, as it has it. */ exch?: string; cut: boolean; lines?: boolean; heardRst?: string; name?: string; about?: About },
): Expanded {
  const missing: string[] = [];
  let inc = false;
  let noName = false;
  const out = text.replace(/\{([A-Za-z]+)\}/g, (_, name: string) => {
    const n = name.toUpperCase();
    const need = (v: string) => {
      if (!v) missing.push(n);
      return v;
    };
    switch (n) {
      case 'MYCALL':
        return need(ctx.myCall);
      case 'MYLOC':
        return need(ctx.myLoc ?? '');
      case 'CALL':
        return need(ctx.call);
      case 'RST':
        return need(ctx.cut ? cut(ctx.rst) : ctx.rst);
      case 'AUTORST': {
        const r = ctx.heardRst ?? '';
        return need(ctx.cut ? cut(r) : r);
      }
      case 'NR':
      case 'EXCH': {
        const s = String(Math.max(0, Math.floor(ctx.nr))).padStart(3, '0');
        const nr = ctx.cut ? cut(s) : s;
        return n === 'NR' ? nr : exchange(ctx.exch ?? '', nr, ctx.cut);
      }
      case 'INC':
        inc = true;
        return '';
      case 'NAME':
        if (!ctx.about) break;
        if (!ctx.name) noName = true;
        return ctx.name ?? '';
      case 'MYNAME':
      case 'MYQTH':
      case 'MYRIG':
        if (!ctx.about) break;
        return need(n === 'MYNAME' ? ctx.about.name : n === 'MYQTH' ? ctx.about.qth : ctx.about.rig);
      case 'NL':
        if (ctx.lines) return '\n';
        break;
    }
    missing.push(n);
    return '';
  });
  if (ctx.lines) {
    // (lines kept: spaces within each tidied; a message ending in {NL} ends its line)
    const t = out
      .split('\n')
      .map((l) => l.replace(/\s+/g, ' ').trim())
      // (no name: "for the call ." closed up)
      .map((l) => (noName ? l.replace(/ ([.,!?])/g, '$1') : l))
      .join('\n')
      .replace(/^\n+/, '');
    return { text: t, inc, missing };
  }
  return { text: out.replace(/\s+/g, ' ').trim(), inc, missing };
}

/** A report as it can be sent: digits and the cut-number letters, at most 3 (RST) or 4 characters. */
export function cleanRst(s: string): string {
  return s.toUpperCase().replace(/[^0-9TN]/g, '').slice(0, 4);
}

function aboutOf(v: unknown): About {
  const o = (v ?? {}) as Partial<About>;
  const s = (x: unknown, n: number) => (typeof x === 'string' ? x.slice(0, n) : '');
  return { name: s(o.name, 30), qth: s(o.qth, 60), rig: s(o.rig, 200) };
}

export function clamp(j: unknown, book: Book = CW_BOOK): CwMemories {
  const d = empty(book);
  const o = (j ?? {}) as Partial<CwMemories>;
  const keys = new Set<string>();
  const list = Array.from({ length: SLOTS }, (_, i) => {
    const m = Array.isArray(o.list) ? (o.list[i] as Partial<Memory> | undefined) : undefined;
    // (a key kept before keys could be set: the default; one key for one memory, the first to have it)
    let key = typeof m?.key === 'string' ? (m.key ? normalise(m.key) : '') : d.list[i]!.key;
    if (key && (keys.has(key) || RESERVED.includes(key))) key = '';
    if (key) keys.add(key);
    return {
      label: typeof m?.label === 'string' ? m.label.slice(0, 12) : d.list[i]!.label,
      // (a default kept from before {EXCH}: the serial alone, which it still is where the logbook's exchange is that)
      text: typeof m?.text === 'string' && m.text !== d.list[i]!.text.replace(/\{EXCH\}/g, '{NR}') ? m.text.slice(0, book.lines ? 400 : 200) : d.list[i]!.text,
      key,
    };
  });
  const nr = Number(o.nr);
  return {
    list,
    nr: Number.isFinite(nr) ? Math.min(99999, Math.max(1, Math.floor(nr))) : d.nr,
    // (may be empty while being typed: a message needing it then says so)
    rst: typeof o.rst === 'string' ? cleanRst(o.rst) : d.rst,
    cut: typeof o.cut === 'boolean' ? o.cut : d.cut,
    ...(book.chat ? { about: aboutOf(o.about) } : {}),
  };
}

export function load(book: Book = CW_BOOK): CwMemories {
  try {
    return clamp(JSON.parse(localStorage.getItem(book.key) ?? 'null'), book);
  } catch {
    return empty(book);
  }
}
export function save(m: CwMemories, book: Book = CW_BOOK): void {
  try {
    localStorage.setItem(book.key, JSON.stringify(m));
  } catch {
    /* (storage blocked) */
  }
  for (const f of subs) f(book.key, m);
}

/** Whoever shows a book's memories (the Transmit panel, the CW window): told of every save, so all show the same. */
const subs = new Set<(key: string, m: CwMemories) => void>();
export function subscribe(f: (key: string, m: CwMemories) => void): () => void {
  subs.add(f);
  return () => subs.delete(f);
}

/** A key press already acted on by one set of memories (two shown in one window must not both send). */
const handled = new WeakSet<object>();
export function claim(e: object): boolean {
  if (handled.has(e)) return false;
  handled.add(e);
  return true;
}

/** The memory a key press (read as a binding) sends; -1 none. A key that types a character (a digit, a letter) is
 * left to a text field being typed in; F-keys and keys with Ctrl, Alt or Meta send from anywhere. */
export function slotForKey(list: Memory[], binding: string | null, typing: boolean): number {
  if (!binding) return -1;
  if (typing && typesText(binding)) return -1;
  return list.findIndex((m) => m.key === binding);
}

/** A binding that types a character: no Ctrl, Alt or Meta, one character ("5", "q", "Shift+Q"). */
export function typesText(binding: string): boolean {
  const parts = binding.split(/\+(?!$)/);
  return !parts.some((p) => p === 'Ctrl' || p === 'Alt' || p === 'Meta') && parts[parts.length - 1]!.length === 1;
}

/** Sets memory i's key: another memory with it loses it (its index returned, to say so); '' leaves i without. */
export function setKey(list: Memory[], i: number, binding: string): { list: Memory[]; took: number } {
  const b = binding ? normalise(binding) : '';
  const took = b ? list.findIndex((m, j) => j !== i && m.key === b) : -1;
  return { list: list.map((m, j) => (j === i ? { ...m, key: b } : j === took ? { ...m, key: '' } : m)), took };
}

/** A memory's key being set (its editor waiting for a press): nothing else acts on keys meanwhile. */
export const recording = { on: false };

/** The other station's call, the {CALL} macro: one box for a book, wherever it's shown (a call clicked in the CW
 * decoder fills it; it can be typed). Not kept: it's for this QSO. */
const calls = new Map<string, string>();
const callSubs = new Set<() => void>();
export function getCall(book: Book = CW_BOOK): string {
  return calls.get(ownerOf(book)) ?? '';
}
export function setCall(c: string, book: Book = CW_BOOK): void {
  if (getCall(book) === c) return;
  calls.set(ownerOf(book), c);
  for (const f of callSubs) f();
}
export function subscribeCall(f: () => void): () => void {
  callSubs.add(f);
  return () => callSubs.delete(f);
}

/** A CW, RTTY or PSK window's sender, offered to the log window (F1–F8 send its memories, Esc stops, ESM). */
export interface Keyer {
  /** Memory i sent: false if it couldn't be (not transmitting here, a macro without a value: said why). */
  send(i: number): boolean;
  stop(): void;
}

const keyers = new Map<string, Keyer>();

/** A window's sender offered while it's open: the last one opened for a book is the one used. */
export function offerKeyer(bookKey: string, k: Keyer): () => void {
  keyers.set(bookKey, k);
  return () => {
    if (keyers.get(bookKey) === k) keyers.delete(bookKey);
  };
}

export function keyerFor(bookKey: string): Keyer | undefined {
  return keyers.get(bookKey);
}

export function anyKeyer(): Keyer[] {
  return [...keyers.values()];
}
