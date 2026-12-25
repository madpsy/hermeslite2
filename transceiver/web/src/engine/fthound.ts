// FT8 Hound: working a DXpedition's Fox, as WSJT-X 3.3.0 does it (HoundTransmissionPolicy, planHoundReply). The Fox sends
// in the even periods between 300 and 900 Hz, several signals at a time, and may end one QSO and start the next in one
// message: "K1ABC RR73; W9XYZ <KH1/KH7Z> -08". A hound calls it (Tx1) above 1000 Hz; on its report it answers with R and
// a report (Tx3) on the Fox's own frequency, and again 300 Hz from it until the Fox's RR73, which ends the QSO.
//
// A SuperFox (decoders/sfox.ts), the same mode's other protocol, says the same things in one wide signal, and is worked the
// same but for one thing: there's no frequency of its own to answer on, so my Tx frequency stays where it's set.

/** Enable Tx goes off this long after it was last set, while still calling. */
export const CALL_LIMIT_MS = 300_000;
/** Calls to an ordinary Fox go from here up, Hz: what's below is the Fox's, and its hounds' answers. */
export const CALLS_FROM_HZ = 1000;
/** The highest frequency decoded, unless the whole passband is asked for. */
export const FOX_TOP_HZ = 1000;

export interface State {
  /** My answer to the Fox's report: none yet, to be sent, or sent (another is a repeat). */
  reply: 'none' | 'pending' | 'sent';
  /** The frequency the Fox's report came on. */
  foxHz: number;
  /** It's a SuperFox: the Tx frequency is left alone. Undefined: not known yet (nothing of its answered or chosen). */
  superFox?: boolean;
}
export const NEW: State = { reply: 'none', foxHz: 0 };

/** Somewhere to call from: 1000 to 2998 Hz. */
export const callingHz = (): number => 1000 + Math.floor(Math.random() * 1999);

/** An over starting (`edge`), or its message made again while it's asked for or on the air (an over is asked for before
 *  the Fox's period is decoded, so its report comes in then: the answer has gone, and the next is a repeat). `hz`: the Tx
 *  frequency to go to, 'random' for somewhere to call from, null to stay. */
export function txStart(s: State, o: { edge: boolean; auto: boolean; ntx: number; txHz: number }): { hz: number | 'random' | null; next: State } {
  const next: State = s.reply === 'pending' && (o.edge || o.ntx === 3) ? { ...s, reply: 'sent' } : s;
  if (!o.edge || s.superFox) return { hz: null, next };
  if (s.reply === 'sent' && o.ntx === 3) return { hz: s.foxHz <= 600 ? s.foxHz + 300 : s.foxHz - 300, next };
  return { hz: o.auto && o.txHz < 999 && o.ntx !== 3 ? 'random' : null, next };
}

export interface Reaction {
  /** The Fox has my report: the QSO is complete. */
  done: boolean;
  /** Its report to me, or null. */
  report: string | null;
  /** Something else to me from it (a program that isn't quite a Fox). */
  other: boolean;
}

const CALL = /^(?:<[A-Z0-9/]{3,}>|[A-Z0-9/]{3,})$/;
const HASHED = '<...>';
const signedReport = (w: string | undefined): boolean => {
  if (!w || !/^[+-]\d{2}$/.test(w)) return false;
  const n = Number(w);
  return n >= -50 && n <= 49;
};

/** What a message means to a hound calling `fox`; null: nothing. `hasTx3`: there's an answer to send. */
export function react(message: string, me: { myCall: string; fox: string; hasTx3: boolean }, base: (call: string) => string): Reaction | null {
  const w = message.trim().toUpperCase().split(/\s+/);
  const bare = (c: string) => c.replace(/[<>]/g, '');
  const same = (c: string | undefined, d: string) => !!c && !!d && CALL.test(c) && base(bare(c)) === base(d);
  const dual = w[1] === 'RR73;';
  const [to, from] = dual ? [w[2], w[3]] : [w[0], w[1]];
  const rest = w.slice(dual ? 4 : 2);
  if (!same(from, me.fox)) return null;
  if (dual && (!(to === HASHED || CALL.test(to!)) || rest.length !== 1 || !signedReport(rest[0]))) return null;
  const toMe = same(to, me.myCall) && me.hasTx3;
  const done = (dual && same(w[0], me.myCall)) || (!dual && toMe && rest.length === 1 && rest[0] === 'RR73');
  const report = toMe && rest.length === 1 && signedReport(rest[0]) ? rest[0]! : null;
  const other = toMe && !dual && !done && report === null && !/^(73$|RR73$|R?[+-])/.test(rest[0] ?? '');
  return done || report !== null || other ? { done, report, other } : null;
}
