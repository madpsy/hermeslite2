// Receivers on another of the station's HL2s, the page's side. A session takes one radio (radio A); a receiver can
// also be on another HL2 the station knows (radio B), beside it: the server holds B receive only (it never transmits
// on it) while receivers use it, and lets it go with A. Such a receiver runs on B as one on A runs on A, so every
// control works (diversity too: B with its own partner) and its pane draws B's full band and zoom. Here: the radios
// to choose for a new one, where it starts, what its badge says, and what's kept of it for when A is taken again.

import { fromBinary, toBinary } from '@bufbuild/protobuf';
import { Availability, Mode, RadioRxState_Phase as Phase, ReceiverParamsSchema, type RadioInfo, type RadioRxState, type ReceiverParams } from '../wire/gen/control_pb';
import { macKey } from './kept';

/** An HL2 tunes to half its ADC's clock (76.8 MHz): 0–38.4 MHz. */
export const MAX_HZ = 38.4e6;

export type RadioLike = Pick<RadioInfo, 'radioId' | 'name' | 'mac' | 'address' | 'availability' | 'capabilities' | 'receiveOnly' | 'removed' | 'engineReason'> &
  Partial<Pick<RadioInfo, 'holder' | 'diversityWith'>>;

/** A radio to start a receiver on, as the choice lists it. */
export interface Choice {
  radioId: number;
  name: string;
  address: string;
  /** Its availability in words ("available", "in use by …", "offline", …). */
  state: string;
  /** Marks beside it: "receive only", "diversity partner". */
  marks: string[];
  /** It may be chosen (the server may still refuse, and says why in the badge). */
  ok: boolean;
}

/** A radio's name, or its MAC's end when it has none. */
export const nameOf = (r: Pick<RadioInfo, 'name' | 'mac'>): string => r.name || `HL2 ${macKey(r.mac).slice(9)}`;

/** The session radio's diversity partner (held beside it already: the server shares the hold). */
export const isPartner = (r: Pick<RadioLike, 'diversityWith'>, bound: number | null): boolean => bound !== null && !!r.diversityWith && r.diversityWith === bound;

/** Never transmits: marked receive only, or its gateware/settings don't transmit. */
const rxOnly = (r: RadioLike) => r.receiveOnly || (r.capabilities & 1) === 0;

/** What the radio is doing, in words, and whether a receiver may be started on it. */
export function stateOf(r: RadioLike, bound: number | null): { text: string; ok: boolean } {
  if (isPartner(r, bound)) return { text: 'held beside your radio', ok: true };
  switch (r.availability) {
    case Availability.AVAILABLE:
      return { text: 'available', ok: true };
    case Availability.IN_USE:
      if (r.engineReason === 'starting') return { text: 'starting…', ok: false };
      // (the user's own: another session of theirs may share it, receive only; the server decides)
      return r.holder?.you ? { text: 'in use by you', ok: true } : { text: `in use by ${r.holder?.user || 'another user'}`, ok: false };
    case Availability.BUSY_ELSEWHERE:
      return { text: 'streaming to another program', ok: false };
    case Availability.OFFLINE:
      return { text: 'offline', ok: false };
    case Availability.UNSUITABLE:
      return { text: r.engineReason || 'unsuitable', ok: false };
    default:
      return { text: 'not heard yet', ok: false };
  }
}

/** The radios to choose from: every one the station knows but the session's own (and those removed). */
export function choices(radios: RadioLike[], bound: number | null): Choice[] {
  return radios
    .filter((r) => !r.removed && r.radioId !== bound)
    .map((r) => {
      const s = stateOf(r, bound);
      const marks = [rxOnly(r) ? 'receive only' : '', isPartner(r, bound) ? 'diversity partner' : ''].filter(Boolean);
      return { radioId: r.radioId, name: nameOf(r), address: r.address, state: s.text, marks, ok: s.ok };
    });
}

/** Why none can be chosen ("" when some can be): no radio taken, or no other radio known. */
export function noneNote(radios: RadioLike[], bound: number | null): string {
  if (bound === null) return 'Take a radio first: a receiver on another HL2 runs beside your radio.';
  return choices(radios, bound).length ? '' : 'No other HL2 known: scan for radios, or add one by its address in the radio list.';
}

/** Where a new receiver on B starts: the selected receiver's tuning when an HL2 reaches it (the same signal on B's
 * antenna), else 20 m FT8's dial. */
export function startAt(sel: { hz: number; mode: Mode } | null): { hz: number; mode: Mode; same: boolean } {
  if (sel && sel.hz > 0 && sel.hz <= MAX_HZ) return { hz: sel.hz, mode: sel.mode, same: true };
  return { hz: 14.074e6, mode: Mode.USB, same: false };
}

/** Which radio a receiver is on (receivers on one radio share its spectrum). */
export const radioKey = (st: Pick<RadioRxState, 'radioId'>): string => `r${st.radioId}`;

