// CW message memories: text with macros, sent by a button or F1–F8 (or Alt+1–8).
//   {MYCALL}  the station's call          {CALL}  the other station's (the call box)
//   {RST}     the report (599 by default) {NR}    the serial number, three digits at least
//   {INC}     the serial goes up by one once the message is sent (sends nothing)
// Cut numbers (an option): 0 sent as T and 9 as N in the report and serial (599 → 5NN, 001 → TT1).
// Prosigns as for typed text: <AR>, <SK>, <BT>, <BK>.
// RTTY's messages (RTTY_BOOK) are the same, kept apart, with {NL} a new line (CR LF on the air) and no prosigns.

export interface Memory {
  label: string;
  text: string;
}

export interface CwMemories {
  list: Memory[];
  /** The next serial number. */
  nr: number;
  rst: string;
  cut: boolean;
}

export const SLOTS = 8;

export const DEFAULT_MEMORIES: Memory[] = [
  { label: 'CQ', text: 'CQ CQ CQ DE {MYCALL} {MYCALL} {MYCALL} K' },
  { label: 'Call', text: '{CALL} DE {MYCALL} K' },
  { label: 'Report', text: '{CALL} DE {MYCALL} UR RST {RST} {RST} <BK>' },
  { label: 'Exch', text: '{CALL} {RST} {NR} {INC}' },
  { label: 'TU', text: 'TU {MYCALL}' },
  { label: 'AGN', text: 'AGN?' },
  { label: '73', text: '73 <SK>' },
  { label: 'My call', text: '{MYCALL}' },
];

export const RTTY_MEMORIES: Memory[] = [
  { label: 'CQ', text: 'CQ CQ CQ DE {MYCALL} {MYCALL} {MYCALL}{NL}CQ CQ CQ DE {MYCALL} {MYCALL} {MYCALL} PSE K{NL}' },
  { label: 'Answer', text: '{CALL} {CALL} DE {MYCALL} {MYCALL} {MYCALL} K{NL}' },
  { label: 'Report', text: '{CALL} DE {MYCALL} TNX FER CALL UR RST {RST} {RST}{NL}NAME ? QTH ?{NL}{CALL} DE {MYCALL} K{NL}' },
  { label: 'Exch', text: '{CALL} {RST} {NR} {NR} {INC}{NL}' },
  { label: 'TU', text: 'TU {MYCALL}{NL}' },
  { label: 'AGN', text: 'AGN AGN{NL}' },
  { label: '73', text: '{CALL} TNX QSO 73 GL{NL}{CALL} DE {MYCALL} SK{NL}' },
  { label: 'My call', text: '{MYCALL} {MYCALL}' },
];

/** A set of memories: where they're kept and what they start as. */
export interface Book {
  key: string;
  defaults: Memory[];
  /** {NL} is a new line (RTTY). */
  lines: boolean;
}
export const CW_BOOK: Book = { key: 'hl2trx.cwMemories', defaults: DEFAULT_MEMORIES, lines: false };
export const RTTY_BOOK: Book = { key: 'hl2trx.rttyMemories', defaults: RTTY_MEMORIES, lines: true };

export function empty(book: Book = CW_BOOK): CwMemories {
  return { list: book.defaults.map((m) => ({ ...m })), nr: 1, rst: '599', cut: false };
}

export interface Expanded {
  text: string;
  /** The serial number goes up once this is sent. */
  inc: boolean;
  /** Macros with nothing to put in (an empty call box, no station call), or unknown. */
  missing: string[];
}

function cut(s: string): string {
  return s.replace(/0/g, 'T').replace(/9/g, 'N');
}

export function expand(text: string, ctx: { myCall: string; call: string; rst: string; nr: number; cut: boolean; lines?: boolean }): Expanded {
  const missing: string[] = [];
  let inc = false;
  const out = text.replace(/\{([A-Za-z]+)\}/g, (_, name: string) => {
    const n = name.toUpperCase();
    const need = (v: string) => {
      if (!v) missing.push(n);
      return v;
    };
    switch (n) {
      case 'MYCALL':
        return need(ctx.myCall);
      case 'CALL':
        return need(ctx.call);
      case 'RST':
        return need(ctx.cut ? cut(ctx.rst) : ctx.rst);
      case 'NR': {
        const s = String(Math.max(0, Math.floor(ctx.nr))).padStart(3, '0');
        return ctx.cut ? cut(s) : s;
      }
      case 'INC':
        inc = true;
        return '';
      case 'NL':
        if (ctx.lines) return '\n';
        missing.push(n);
        return '';
      default:
        missing.push(n);
        return '';
    }
  });
  if (ctx.lines) {
    // (lines kept: spaces within each tidied; a message ending in {NL} ends its line)
    const t = out
      .split('\n')
      .map((l) => l.replace(/\s+/g, ' ').trim())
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

export function clamp(j: unknown, book: Book = CW_BOOK): CwMemories {
  const d = empty(book);
  const o = (j ?? {}) as Partial<CwMemories>;
  const list = Array.from({ length: SLOTS }, (_, i) => {
    const m = Array.isArray(o.list) ? (o.list[i] as Partial<Memory> | undefined) : undefined;
    return {
      label: typeof m?.label === 'string' ? m.label.slice(0, 12) : d.list[i]!.label,
      text: typeof m?.text === 'string' ? m.text.slice(0, book.lines ? 400 : 200) : d.list[i]!.text,
    };
  });
  const nr = Number(o.nr);
  return {
    list,
    nr: Number.isFinite(nr) ? Math.min(99999, Math.max(1, Math.floor(nr))) : d.nr,
    // (may be empty while being typed: a message needing it then says so)
    rst: typeof o.rst === 'string' ? cleanRst(o.rst) : d.rst,
    cut: typeof o.cut === 'boolean' ? o.cut : d.cut,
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
}

/** The memory a key press asks for: F1–F8, or Alt+1–8; -1 none. */
export function slotForKey(e: { key: string; code: string; altKey: boolean; ctrlKey: boolean; metaKey: boolean }): number {
  if (e.ctrlKey || e.metaKey) return -1;
  const f = /^F([1-8])$/.exec(e.key);
  if (f && !e.altKey) return Number(f[1]) - 1;
  const d = /^Digit([1-8])$/.exec(e.code);
  if (d && e.altKey) return Number(d[1]) - 1;
  return -1;
}
