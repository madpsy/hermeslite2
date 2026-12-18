// JTTY's window logic as WSJT-X 3.3.0-beta13 has it (widgets/JttyMessages.hpp, JttyMacroSets.cpp, JttyLiveEntry.hpp,
// JttyKeyRouter.cpp, lib/jtty/JttyTransmit.cpp, JttyReceiveResultController.cpp, Radio.cpp), ported step for step:
// the filler and how receivers hide it, a decode line, the macros (their keys, %[ %] %L, the literal expansion of %M
// %H %Q %N %E %G %R), the three built-in macro sets and Enter Sends Message's steps, the Chat set's MyCall: prefix,
// live typing's commit plan, the keys, which messages count as on the QSO frequency, and the PSK Reporter rule. The
// encoder is the server's (crates/jtty); this is only what the window decides.

/** WSJT-X's filler ("diddle"): ordinary text, one frame of it, sent while there's nothing to send. */
export const FILLER = '<<<<<';
/** One frame on the air at 48 kHz (59 symbols of 1536 samples): live typing's commits go by it. */
export const SAMPLES_PER_FRAME = 59 * 1536;
/** Filler is queued again once less than this is left (WSJT-X's kJttyFillerLeadSamples). */
export const FILLER_LEAD_SAMPLES = SAMPLES_PER_FRAME / 2;
/** A pause after which a half-typed word goes (kJttyAutoAdvanceIdleMs). */
export const IDLE_FLUSH_MS = 1500;
/** Unbroken filler frames before PTT drops on its own, about 60 s (kJttyMaxDiddleFrames). */
export const MAX_FILLER_FRAMES = 32;
/** Shift+F11 / Shift+F12: the Tx frequency down or up this much. */
export const TX_STEP_HZ = 150;
/** F1–F8 and Shift+F1–F8. */
export const MACRO_KEYS = 16;
/** WSJT-X's JTTY Rx and Tx frequency range, and its tolerance steps (JTTY_FTol: 20 by default). */
export const FREQ_RANGE: [number, number] = [200, 5000];
export const FTOL_STEPS = [2, 5, 10, 20, 50, 100, 150, 200, 250, 300, 350, 400, 450, 500];
export const FTOL_DEFAULT = 20;

/** WSJT-X's JTTY dials, Hz (USB): models/FrequencyList.cpp, Modes::JTTY, every IARU region. None on 60 m. */
export const DIALS = [1.839e6, 3.572e6, 7.078e6, 10.14e6, 14.09e6, 18.104e6, 21.09e6, 24.92e6, 28.09e6, 50.16e6, 144.16e6];

// ---------------------------------------------------------------------------------------------------------------
// Qt's string helpers, as WSJT-X's code relies on them

/** QChar::isSpace: what QString::simplified and trimmed take as whitespace. */
export function isSpace(c: string): boolean {
  const u = c.charCodeAt(0);
  return (u >= 9 && u <= 13) || u === 32 || u === 0x85 || u === 0xa0 || u === 0x1680 || (u >= 0x2000 && u <= 0x200a) || u === 0x2028 || u === 0x2029 || u === 0x202f || u === 0x205f || u === 0x3000;
}

/** QString::trimmed. */
export function trimmed(s: string): string {
  let a = 0;
  let b = s.length;
  while (a < b && isSpace(s[a]!)) a++;
  while (b > a && isSpace(s[b - 1]!)) b--;
  return s.slice(a, b);
}

