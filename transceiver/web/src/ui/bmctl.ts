// The bookmarks in the page: the server's list (read when it says it has changed, as the logbooks are), changes to it
// (each sent as what changed, so two pages at one bookmark don't undo each other), and recalling one: the receiver
// tuned with what the bookmark holds and nothing else. Never keys the transmitter, nor moves it while it's keyed.

import { create } from 'zustand';
import { notify, useStore } from '../store';
import * as B from '../engine/bookmarks';
import * as C from '../engine/rxcaps';
import * as N from '../engine/notify';
import * as P from '../engine/prefs';
import * as SP from '../engine/spots';
import * as T from '../engine/tuning';
import * as V from '../engine/vfos';
import * as X from '../engine/xvtr';
import * as DS from '../engine/decoders/spec';
import * as usb from '../engine/usbsdr';
import { kindOf } from '../engine/panes';
import { Mode, type ReceiverParams, type ReceiverState } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import * as notch from './notchctl';
import { codecSub, defaultMode, defaultWidth, DEFAULT_WIDTH, passbandFor } from './Receiver';
import * as tune from './tunectl';
import * as vfoctl from './vfoctl';
import * as xvtrctl from './xvtrctl';

/** The editor's: a new one (id null), or one there (as it was when the editor opened). */
export interface Editing {
  id: number | null;
  was: B.Draft;
  /** The window it's asked for in (a pane's own). */
  doc?: Document;
}

interface Bm {
  list: B.Bookmark[];
  /** The server's version of the list here (0: not read yet). */
  version: number;
  /** Why the list couldn't be read ('': it could). */
  denied: string;
  /** The markers: shown at all, and the groups left out ('': those in none). This session's. */
  show: boolean;
  hidden: string[];
  managing: boolean;
  editing: Editing | null;
  /** The one last tuned to: next and previous go on from it. */
  last: number | null;
}

export const useBm = create<Bm>(() => ({ list: [], version: 0, denied: '', show: P.get('bmShow'), hidden: P.get('bmHidden'), managing: false, editing: null, last: null }));

export function setShow(show: boolean): void {
  P.put('bmShow', show);
  useBm.setState({ show });
}

export function hideGroup(name: string, hide: boolean): void {
  const hidden = useBm.getState().hidden.filter((g) => g !== name);
  if (hide) hidden.push(name);
  P.put('bmHidden', hidden);
  useBm.setState({ hidden });
}

// ---- the server's list

async function api<T>(path: string, method: string, body?: unknown): Promise<T> {
  let r: Response;
  try {
    r = await fetch(`/api/bookmarks${path}`, { cache: 'no-store', method, ...(body === undefined ? {} : { headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }) });
  } catch {
    throw new Error('the server didn’t answer');
  }
  const j = (await r.json().catch(() => ({}))) as T & { error?: string };
  if (!r.ok) throw Object.assign(new Error(j.error ?? `the server said ${r.status}`), { gone: r.status === 404 && !!j.error });
  return j;
}

let refreshing: Promise<void> | null = null;
let again = false;
/** The list read again (once at a time; asked for meanwhile, once more after). */
export function refresh(): Promise<void> {
  if (refreshing) {
    again = true;
    return refreshing;
  }
  refreshing = (async () => {
    try {
      do {
        again = false;
        const r = await api<{ version: number; bookmarks: unknown[] }>('', 'GET');
        useBm.setState({ list: B.sorted(r.bookmarks.map(B.fromServer).filter((b) => b !== null), 'freq'), version: r.version, denied: '' });
      } while (again);
    } catch (e) {
      useBm.setState({ denied: (e as Error).message });
    } finally {
      refreshing = null;
    }
  })();
  return refreshing;
}

/** The server's version (as the connection opens, and at each change on any page). */
export function seen(v: number): void {
  if (v !== useBm.getState().version) void refresh();
}

// ---- what's said

