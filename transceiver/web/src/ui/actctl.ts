// The activation as the page runs it (engine/activation.ts has the rules): the logbook's QSOs at its references read
// again as they change, starting and stopping, the ADIF files, and a spot of this station sent to POTA.

import { create } from 'zustand';
import * as Act from '../engine/activation';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as N from '../engine/notify';
import { loadStation } from '../engine/station';
import { notify, useStore } from '../store';
import * as xvtrctl from './xvtrctl';

export interface ActState {
  a: Act.Activation;
  /** The logbook's QSOs at any of its references, or null: not read yet. */
  rows: LF.Fields[] | null;
  err: string;
}
export const useAct = create<ActState>(() => ({ a: Act.current(), rows: null, err: '' }));

let asked = 0;
/** The QSOs read again (the last asked for wins). */
export async function refresh(): Promise<void> {
  const n = ++asked;
  const a = Act.current();
  const book = LB.activeBook();
  if (!a.startedMs || !book) {
    Act.setParks(new Map());
    return useAct.setState({ rows: null, err: '' });
  }
  try {
    const got = new Map<number, LF.Fields>();
    for (const m of Act.mine(a)) for (const q of await LB.qsos(book.id, m.ref, 5000)) got.set(q.id, q.fields);
    if (n !== asked) return;
    Act.setParks(new Map([...got].map(([id, f]) => [id, f.POTA_REF ?? ''])));
    useAct.setState({ rows: [...got.values()], err: '' });
    // (the marks and dupes go by them)
    LB.useLog.setState({});
  } catch (e) {
    if (n === asked) useAct.setState({ err: (e as Error).message });
  }
}

/** Follow the logbook while the page runs. */
export function run(): () => void {
  let book = LB.activeBook()?.id;
  const offs = [
    Act.onActivation(() => {
      useAct.setState({ a: Act.current() });
      LB.useLog.setState({});
      void refresh();
    }),
    LB.onChange(() => Act.current().startedMs > 0 && void refresh()),
    LB.useLog.subscribe((s) => {
      const b = LB.activeBook(s)?.id;
      if (b === book) return;
      book = b;
      void refresh();
    }),
  ];
  useAct.setState({ a: Act.current() });
  void refresh();
  return () => offs.forEach((f) => f());
}

/** Start with the references typed (or change them): why not, or null. */
export function start(text: string): string | null {
  const r = Act.parseRefs(text);
  if ('error' in r) return r.error;
  if (!LB.activeBook()) return 'No logbook to log into: open one first (Logbooks…)';
  Act.save(Act.begin(Act.current(), r.refs, Date.now()));
  return null;
}

/** Still at it on another UTC day: today's activation begun. */
export function goOn(): void {
  Act.save(Act.begin(Act.current(), Act.current(), Date.now()));
}

export function stop(): void {
  const a = Act.current();
  if (!a.on) return;
  Act.save({ ...a, on: false });
  N.done('activation', `Activation of ${Act.refsText(a)} stopped`, 'QSOs logged from now on don’t carry your reference. Its ADIF is under Activate… in the Log window.', [{ label: 'Go on with it', run: 'activation.resume' }]);
}
N.registerAction('activation.resume', () => {
  const a = Act.current();
  if (a.startedMs) Act.save({ ...a, on: true });
});

export function tallies(s: ActState, now: number): Act.Tally[] {
  return Act.mine(s.a).map((m) => Act.tally(s.rows ?? [], m, now));
}

/** Its files: one for each reference and day it has QSOs on (as the programmes take them). */
export function files(s: ActState, book: number): { ref: string; day: string; count: number; url: string }[] {
  const from = LF.adifTime(s.a.startedMs).date;
  return Act.mine(s.a).flatMap((m) => {
    const days = new Map<string, number>();
    for (const f of s.rows ?? []) if ((f.QSO_DATE ?? '') >= from && Act.at(f, m)) days.set(f.QSO_DATE!, (days.get(f.QSO_DATE!) ?? 0) + 1);
    return [...days].sort().map(([day, count]) => ({ ref: m.ref, day, count, url: `/api/log/activation?${new URLSearchParams({ book: String(book), prog: m.prog, ref: m.ref, day })}` }));
  });
}

/** This station as POTA would show it: where the transmitter is, on the air. */
export function mySpot(comments: string): { spot: Act.SelfSpot } | { error: string } {
  if (useStore.getState().access !== 'full') return { error: 'Sign in to spot yourself' };
  const t = LB.tuned();
  if (!t.hz) return { error: 'No radio in use: a spot gives the frequency you’re on. Take a radio, then spot yourself' };
  return Act.selfSpot(Act.current(), loadStation().call, xvtrctl.shown(t.hz), t.mode, comments);
}

export const SPOT_ME = '/api/spots/me';
let sending = false;
/** One spot sent to POTA (by the server), only ever from a click on it as it was shown: why not, or null. Never twice
 * at once. */
export async function sendSpot(s: Act.SelfSpot): Promise<string | null> {
  if (sending) return 'Being sent already';
  sending = true;
  try {
    const r = await fetch(SPOT_ME, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(s) });
    if (!r.ok) return (await r.text()) || `The server didn’t take it (${r.status})`;
    notify(`Spotted on POTA: ${s.activator} at ${s.reference}, ${s.frequency} kHz ${s.mode}`);
    return null;
  } catch {
    return 'No answer from the server: it may have been posted, so look at pota.app before sending it again';
  } finally {
    sending = false;
  }
}