/** QString::simplified: trimmed, each run of whitespace one space. */
export function simplified(s: string): string {
  let out = '';
  let gap = false;
  for (const c of trimmed(s)) {
    if (isSpace(c)) gap = true;
    else {
      if (gap) out += ' ';
      gap = false;
      out += c;
    }
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// The filler

/** Only '<' and spaces (and not blank): a filler request or segment. */
export function isFiller(text: string): boolean {
  const t = trimmed(text);
  if (!t) return false;
  for (const c of t) if (c !== '<' && c !== ' ') return false;
  return true;
}

/** Each run of filler blocks (any spacing) one space, the string's own ends kept. */
export function collapseFillerRuns(text: string): string {
  return text.replace(/[\t\n\v\f\r ]*(?:<{5}[\t\n\v\f\r ]*)+/g, ' ');
}

/** What's shown of a message: its filler taken out. */
export function stripFiller(text: string): string {
  return simplified(collapseFillerRuns(text));
}

// ---------------------------------------------------------------------------------------------------------------
// Decode lines

/** QString("%1").arg(n, width): right-justified. */
const pad = (n: number, w: number) => String(n).padStart(w);

/** A decode line: "Freq SNR  Message" (Freq 4 wide, SNR 3). */
export function decodeLine(freq: number, snr: number, message: string): string {
  const f = pad(Math.round(freq), 4);
  return message ? `${f} ${pad(snr, 3)}  ${message}` : f;
}

/** A sent line, the SNR's place blank. */
export function txLine(freq: number, message: string): string {
  return `${pad(Math.round(freq), 4)}      ${message}`;
}

/** Punctuation off a chat word's ends (a call's SNR is looked up by its word). */
export function trimChatPunctuation(token: string): string {
  const p = ',;:.!?()[]{}<>"\'';
  let a = 0;
  let b = token.length;
  while (a < b && p.includes(token[a]!)) a++;
  while (b > a && p.includes(token[b - 1]!)) b--;
  return token.slice(a, b);
}

/** Whether a message goes in the QSO frequency pane: once there it stays, however it drifts. */
export function onQsoFrequency(alreadyThere: boolean, freq: number, rxHz: number, tol: number): boolean {
  return alreadyThere || Math.abs(freq - rxHz) < tol;
}

// ---------------------------------------------------------------------------------------------------------------
// Calls and grids (Radio.cpp)

const STANDARD_CALL = /^\s*([A-Z]{0,2}|[A-Z][0-9]|[0-9][A-Z])([0-9][A-Z]{0,3})(\/R|\/P)?\s*$/i;
/** A standard callsign (Radio::is_standard_callsign). */
export function isStandardCall(w: string): boolean {
  return STANDARD_CALL.test(w);
}

/** A decoded grid (Radio::decoded_grid_pattern): RR73 isn't one. */
export const GRID = /^(?![Rr]{2}73)[A-Ra-r]{2}[0-9]{2}([A-Xa-x]{2}){0,1}$/;

/** A spot for PSK Reporter from a message ended complete (ReceiveResultController::apply): the first word CQ, DE or
 * a standard call, the second the sender's standard call (not ours), a grid third if one is there. */
export function spotOf(text: string, myCall: string): { call: string; grid: string } | null {
  const f = simplified(text).split(' ').filter(Boolean);
  if (f.length < 2) return null;
  const [first, sender] = [f[0]!, f[1]!];
  const structured = (first.toUpperCase() === 'CQ' || first.toUpperCase() === 'DE' || isStandardCall(first)) && isStandardCall(sender);
  if (!structured || sender.toUpperCase() === myCall.toUpperCase()) return null;
  return { call: sender, grid: f.length >= 3 && GRID.test(f[2]!) ? f[2]! : '' };
}

// ---------------------------------------------------------------------------------------------------------------
// Macros

export type Profile = 'none' | 'fd' | 'rtty';

export interface MacroContext {
  myCall: string;
  hisCall: string;
  serial: number;
  profile: Profile;
  /** The Field Day or RTTY exchange as configured (normalised for Field Day). */
  exchange: string;
  grid: string;
  /** The DX's SNR, for %R (-10 without one). */
  snr: number;
}

/** sprintf's %03d. */
export function formatSerial(n: number): string {
  const s = String(Math.abs(Math.trunc(n))).padStart(n < 0 ? 2 : 3, '0');
  return n < 0 ? `-${s}` : s;
}

/** sprintf's %+03d. */
export function formatSnr(n: number): string {
  const v = Math.trunc(n);
  return (v < 0 ? '-' : '+') + String(Math.abs(v)).padStart(2, '0');
}

/** Field Day's class and section: "1AEMA" as "1A EMA" (a class's letter is A–F). */
export function normalizedFieldDayExchange(v: string): string {
  let e = simplified(v).toUpperCase();
  if (e.includes(' ')) return e;
  let i = 0;
  while (i < e.length && e[i]! >= '0' && e[i]! <= '9') i++;
  if (i > 0 && i + 1 < e.length && e[i]! >= 'A' && e[i]! <= 'F') e = `${e.slice(0, i + 1)} ${e.slice(i + 1)}`;
  return e;
}

/** nativeMacroContext: the exchange as the profile has it. */
export function macroContext(myCall: string, hisCall: string, serial: number, grid: string, snr: number, profile: Profile, exchange: string): MacroContext {
  return { myCall, hisCall, serial, grid, snr, profile, exchange: profile === 'fd' ? normalizedFieldDayExchange(exchange) : profile === 'rtty' ? exchange : '' };
}

/** What %E sends: the serial (no profile, or RTTY Roundup's "DX" or "#"), else the exchange as configured. */
export function exchangeText(c: MacroContext): string {
  const conf = simplified(c.exchange).toUpperCase();
  if (c.profile === 'none' || (c.profile === 'rtty' && (conf === 'DX' || conf === '#'))) return formatSerial(c.serial);
  return conf;
}

/** expandLiteralMacro: each placeholder in turn, left to right, what's put in not searched again. */
export function expandMacro(t: string, c: MacroContext): string {
  const rep = (s: string, ph: string, v: string) => {
    let at = s.indexOf(ph);
    while (at >= 0) {
      s = s.slice(0, at) + v + s.slice(at + ph.length);
      at = s.indexOf(ph, at + v.length);
    }
    return s;
  };
  let s = t;
  s = rep(s, '%M', c.myCall);
  s = rep(s, '%H', c.hisCall);
  s = rep(s, '%Q', c.hisCall);
  s = rep(s, '%N', formatSerial(c.serial));
  s = rep(s, '%E', exchangeText(c));
  s = rep(s, '%G', trimmed(c.grid).toUpperCase().slice(0, 4));
  s = rep(s, '%R', formatSnr(c.snr));
  return s;
}

/** A macro typed as %l means %L (only in macros: free text keeps %m as it is). */
export function normalizeMacroTokens(m: string): string {
  let out = '';
  for (let i = 0; i < m.length; i++) {
    out += m[i];
    if (m[i] === '%' && i + 1 < m.length && 'MHQNEGRL'.includes(m[i + 1]!.toUpperCase())) {
      out += m[i + 1]!.toUpperCase();
      i++;
    }
  }
  return out;
}

export interface MacroControl {
  text: string;
  pttOn: boolean;
  pttOff: boolean;
  logQso: boolean;
}

/** %[ keys up, %] ends the over, %L logs: wherever they are in the macro; the rest simplified. */
export function parseMacroControl(macro: string): MacroControl {
  const m = normalizeMacroTokens(macro);
  return {
    pttOn: m.includes('%['),
    pttOff: m.includes('%]'),
    logQso: m.includes('%L'),
    text: simplified(m.split('%[').join(' ').split('%]').join(' ').split('%L').join(' ')),
  };
}

/** %Q with %L: logs this QSO and opens the next (Call next becomes the DX call). */
export function startsNextQso(c: MacroControl): boolean {
  return c.logQso && c.text.includes('%Q');
}

export type EnterRole = 'off' | 'run' | 'sp';

export interface Macro {
  label: string;
  text: string;
}

export interface MacroSet {
  name: string;
  /** 'Run', 'S&P' or 'Chat' for a built-in set (its name fixed, its macros restorable); '' a set of the operator's. */
  builtIn: string;
  macros: Macro[];
  enter: EnterRole;
}

const E: Macro = { label: '', text: '' };
const fill = (ms: Macro[]) => [...ms, ...Array.from({ length: MACRO_KEYS - ms.length }, () => ({ ...E }))];

/** A built-in set as WSJT-X makes it. */
export function defaultMacroSet(name: string): MacroSet | null {
  if (name === 'Run')
    return {
      name,
      builtIn: name,
      enter: 'run',
      macros: fill([
        { label: 'CQ', text: '%[CQ %M CQ%]' },
        { label: 'Call Exch', text: '%[%H %E%]' },
        { label: 'TU CQ', text: '%[%H TU CQ %M CQ%L%]' },
        { label: 'My call', text: '%[%M%]' },
        { label: 'His call', text: '%[%H%]' },
        { label: 'TU Now', text: '%[TU NOW %Q %E%L%]' },
        { label: 'AGN?', text: '%[%H AGN?%]' },
        { label: 'Exch', text: '%[%E%]' },
      ]),
    };
  if (name === 'S&P')
    return {
      name,
      builtIn: name,
      enter: 'sp',
      macros: fill([
        { label: 'My call', text: '%[%M%]' },
        { label: 'Call Exch', text: '%[%H %E%]' },
        { label: 'TU', text: '%[TU %M%L%]' },
        { label: 'My call', text: '%[%M%]' },
        { label: 'His call', text: '%[%H%]' },
        { ...E },
        { label: 'AGN?', text: '%[AGN?%]' },
        { label: 'Exch', text: '%[%E%]' },
      ]),
    };
  if (name === 'Chat')
    return {
      name,
      builtIn: name,
      enter: 'off',
      macros: fill([
        { label: 'CQ', text: '%[CQ CQ CQ DE %M %M K%]' },
        { label: 'Open', text: '%[%H DE %M ' },
        { label: 'Over', text: 'BTU %H DE %M K%]' },
        { label: 'Sign off', text: '%H DE %M SK%]' },
        { label: 'CQ grid', text: '%[CQ %M %G%]' },
      ]),
    };
  return null;
}

export function defaultMacroSets(): MacroSet[] {
  return ['Run', 'S&P', 'Chat'].map((n) => defaultMacroSet(n)!);
}

/** "F1".."F8", "Shift+F1".."Shift+F8" (1-based). */
export function macroKeyName(key: number): string {
  if (key < 1 || key > MACRO_KEYS) return '';
  return key <= 8 ? `F${key}` : `Shift+F${key - 8}`;
}

/** The macro sets as kept (MacroLibrary::load): the built-ins first in their usual order (each as kept, else its
 * defaults), then the operator's as kept; a name used twice (case aside) kept once. */
export function cleanMacroSets(v: unknown): MacroSet[] {
  const loaded: MacroSet[] = [];
  for (const x of Array.isArray(v) ? v : []) {
    const o = x as Partial<MacroSet> | null;
    if (!o || typeof o !== 'object') continue;
    const builtIn = typeof o.builtIn === 'string' ? o.builtIn : '';
    const dflt = builtIn ? defaultMacroSet(builtIn) : null;
    if (builtIn && !dflt) continue;
    const name = builtIn ? builtIn : simplified(typeof o.name === 'string' ? o.name : '');
    if (!name) continue;
    const ms = Array.isArray(o.macros) ? o.macros : [];
    const macros = Array.from({ length: MACRO_KEYS }, (_, i) => {
      const m = ms[i] as Partial<Macro> | undefined;
      return { label: typeof m?.label === 'string' ? m.label : '', text: typeof m?.text === 'string' ? m.text : '' };
    });
    const enter: EnterRole = o.enter === 'run' || o.enter === 'sp' || o.enter === 'off' ? o.enter : (dflt?.enter ?? 'off');
    if (!loaded.some((s) => s.name.toLowerCase() === name.toLowerCase())) loaded.push({ name, builtIn, macros, enter });
  }
  return [...defaultMacroSets().map((d) => loaded.find((s) => s.builtIn === d.builtIn) ?? d), ...loaded.filter((s) => !s.builtIn)];
}

/** A set name not already in use, from `base` ("My set", "My set 2"...). */
export function uniqueName(sets: MacroSet[], base: string): string {
  const stem = simplified(base) || 'My set';
  const taken = (n: string) => sets.some((s) => s.name.toLowerCase() === n.toLowerCase());
  if (!taken(stem)) return stem;
  for (let n = 2; ; n++) if (!taken(`${stem} ${n}`)) return `${stem} ${n}`;
}

/** A copy of set `from` under a fresh name, appended (the operator's). */
export function addUserSet(sets: MacroSet[], name: string, from: number): MacroSet[] {
  const src = sets[from] ?? { name: '', builtIn: '', enter: 'off' as EnterRole, macros: fill([]) };
  return [...sets, { ...src, macros: src.macros.map((m) => ({ ...m })), name: uniqueName(sets, name), builtIn: '' }];
}

/** The operator's sets only; the name not blank, nor another's (case aside). Null: not allowed. */
export function renameSet(sets: MacroSet[], i: number, name: string): MacroSet[] | null {
  const n = simplified(name);
  if (!sets[i] || sets[i]!.builtIn || !n || sets.some((s, j) => j !== i && s.name.toLowerCase() === n.toLowerCase())) return null;
  return sets.map((s, j) => (j === i ? { ...s, name: n } : s));
}

/** The operator's sets only. Null: not allowed. */
export function removeSet(sets: MacroSet[], i: number): MacroSet[] | null {
  if (!sets[i] || sets[i]!.builtIn) return null;
  return sets.filter((_, j) => j !== i);
}

/** A built-in set's macros and Enter role as they came. Null: not a built-in. */
export function restoreDefaults(sets: MacroSet[], i: number): MacroSet[] | null {
  const d = sets[i]?.builtIn ? defaultMacroSet(sets[i]!.builtIn) : null;
  if (!d) return null;
  return sets.map((s, j) => (j === i ? { ...s, macros: d.macros, enter: d.enter } : s));
}

export type EnterStep = 'idle' | 'callSent' | 'exchangeSent' | 'done';

/** The macro key Enter sends next (0: none). Run: no DX call F1; then F2; then F3. S&P: F4, then F2, then F3. */
export function enterSendsKey(role: EnterRole, step: EnterStep, haveDxCall: boolean): number {
  if (role === 'off') return 0;
  if (role === 'run') {
    if (!haveDxCall) return 1;
    return step === 'idle' || step === 'callSent' ? 2 : step === 'exchangeSent' ? 3 : 1;
  }
  if (!haveDxCall) return 0;
  return step === 'idle' ? 4 : step === 'callSent' ? 2 : step === 'exchangeSent' ? 3 : 0;
}

/** The step after macro key `key` was sent, however it was sent. */
export function stepAfterKey(role: EnterRole, key: number, step: EnterStep): EnterStep {
  if (role === 'off') return step;
  switch (key) {
    case 1:
      return role === 'run' ? 'idle' : step;
    case 2:
      return 'exchangeSent';
    case 3:
      return 'done';
    case 4:
      return role === 'sp' ? 'callSent' : step;
    default:
      return step;
  }
}

/** Whether `text` names `myCall` as a word: the call, <CALL>, CALL/P, X/CALL, punctuation after it. */
export function textHasCall(text: string, myCall: string): boolean {
  const call = trimmed(myCall).toUpperCase();
  if (!call) return false;
  // (the base call: DL3WDG/P and DL3WDG the same station)
  let base = call;
  for (const part of call.split('/')) if (part.length > base.length || base.includes('/')) base = part;
  for (let word of text.toUpperCase().split(/\s+/).filter(Boolean)) {
    word = word.replace(/[<>]/g, '');
    while (word && '.,;:!?'.includes(word[word.length - 1]!)) word = word.slice(0, -1);
    if (word === call) return true;
    for (const part of word.split('/')) if (part === base) return true;
  }
  return false;
}

/** The Chat set's prefix: "CALL: " before text that doesn't name the call. */
export function withMyCallPrefix(text: string, myCall: string): string {
  const call = trimmed(myCall).toUpperCase();
  if (!call || !trimmed(text) || textHasCall(text, call)) return text;
  return `${call}: ${trimmed(text)}`;
}

/** Whether the text about to go is the over's first and so gets the prefix. */
export function overPrefixDue(enabled: boolean, chat: boolean, committed: number, nothingPending: boolean, prefixedThisOver: boolean, streaming: boolean, namesMyCall: boolean): boolean {
  return enabled && chat && committed === 0 && nothingPending && !(prefixedThisOver && streaming) && !namesMyCall;
}

// ---------------------------------------------------------------------------------------------------------------
// Live typing

/** Space-ended words in the text (one being typed doesn't count). */
export function completeWordCount(text: string): number {
  if (!text) return 0;
  const n = text.split(' ').filter(Boolean).length;
  return text.endsWith(' ') ? n : n - 1;
}

/** What to commit of the uncommitted text: up to its last `holdback` complete words (and any partial one) held;
 * forced, all of it. `text.slice(0, length) === text` of the plan. */
export function planCommit(text: string, force = false, holdback = 3): { text: string; length: number } {
  if (!text) return { text: '', length: 0 };
  if (force) return { text, length: text.length };
  const words = completeWordCount(text) - holdback;
  if (words <= 0) return { text: '', length: 0 };
  // To the end of the words-th word's spaces. (WSJT-X walks spaces, assuming single-spaced text with none in front:
  // " WORLD ", typed after a pause sent "HELLO", would give " " alone, nothing sent until the next pause.)
  let length = 0;
  for (let seen = 0; seen < words; seen++) {
    while (length < text.length && text[length] === ' ') length++;
    while (length < text.length && text[length] !== ' ') length++;
    while (length < text.length && text[length] === ' ') length++;
  }
  return { text: text.slice(0, length), length };
}

/** Commit once less than a frame is queued (exactly one: that frame is playing). */
export function shouldCommit(queuedSamples: number, threshold = SAMPLES_PER_FRAME): boolean {
  return queuedSamples < threshold;
}

// ---------------------------------------------------------------------------------------------------------------
// Keys (JttyKeyRouter.cpp)

export type KeyFocus = 'txBox' | 'qsoField' | 'textEntry' | 'other';

export type KeyRoute =
  | { action: 'none' }
  | { action: 'append'; text: string }
  | { action: 'backspace' }
  | { action: 'abort' }
  | { action: 'ptt' }
  | { action: 'dxCall' }
  | { action: 'macro'; key: number }
  | { action: 'txStep'; hz: number }
  | { action: 'enter' }
  | { action: 'recall'; step: number }
  | { action: 'zoom'; step: number };

export interface KeyIn {
  key: string;
  shift: boolean;
  ctrl: boolean;
  alt: boolean;
  meta: boolean;
}

/** What a key does in the JTTY window (a browser key: KeyboardEvent.key). */
export function routeKey(k: KeyIn, focus: KeyFocus, enterSends: boolean): KeyRoute {
  const none = !k.shift && !k.ctrl && !k.alt && !k.meta;
  const onlyShift = k.shift && !k.ctrl && !k.alt && !k.meta;
  const onlyCtrl = k.ctrl && !k.shift && !k.alt && !k.meta;
  if (k.key === 'Escape' && none) return { action: 'abort' };
  if (k.key === 'F9' && none) return { action: 'ptt' };
  if (k.key === 'F10' && none) return { action: 'dxCall' };
  const f = /^F([1-8])$/.exec(k.key);
  if (f && none) return { action: 'macro', key: Number(f[1]) };
  if (f && onlyShift) return { action: 'macro', key: Number(f[1]) + 8 };
  if ((k.key === 'F11' || k.key === 'F12') && onlyShift) return { action: 'txStep', hz: k.key === 'F11' ? -TX_STEP_HZ : TX_STEP_HZ };
  const zoomIn = (k.key === '=' || k.key === '+') && k.ctrl && !k.alt && !k.meta;
  if (zoomIn || ((k.key === '-' || k.key === '0') && onlyCtrl)) return { action: 'zoom', step: zoomIn ? 1 : k.key === '-' ? -1 : 0 };
  if (k.key === 'Enter' && none && enterSends && focus !== 'textEntry') return { action: 'enter' };
  if ((k.key === 'ArrowUp' || k.key === 'ArrowDown') && onlyCtrl && (focus === 'txBox' || focus === 'other')) return { action: 'recall', step: k.key === 'ArrowUp' ? -1 : 1 };
  if (focus !== 'other') return { action: 'none' };
  if (k.key === 'Backspace' && none) return { action: 'backspace' };
  // (typing: a printable character, Ctrl and Alt both or neither (AltGr), no Meta)
  if (k.key.length === 1 && k.key >= ' ' && !k.meta && k.ctrl === k.alt) return { action: 'append', text: k.key };
  return { action: 'none' };
}

// ---------------------------------------------------------------------------------------------------------------
// Logging

/** %L's exchanges for the log: "599 " in front unless it's there, or Field Day (whose exchange has no report). */
export function loggedExchange(text: string, profile: Profile): string {
  const x = simplified(text).toUpperCase();
  if (profile === 'fd' || !x || x.startsWith('599 ')) return x;
  return `599 ${x}`;
}

/** The Tx history (Ctrl+↑/↓, JttyTransmitHistory.hpp): the last 20 overs; stepping down past the newest gives back
 * the draft that was there before recalling began. */
export class TxHistory {
  static readonly CAPACITY = 20;
  readonly overs: string[] = [];
  private index = -1;
  private draft = '';
  add(over: string): void {
    const t = simplified(over);
    if (!t) return;
    if (!this.overs.length || this.overs[this.overs.length - 1] !== t) this.overs.push(t);
    while (this.overs.length > TxHistory.CAPACITY) this.overs.shift();
    this.endRecall();
  }
  /** -1 older, +1 newer: the text to put in place of the unsent part, or null (nothing further that way). */
  recall(step: number, draft: string): string | null {
    if (!this.overs.length) return null;
    const newest = this.overs.length;
    const from = this.index < 0 ? newest : this.index;
    const to = Math.max(0, Math.min(newest, from + (step < 0 ? -1 : 1)));
    if (to === from) return null;
    if (this.index < 0) this.draft = draft;
    this.index = to === newest ? -1 : to;
    return this.index < 0 ? this.draft : this.overs[this.index]!;
  }
  /** Any edit other than a recall ends it. */
  endRecall(): void {
    this.index = -1;
  }
}