let n = 0;
/** A passing notice, with what can be done about it; `id`: in place of the last with the same. */
function say(title: string, actions: { label: string; run: () => void }[] = [], id = `bm${++n}`): string {
  const st = N.useNotify.getState();
  const acts = actions.map((a, i) => {
    const run = `bm.${id}.${i}`;
    N.registerAction(run, a.run);
    return { label: a.label, run };
  });
  const was = st.toasts.find((t) => t.note.id === id);
  const note: N.Note = { id, category: 'chatter', level: 'info', title, time: Date.now(), actions: acts, count: 1, read: true, chatter: true, ...(actions.length ? { timeoutMs: 12_000 } : {}) };
  N.useNotify.setState({ toasts: N.putToast(st.toasts, was ? { ...was.note, ...note } : note) });
  return id;
}

/** The notices of what was added, and which: gone from the screen with the bookmarks (their Undo is of nothing). */
const added = new Map<string, number[]>();
function dropAdded(gone: number[]): void {
  for (const [id, ids] of added)
    if (ids.every((x) => gone.includes(x))) {
      N.dismissToast(id);
      added.delete(id);
    }
}

const why = (e: unknown) => (e as Error).message;

/** Whether this page may change them; if not, says so. */
export function mayChange(): boolean {
  if (useStore.getState().access === 'full') return true;
  notify('Sign in to change the bookmarks: this page may only listen');
  return false;
}

// ---- changes

/** New ones on the server: their ids, or null (said why). */
async function post(list: B.Draft[]): Promise<number[] | null> {
  try {
    const { ids } = await api<{ ids: number[] }>('', 'POST', { bookmarks: list });
    void refresh();
    return ids;
  } catch (e) {
    notify(`Not saved: ${why(e)}`);
    return null;
  }
}

export async function add(d: B.Draft): Promise<boolean> {
  if (!mayChange()) return false;
  const ids = await post([d]);
  if (!ids) return false;
  const id = ids[0]!;
  const note = say(`Bookmarked ${d.name.trim()}${d.name.includes(B.fmt(d.hz)) ? '' : ` on ${B.fmt(d.hz)}`}`, [
    { label: 'Edit', run: () => edit(id) },
    { label: 'Undo', run: () => void remove([id], true) },
  ]);
  added.set(note, [id]);
  return true;
}

/** Many (a file's). */
export async function addAll(list: B.Draft[]): Promise<boolean> {
  if (!mayChange() || !list.length) return false;
  const ids = await post(list);
  if (!ids) return false;
  added.set(say(`${ids.length} bookmark${ids.length === 1 ? '' : 's'} added`, [{ label: 'Undo', run: () => void remove(ids, true) }]), ids);
  return true;
}

export type Changed = 'ok' | 'gone' | string;
/** Changes to some, of the fields given only. 'gone': they're all deleted (nothing is brought back); else what went
 * wrong. */
export async function change(ids: number[], patch: Record<string, unknown>): Promise<Changed> {
  if (!mayChange()) return 'not signed in';
  if (!ids.length || !Object.keys(patch).length) return 'ok';
  try {
    await api('', 'PATCH', { ids, patch });
    void refresh();
    return 'ok';
  } catch (e) {
    if ((e as { gone?: boolean }).gone) {
      void refresh();
      return 'gone';
    }
    return why(e);
  }
}

/** The same, said if it didn't happen. */
export async function changeSay(ids: number[], patch: Record<string, unknown>): Promise<boolean> {
  const r = await change(ids, patch);
  if (r === 'ok') return true;
  if (r !== 'not signed in') notify(r === 'gone' ? 'It’s been deleted on another page' : `Not changed: ${r}`);
  return false;
}

const names = (l: B.Draft[]) => (l.length === 1 ? l[0]!.name : `${l.length} bookmarks`);