/** The receiver's state in a few words, for its badge. */
export function phaseText(st: Pick<RadioRxState, 'phase' | 'message'>): string {
  switch (st.phase) {
    case Phase.LIVE:
      return 'live';
    case Phase.ENDED:
      return st.message ? `ended: ${st.message}` : 'ended';
    default:
      return 'starting…';
  }
}

/** The badge's colour: live, waiting, or stopped. */
export function phaseClass(st: Pick<RadioRxState, 'phase'>): 'ok' | 'wait' | 'bad' {
  return st.phase === Phase.LIVE ? 'ok' : st.phase === Phase.ENDED ? 'bad' : 'wait';
}

const beside = (st: Pick<RadioRxState, 'beside'>) => st.beside || 'your radio';

/** The details' lines: where it is beside, its clock, the diversity warning, muted while transmitting. */
export function details(st: RadioRxState): { text: string; warn?: boolean }[] {
  const b = beside(st);
  return [
    { text: `Beside ${b}` },
    ...(st.onClock ? [{ text: `On ${b}’s clock (tuned with its frequency calibration)` }] : []),
    ...(st.diversityPartner ? [{ text: `Also ${b}’s diversity partner: its receive filters follow ${b}’s; on another band this receiver hears through them`, warn: true }] : []),
    ...(st.nearbyTxMuted ? [{ text: `Muted while ${b} transmits` }] : []),
  ];
}

/** The badge's tooltip. */
export function badgeTitle(st: RadioRxState): string {
  return [`HL2: ${st.name}`, phaseText(st), ...details(st).map((l) => l.text), 'Held receive only: it never transmits', 'Click for its details'].join('\n');
}

/** What's kept of a receiver on another HL2 (to come back when the session's radio is taken again): the radio it was
 * beside and the radio it was on (by MAC: ids are the server's), its name then, and every setting. */
export interface Kept {
  /** The session radio's MAC. */
  beside: string;
  /** Radio B's MAC. */
  mac: string;
  name: string;
  /** Its parameters (protobuf, base64). */
  params: string;
}

const b64 = (b: Uint8Array) => btoa(String.fromCharCode(...b));
const unb64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

export function keptOf(besideMac: string, mac: string, name: string, params: ReceiverParams): Kept {
  return { beside: besideMac, mac, name, params: b64(toBinary(ReceiverParamsSchema, params)) };
}

/** A kept receiver's parameters, if they still make sense (a frequency an HL2 tunes). */
export function paramsOf(k: Kept): ReceiverParams | null {
  try {
    const p = fromBinary(ReceiverParamsSchema, unb64(k.params));
    const hz = Number(p.freqMhz ?? 0n) / 1000;
    return hz > 0 && hz <= MAX_HZ && p.mode !== undefined ? p : null;
  } catch {
    return null;
  }
}

const MAC = /^[0-9a-f]{2}(:[0-9a-f]{2}){5}$/;

export function cleanKept(v: unknown): Kept[] | undefined {
  if (!Array.isArray(v)) return undefined;
  const out: Kept[] = [];
  for (const x of v.slice(0, 32) as Partial<Kept>[]) {
    if (!x || typeof x !== 'object' || typeof x.params !== 'string' || !x.params) continue;
    if (typeof x.beside !== 'string' || !MAC.test(x.beside) || typeof x.mac !== 'string' || !MAC.test(x.mac)) continue;
    out.push({ beside: x.beside, mac: x.mac, name: typeof x.name === 'string' ? x.name.slice(0, 60) : '', params: x.params });
  }
  return out;
}

/** What a dropped one is called in the notice: its name then, else its MAC. */
export const keptName = (k: Kept): string => k.name || k.mac;

/** The kept list with the session radio's entries replaced by `now` (the others' kept as they are). */
export function replaceFor(kept: Kept[], besideMac: string, now: Kept[]): Kept[] {
  return [...kept.filter((k) => k.beside !== besideMac), ...now];
}

/** The kept receivers to bring back beside the radio just taken: those whose radio is still known (by its id now),
 * and those whose radio isn't (to be dropped). */
export function toRestore(kept: Kept[], besideMac: string, radios: Pick<RadioInfo, 'radioId' | 'mac' | 'removed'>[]): { back: { k: Kept; radioId: number; params: ReceiverParams }[]; gone: Kept[] } {
  const back: { k: Kept; radioId: number; params: ReceiverParams }[] = [];
  const gone: Kept[] = [];
  for (const k of kept) {
    if (k.beside !== besideMac) continue;
    const r = radios.find((x) => !x.removed && macKey(x.mac) === k.mac);
    const params = paramsOf(k);
    if (!r) gone.push(k);
    else if (params) back.push({ k, radioId: r.radioId, params });
  }
  return { back, gone };
}
