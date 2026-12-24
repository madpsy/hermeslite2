// This page's side of the session's WSJT-X UDP messages (report/wsjtx.rs on the server): each FT8, FT4 and FST4 decoder's
// QSO told to the server as it changes (its Status message), and what a program listening asks done here: a decode
// answered, transmitting stopped, the free text set, the decodes cleared, callsigns marked, another locator. The
// server has checked who asks; it says whether requests may transmit. It asks one page to answer or send, every page
// to stop.

import * as ftqso from './ftqso';
import * as marks from './ftmarks';
import * as station from './station';
import * as host from './decoders/host';
import { fst4Period, isFst4, MODE_NAME, type FtMode } from './decoders/spec';
import { newId } from './decoders/ft';
import type { Mod, SpecOp } from './ftseq';
import * as ticker from './ticker';
import type { DigiRequest, DigiState } from '../wire/gen/control_pb';

/** A decoder's QSO, as it goes to the server. */
export type State = Omit<DigiState, '$typeName' | '$unknown'>;

/** WSJT-X's numbers for the special operating activities. */
const ACTIVITY: Record<SpecOp, number> = { NONE: 0, NA_VHF: 1, EU_VHF: 2, FIELD_DAY: 3, RTTY: 4, WW_DIGI: 5, HOUND: 7, ARRL_DIGI: 8 };

/** How often a change is looked for, ms. */
const EVERY_MS = 100;

export interface Env {
  /** To the server; false: not connected (sent when it is). */
  send(m: { case: 'digiState'; value: State } | { case: 'digiCleared'; value: { receiverId: number } }): boolean;
  /** A receiver's QSO driver, made if its FT decoder has none yet. */
  driver(rx: number): ftqso.FtQso | null;
  dialHz(rx: number): number;
  /** The station the decoder goes out as. */
  me(): { call: string; locator: string };
  /** Said to the operator where no decoder's window will. */
  say(text: string): void;
  /** Everything else this page transmits by itself (WSPR) stopped. */
  haltOthers(now: boolean): void;
}

let env: Env | null = null;
let stop: (() => void) | null = null;
const sent = new Map<number, string>();
/** The operator's last key or click in any of the page's windows. */
let touched = 0;

export function attach(e: Env): () => void {
  env = e;
  sent.clear();
  stop?.();
  stop = ticker.every(EVERY_MS, publish);
  return () => {
    stop?.();
    stop = null;
    env = null;
  };
}

/** The operator did something on this page: it's the one asked, where several are on the session. */
export function operated(): void {
  touched = Date.now();
}

/** A new connection: everything told again. */
export function connected(): void {
  sent.clear();
}

export function stateOf(rx: number, inst: host.FtLike, e: Env): State {
  const q = ftqso.existing(rx);
  const s = q?.seq;
  const me = e.me();
  const mode: FtMode = inst.mode;
  return {
    receiverId: rx,
    mode: MODE_NAME[mode],
    periodS: isFst4(mode) ? fst4Period(mode) : 0,
    dialHz: e.dialHz(rx),
    dxCall: s?.dxCall ?? '',
    dxGrid: s?.dxGrid ?? '',
    report: s ? String(s.rpt) : '',
    txOn: s?.auto ?? false,
    transmitting: q?.cur?.state === 'on',
    decoding: inst.get().decoding !== null,
    rxHz: Math.round(s?.rxFreq ?? 0),
    txHz: Math.round(s?.txFreq ?? 0),
    myCall: me.call,
    myGrid: me.locator,
    watchdog: q?.dogged ?? false,
    activity: s ? ACTIVITY[s.s.specOp] : 0,
    txMessage: q?.cur?.sent || s?.currentMessage || '',
    touchedMs: touched,
    gone: false,
  };
}

const GONE: Omit<State, 'receiverId'> = {
  mode: '', periodS: 0, dialHz: 0, dxCall: '', dxGrid: '', report: '', txOn: false, transmitting: false, decoding: false, rxHz: 0, txHz: 0,
  myCall: '', myGrid: '', watchdog: false, activity: 0, txMessage: '', touchedMs: 0, gone: true,
}; // prettier-ignore

function publish(): void {
  if (!env) return;
  const on = new Set<number>();
  // (the decoder the operator turned to last, told last: the one that speaks for the page)
  const prio = (rx: number) => ftqso.existing(rx)?.prio ?? 0;
  for (const [rx, inst] of host.ftInstances().sort((a, b) => prio(a[0]) - prio(b[0]))) {
    on.add(rx);
    const value = stateOf(rx, inst, env);
    const k = JSON.stringify(value);
    if (sent.get(rx) !== k && env.send({ case: 'digiState', value })) sent.set(rx, k);
  }
  for (const rx of sent.keys()) if (!on.has(rx) && env.send({ case: 'digiState', value: { ...GONE, receiverId: rx } })) sent.delete(rx);
}

/** The operator clears a decoder's decodes: the program's are too. */
export function clear(rx: number, inst: host.FtLike | undefined): void {
  if (!inst) return;
  inst.clear();
  ftqso.existing(rx)?.fox?.clear();
  env?.send({ case: 'digiCleared', value: { receiverId: rx } });
}

function modsOf(bits: number): Mod[] {
  return [...(bits & 2 ? ['shift' as const] : []), ...(bits & 4 ? ['ctrl' as const] : []), ...(bits & 8 ? ['alt' as const] : [])];
}

/** What the program asks, done. */
export function request(r: Pick<DigiRequest, 'what' | 'mayTransmit'>): void {
  const e = env;
  if (!e) return;
  const w = r.what;
  switch (w.case) {
    case 'reply': {
      const { receiverId: rx, heard: h, periodMs, dialHz } = w.value;
      const inst = host.ftInstances().find(([id]) => id === rx)?.[1];
      const q = inst && MODE_NAME[inst.mode] === w.value.mode ? e.driver(rx) : null;
      if (!q || !h) return e.say('Another program asked to answer a station, but its decoder has stopped');
      // (retuned since: the station isn't on this dial)
      if (Math.round(dialHz) !== Math.round(e.dialHz(rx))) return e.say(`Another program asked to answer ${h.message}, heard before the last tuning: not done`);
      const d = { id: newId(), periodMs: Number(periodMs), mode: q.mode, snr: h.snr, dt: h.dt, freq: h.freq, dialHz, message: h.message, lowConfidence: h.lowConfidence, ap: h.ap };
      void q.remoteReply(d, modsOf(w.value.modifiers), r.mayTransmit);
      break;
    }
    case 'halt': {
      const now = !w.value.autoOnly;
      for (const [, q] of ftqso.all()) q.remoteHalt(now);
      e.haltOthers(now);
      break;
    }
    case 'freeText': {
      const all = host.ftInstances().flatMap(([rx]) => e.driver(rx) ?? []);
      const q = all.sort((a, b) => Number(b.seq.auto) - Number(a.seq.auto) || b.prio - a.prio)[0];
      q?.remoteText(w.value.text, w.value.send, r.mayTransmit);
      break;
    }
    case 'clear':
      if (w.value !== 1) for (const [rx, inst] of host.ftInstances()) (inst.clear(), ftqso.existing(rx)?.fox?.clear());
      if (w.value !== 0) for (const [, q] of ftqso.all()) q.clearRx();
      break;
    case 'highlights': {
      const last = Math.max(0, ...host.ftInstances().map(([, i]) => i.get().last?.periodMs ?? 0));
      marks.put(w.value.calls, w.value.reset, last);
      break;
    }
    case 'locator':
      station.move(w.value);
      break;
  }
}