/** Deleted at once; the notice puts them back. */
export async function remove(ids: number[], quiet = false): Promise<void> {
  if (!mayChange() || !ids.length) return;
  try {
    const { deleted } = await api<{ deleted: B.Bookmark[] }>('/delete', 'POST', { ids });
    void refresh();
    dropAdded(ids);
    if (quiet) return;
    if (!deleted.length) return notify('Already deleted');
    say(`Deleted ${names(deleted)}`, [
      {
        label: 'Undo',
        run: () => {
          void post(deleted).then((ok) => ok && notify(`${names(deleted)} ${deleted.length === 1 ? 'is' : 'are'} back`));
        },
      },
    ]);
  } catch (e) {
    notify(`Not deleted: ${why(e)}`);
  }
}

/** Off the spectrum, still in the lists; the notice puts them back on it. */
export async function hide(ids: number[]): Promise<void> {
  if (!(await changeSay(ids, { shown: false }))) return;
  say('Hidden from the spectrum: it’s still in the Bookmarks panel', [{ label: 'Undo', run: () => void changeSay(ids, { shown: true }) }]);
}

/** A group renamed, or ('') its bookmarks left in none. */
export async function regroup(from: string, to: string): Promise<boolean> {
  if (!mayChange()) return false;
  try {
    await api('/group', 'POST', { from, to });
    if (useBm.getState().hidden.includes(from)) {
      hideGroup(from, false);
      if (to) hideGroup(to.trim(), true);
    }
    void refresh();
    return true;
  } catch (e) {
    notify(`Not changed: ${why(e)}`);
    return false;
  }
}

export function duplicate(b: B.Bookmark, doc?: Document): void {
  if (mayChange()) useBm.setState({ editing: { doc, id: null, was: { ...B.draftOf(b), name: `${b.name} copy`.slice(0, B.MAX_NAME) } } });
}

/** The editor on one, or on a new one as `d`. */
export function edit(b: number | B.Draft, doc?: Document): void {
  if (!mayChange()) return;
  if (typeof b !== 'number') return useBm.setState({ editing: { id: null, was: b, doc } });
  const open = (last: boolean) => {
    const x = useBm.getState().list.find((y) => y.id === b);
    if (x) useBm.setState({ editing: { id: b, was: B.draftOf(x), doc } });
    else if (last) notify('It’s been deleted');
    // (just made: the list isn't here yet)
    else void refresh().then(() => open(true));
  };
  open(false);
}

// ---- taking one from a receiver

const params = (id: number) => useStore.getState().receivers[id]?.params;

/** The receiver's frequency on the air: its transverter's RF, on the radio's own. */
export function rfOf(id: number): number {
  const hz = tune.dialOf(id);
  return kindOf(useStore.getState().receivers[id]) === 'radio' ? xvtrctl.shown(hz) : hz;
}

export function suggested(hz: number, mode: string): string {
  return `${B.fmt(hz)}${mode ? ` ${mode}` : ''}`;
}

/** A new bookmark at `hz` (on the air) with a receiver's mode and filter (none: what a new receiver there would have). */
export function draftAt(rx: number | null, hz: number): B.Draft {
  const p = rx !== null ? params(rx) : undefined;
  const m = p?.mode ?? defaultMode(hz);
  const [low, high] = p?.lowHz !== undefined && p.highHz !== undefined && p.highHz > p.lowHz ? [p.lowHz, p.highHz] : passbandFor(m, defaultWidth(m));
  const mode = B.modeName(m);
  return B.blank({ name: suggested(hz, mode), hz: Math.round(hz), mode, low: Math.round(low), high: Math.round(high) });
}

/** One of a spot: its call, mode and remarks; the receiver's filter where the mode is the same. */
export function draftOfSpot(s: SP.Spot, rx: number | null): B.Draft {
  const t = SP.tuneFor(s);
  const d = draftAt(rx, s.hz);
  const mode = t.mode === null ? d.mode : B.modeName(t.mode);
  const m = B.modeOf(mode) ?? Mode.USB;
  const [low, high] = mode === d.mode ? [d.low, d.high] : passbandFor(m, DEFAULT_WIDTH[m] ?? defaultWidth(m));
  const name = s.call.slice(0, B.MAX_NAME) || d.name;
  return { ...d, name, mode, low, high, notes: [s.mode && s.mode !== mode ? s.mode : '', s.comment].filter(Boolean).join(' · ') };
}

/** One from a right-click on a pane: the receiver as it is (its dial, mode and filter), wherever on the pane the click
 * was; on a spot's label, that spot. `rx`: the receiver a click there is for, else the selected one. With no receiver
 * at all, the point itself (`hz`, on the pane's frequencies). */
export function draftHere(at: { hz: number; spot: SP.Spot | null; rx: number | null }): B.Draft {
  const st = useStore.getState();
  const rx = at.rx ?? (st.selectedRx !== null && st.receivers[st.selectedRx] ? st.selectedRx : null);
  if (at.spot) return draftOfSpot(at.spot, rx);
  if (rx !== null) return draftAt(rx, rfOf(rx));
  return draftAt(null, Math.max(1, T.snap(at.hz, T.stepFor(st.steps, defaultMode(at.hz)))));
}

/** The receiver's other settings as they are, for the editor to keep any of. */
export function settingsOf(rx: number): B.Settings {
  const st = useStore.getState();
  const p = params(rx);
  if (!p) return {};
  const cw = p.mode === Mode.CWU || p.mode === Mode.CWL;
  const a = p.agc;
  const s: B.Settings = {
    ...(cw && p.cwPitchHz ? { pitch: p.cwPitchHz } : {}),
    ...(a?.speed ? { agc: { speed: a.speed, gainDb: a.gainDb, hangMs: a.hangMs, recoveryDbS: a.recoveryDbS, targetDb: a.targetDb, maxGainDb: a.maxGainDb } } : {}),
    squelch: { on: !!p.squelch?.on, snrDb: p.squelch?.snrDb ?? 6, ...(p.squelch?.hangMs ? { hangMs: p.squelch.hangMs } : {}) },
    nr: { enabled: !!p.nr?.enabled, strength: p.nr?.strength ?? 1, model: p.nr?.model ?? 0 },
    nb: { kind: p.nb?.kind ?? 0, level: p.nb?.level ?? 50, fill: p.nb?.fill ?? 0 },
    anf: notch.stateOf(rx).anf,
    step: T.stepFor(st.steps, p.mode),
    rit: { on: !!p.rit?.on, hz: p.rit?.hz ?? 0 },
    split: vfoctl.splitOn() && rx === st.selectedRx && kindOf(st.receivers[rx]) === 'radio' ? Math.round(tune.dialOf(st.txRx!) - tune.dialOf(rx)) : 0,
  };
  const dec = st.decoders[rx];
  if (dec) s.decoder = DS.modeOf(dec);
  // (without the undefined ones: as the server sends it back)
  return JSON.parse(JSON.stringify(s)) as B.Settings;
}

/** Bookmark this: the selected receiver as it is, saved; the notice edits it or takes it back. */
export async function addHere(): Promise<boolean> {
  const { selectedRx: id, receivers } = useStore.getState();
  if (id === null || !receivers[id]) {
    notify('No receiver to bookmark: open one first, or right-click the spectrum');
    return false;
  }
  const d = draftAt(id, rfOf(id));
  // (there already, as it is: a second press isn't a second bookmark)
  const b = useBm.getState().list.find((x) => x.hz === d.hz && x.mode === d.mode);
  if (b && mayChange()) {
    say(`Already bookmarked: ${b.name}`, [{ label: 'Edit', run: () => edit(b.id) }, { label: 'Add another', run: () => void add(d) }], 'bm-already');
    return false;
  }
  return add(d);
}

// ---- recalling one

/** Where a receiver would tune for a frequency on the air: its own dial, or why it can't. Nothing is changed. */
export function placeFor(r: ReceiverState | undefined, rf: number): { hz: number } | { why: string } {
  const st = useStore.getState();
  const kind = kindOf(r);
  const mhz = (hz: number) => String(+(hz / 1e6).toFixed(4));
  if (kind === 'radio') {
    const hz = X.toIf(xvtrctl.list(), st.xvtr, rf).hz;
    return hz >= 0 && hz <= T.F_MAX ? { hz } : { why: `${B.fmt(rf)} is out of the radio’s range (to ${mhz(T.F_MAX)} MHz), and no transverter covers it` };
  }
  let [lo, hi] = [0, T.F_MAX];
  if (kind === 'ubersdr') [lo, hi] = [r?.ubersdr?.description?.minHz || 10e3, r?.ubersdr?.description?.maxHz || 30e6];
  else if (kind === 'kiwi') hi = 30e6;
  else if (kind === 'usb') {
    const o = usb.optionsOf(st.usbDevices?.find((d) => d.key === r?.usbRx?.key)?.optionsJson ?? '');
    if (o && o.hiHz > o.loHz) [lo, hi] = [o.loHz, Math.min(hi, o.hiHz)];
  }
  return rf >= lo && rf <= hi ? { hz: rf } : { why: `${B.fmt(rf)} is out of that receiver’s range (${mhz(lo)}–${mhz(hi)} MHz)` };
}

/** Whether tuning (and selecting) a receiver now would move the transmitter while it's keyed. */
function movesTx(rx: number): boolean {
  const st = useStore.getState();
  if (!st.tx?.keyed) return false;
  const ids = Object.keys(st.receivers).map(Number);
  const now = V.txReceiver(ids, st.selectedRx, st.txRx);
  const then = V.txReceiver(ids, rx, st.txRx);
  return now === rx || then !== now || (st.track?.a === rx && st.track.b === now);
}

/** Makes a receiver there, as a click on the spectrum does where there's none. Set by the app. */
export const make: { fn: ((hz: number, params: Partial<ReceiverParams>) => void) | null } = { fn: null };

/** The mode and filter to send for one on a receiver with these abilities, and what couldn't be done there. */
export function modeFor(b: B.Draft, caps: C.Caps): { params: Partial<ReceiverParams>; left: string } {
  const m = B.modeOf(b.mode);
  if (m === null) return { params: {}, left: '' };
  if (!C.hasMode(caps, m)) return { params: {}, left: `there’s no ${b.mode} there, so the mode is as it was` };
  const max = caps.maxWidthHz;
  let [lowHz, highHz] = b.low !== null && b.high !== null ? [b.low, b.high] : passbandFor(m, Math.min(max, DEFAULT_WIDTH[m] ?? defaultWidth(m)));
  let left = '';
  if (highHz - lowHz > max) {
    // (narrowed about its middle)
    const c = (lowHz + highHz) / 2;
    [lowHz, highHz] = [Math.round(c - max / 2), Math.round(c + max / 2)];
    left = `its filter is ${max / 1000} kHz there, the widest it has`;
  }
  return { params: { mode: m, lowHz, highHz }, left };
}

function settingParams(s: B.Settings, rx: number | null, caps: C.Caps): Partial<ReceiverParams> {
  const p: Record<string, unknown> = {};
  if (s.pitch) p.cwPitchHz = s.pitch;
  if (s.agc && C.hasAgc(caps, s.agc.speed)) p.agc = s.agc;
  if (s.squelch) p.squelch = s.squelch;
  if (s.nr) p.nr = s.nr;
  if (s.nb && caps.blanker && (s.nb.kind !== 2 || caps.nb2)) p.nb = s.nb;
  if (s.rit) p.rit = s.rit;
  if (s.anf !== undefined && rx !== null && !caps.elsewhere) {
    const now = params(rx)?.notches;
    p.notches = { on: now?.on ?? false, list: now?.list ?? [], anf: s.anf };
  }
  return p as Partial<ReceiverParams>;
}

/** Tunes a receiver (the selected one, or `rx`) to a bookmark with all it holds; what it doesn't hold is left as it
 * is. Refused, and said, while it would move the transmitter on the air, on a locked receiver, or out of its range. */
export function recall(b: B.Bookmark, rx: number | null = useStore.getState().selectedRx): boolean {
  const st = useStore.getState();
  const r = rx !== null ? st.receivers[rx] : undefined;
  if (!r || rx === null) {
    if (st.bound === null) {
      notify('No receiver to tune: choose a radio, or add a receiver, first');
      return false;
    }
    const to = placeFor(undefined, b.hz);
    if ('why' in to) {
      notify(to.why);
      return false;
    }
    if (!make.fn) return false;
    make.fn(xvtrctl.toIf(b.hz), { ...modeFor(b, C.HERE).params, ...settingParams(b.set, null, C.HERE) });
    used(b);
    return true;
  }
  if (movesTx(rx) || (st.tx?.keyed && b.set.split !== undefined)) {
    notify('Not while transmitting');
    return false;
  }
  const to = placeFor(r, b.hz);
  if ('why' in to) {
    notify(to.why);
    return false;
  }
  if (!tune.free(rx)) return false;
  // (nothing's refused from here on)
  if (rx !== st.selectedRx) st.set({ selectedRx: rx });
  const radio = kindOf(r) === 'radio';
  if (radio) xvtrctl.toIf(b.hz);
  const caps = C.capsOf(r);
  const { params: mode, left } = modeFor(b, caps);
  // (a decoder sets the receiver for itself: first, so the bookmark's own mode and filter are what stay)
  if (b.set.decoder && Object.keys(DECODERS).includes(b.set.decoder)) {
    const d = b.set.decoder as DS.AnyMode;
    const had = st.decoders[rx];
    if (!had || DS.modeOf(had) !== d) decwin.attach(rx, d, to.hz);
  }
  tune.jump(rx, to.hz, { ...mode, ...settingParams(b.set, rx, caps) });
  if (b.set.step) {
    const s = useStore.getState();
    const steps = T.withStep(s.steps, mode.mode ?? params(rx)?.mode, b.set.step);
    T.saveSteps(steps);
    s.set({ steps });
  }
  if (b.set.split !== undefined && radio) splitTo(rx, to.hz, b.set.split, mode);
  used(b);
  if (left) say(`${b.name}: ${left}`, [], 'bm-left');
  return true;
}

/** The decoders one may start, and what each is called. */
export const DECODERS: Record<DS.AnyMode, string> = { ft8: 'FT8', ft4: 'FT4', ft2: 'FT2', fst4: 'FST4', wspr: 'WSPR', fst4w: 'FST4W', cw: 'CW', rtty: 'RTTY', jtty: 'JTTY', psk: 'PSK31', js8: 'JS8', sstv: 'SSTV', packet: 'Packet' };

/** The transmitter `offset` Hz from the receiver, on the other VFO (made if there's none); 0: split off. */
function splitTo(rx: number, hz: number, offset: number, mode: Partial<ReceiverParams>): void {
  const st = useStore.getState();
  if (!offset) {
    if (vfoctl.splitOn()) vfoctl.split(false);
    return;
  }
  const other = V.other(Object.keys(st.receivers).map(Number), rx);
  if (other !== null && kindOf(st.receivers[other]) === 'radio') {
    if (!tune.free(other) || !tune.jump(other, hz + offset, mode)) return;
    return st.set({ txRx: other });
  }
  const t = { ...V.tuningOf(params(rx) as V.Tuning), freqMhz: BigInt(Math.round(hz * 1000)), ...mode } as V.Tuning;
  st.send({ case: 'receiverCreate', value: { clientRef: 3n, params: V.splitFrom(t, offset / 1000), audio: codecSub(st.codec) } } as never);
}

/** Tuned to: next and previous go on from it, and it's the latest used. */
function used(b: B.Bookmark): void {
  // (in its place in the list, which isn't drawn again: a list by the latest used doesn't move under the pointer)
  b.used_ms = Date.now();
  useBm.setState({ last: b.id });
  void api('/used', 'POST', { id: b.id }).catch(() => {});
}

/** The next bookmark up (1) or down (-1) from the selected receiver, of `list`: those it can tune. */
export function step(dir: number, list: readonly B.Bookmark[] = visible()): boolean {
  const st = useStore.getState();
  const id = st.selectedRx;
  const r = id !== null ? st.receivers[id] : undefined;
  const can = list.filter((b) => 'hz' in placeFor(r, b.hz));
  const b = B.nextOf(can, r ? rfOf(id!) : 0, dir, useBm.getState().last);
  if (!b) {
    notify(useBm.getState().list.length ? 'No bookmarks here to go to' : 'No bookmarks yet: right-click the spectrum to make one');
    return false;
  }
  if (!recall(b)) return false;
  // (one notice, its words changing as the operator goes along them)
  say(b.name, [], 'bm-step');
  return true;
}

/** Those not in a group left out of the spectrum. */
export function visible(): B.Bookmark[] {
  const { list, hidden } = useBm.getState();
  return hidden.length ? list.filter((b) => !hidden.includes(b.group)) : list;
}

// ---- the markers

/** The markers to draw, on the panes' frequencies (a transverter's in use: on its IF), by frequency. */
export function marks(): B.Mark[] {
  if (!useBm.getState().show) return [];
  const out: B.Mark[] = [];
  for (const b of visible()) {
    const hz = b.shown ? xvtrctl.spotAt(b.hz) : null;
    if (hz === null || hz > T.F_MAX) continue;
    const m = B.modeOf(b.mode);
    const [lo, hi] = b.low !== null && b.high !== null ? [b.low, b.high] : m !== null ? passbandFor(m, DEFAULT_WIDTH[m] ?? defaultWidth(m)) : [0, 0];
    out.push({ id: b.id, name: b.name, hz, band: hi > lo ? [hz + lo, hz + hi] : null, colour: b.colour || B.DEFAULT_COLOUR, rank: B.recent(b), title: titleOf(b) });
  }
  return out.sort((a, b) => a.hz - b.hz);
}

export function titleOf(b: B.Bookmark): string {
  const w = B.widthText(b);
  return [
    `${b.name} · ${B.fmt(b.hz)}${b.mode ? ` · ${b.mode}${w ? ` ${w}` : ''}` : ''}${b.group ? ` · ${b.group}` : ''}`,
    ...(Object.keys(b.set).length ? [B.settingsText(b.set).join(', ')] : []),
    ...(b.notes ? [b.notes.split('\n')[0]!.slice(0, 80)] : []),
  ].join('\n');
}

const watchers = new Set<(m: readonly B.Mark[]) => void>();
let now: readonly B.Mark[] = [];
const remark = () => {
  now = marks();
  for (const f of watchers) f(now);
};
useBm.subscribe((s, p) => {
  if (s.list !== p.list || s.show !== p.show || s.hidden !== p.hidden) remark();
});
useStore.subscribe((s, p) => {
  if (s.xvtr !== p.xvtr || s.bound !== p.bound || s.radios !== p.radios) remark();
});
/** The markers as they are now and at each change of them: worked out once, for every pane. */
export function watchMarks(f: (m: readonly B.Mark[]) => void): () => void {
  watchers.add(f);
  f(now);
  return () => void watchers.delete(f);
}

/** A click on a marker. */
export function recallId(id: number, rx: number | null): boolean {
  const b = useBm.getState().list.find((x) => x.id === id);
  return !!b && recall(b, rx);
}
