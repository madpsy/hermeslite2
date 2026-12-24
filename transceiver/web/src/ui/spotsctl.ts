// Spots: their settings, the sources the page follows (POTA, SOTA, WWFF and PSKReporter asked through the server, the DX
// cluster, RBN and programs' spots from it), the clusters' consoles, a spot's colour by what the logbook
// has worked, which are shown (the filters), and tuning to one, split if it works split.

import * as LB from '../engine/logbook';
import * as qrz from '../engine/qrz';
import * as xvtrctl from './xvtrctl';
import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as S from '../engine/spots';
import { loadStation, onStation } from '../engine/station';
import { ReceiverParamsSchema } from '../wire/gen/control_pb';
import { DEFAULT_WIDTH, passbandFor } from './Receiver';
import * as tune from './tunectl';
import { F_MAX } from '../engine/tuning';
import * as txctl from './txctl';
import * as catctl from './catctl';
import * as vfoctl from './vfoctl';
import * as cty from '../engine/cty';
import * as LF from '../engine/logfields';
import * as W from '../engine/worked';
import * as SG from '../engine/sigscan';
import * as F from '../engine/spotfilter';

type SpotCfg = S.SpotCfg;

export function setCfg(p: Partial<SpotCfg>): void {
  const c = { ...useStore.getState().spotCfg, ...p };
  S.saveCfg(c);
  const st = useStore.getState();
  // A source switched off: its spots go.
  let spots = st.spots;
  for (const s of S.SOURCES) if (!sourceOn(c, s)) spots = S.remove(spots, s, '');
  if (!c.rbn) rbnQueue = [];
  useStore.setState({ spotCfg: c, spots });
}

export function sourceOn(c: SpotCfg, s: S.Source): boolean {
  return s === 'qrm' ? c.sig.qrm : c[s];
}

/** "host:port" as a host and port (port 23 when none). */
export function parseHost(s: string): { host: string; port: number } | null {
  const t = s.trim();
  const m = /^([A-Za-z0-9.-]{1,253})(?::(\d{1,5}))?$/.exec(t);
  if (!m) return null;
  const port = m[2] ? Number(m[2]) : 23;
  return port > 0 && port < 65536 ? { host: m[1]!, port } : null;
}

/** Spots in (a source switched off is ignored). */
export function add(spots: S.Spot[]): void {
  const st = useStore.getState();
  const ok = spots.filter((s) => sourceOn(st.spotCfg, s.source));
  if (ok.length) useStore.setState({ spots: S.merge(st.spots, ok, Date.now()) });
}

export function drop(source: S.Source, call: string): void {
  useStore.setState({ spots: S.remove(useStore.getState().spots, source, call) });
}

/** Tune the selected receiver to a spot, in its mode if it says one (and data on the transmitter for a data mode,
 * when this receiver is the one that transmits); one that listens elsewhere ("UP 2"): split, the transmitter there. */
export function tuneTo(s: S.Spot): void {
  if (useStore.getState().tx?.keyed) {
    notify('Not while transmitting');
    return;
  }
  // (looked up too, while the lookup window is open)
  qrz.clicked(s.call);
  LB.clicked(s.call);
  const st = useStore.getState();
  const splitHz = st.spotCfg.split ? s.splitHz : undefined;
  if (!tuneSelected(s.hz, s.mode, splitHz !== undefined) || splitHz === undefined) return;
  const rx = st.selectedRx!;
  const hz = xvtrctl.toIf(s.hz);
  const txHz = hz + (splitHz - s.hz);
  // (a transverter's range may end between the two)
  if (xvtrctl.shown(txHz) !== splitHz) {
    vfoctl.undoSpotSplit();
    return notify(`It listens on ${(splitHz / 1000).toFixed(1)} kHz, out of the transverter’s range: split not set`);
  }
  const p = st.receivers[rx]?.params;
  const m = modeFor(s, p?.mode);
  vfoctl.splitForSpot(rx, hz, txHz, { mode: p?.mode, lowHz: p?.lowHz, highHz: p?.highHz, cwPitchHz: p?.cwPitchHz, ...m }, s.hz - hz);
}

/** What a spot changes of a receiver's mode: null, nothing (it has it, or the spot names none). */
function modeFor(s: Pick<S.Spot, 'hz' | 'mode'>, now: number | undefined): { mode: number; lowHz: number; highHz: number } | null {
  const m = S.tuneFor(s);
  if (m.mode === null || now === m.mode) return null;
  const [lowHz, highHz] = passbandFor(m.mode, m.data ? 3000 : (DEFAULT_WIDTH[m.mode] ?? 2700));
  return { mode: m.mode, lowHz, highHz };
}

/** Tune the selected receiver to `hz` on the air (through a transverter: its IF), in `mode` if it names one ("CW",
 *  "SSB", "FT8": data on the transmitter for a data mode, when this receiver is the one that transmits). A split a
 *  spot set comes off (`split`: another is coming), the operator's own stays. False: it wasn't tuned (locked, out of
 *  range), and that was said. */
export function tuneSelected(hzOnAir: number, mode: string, split = false): boolean {
  const s = { hz: hzOnAir, mode };
  const st = useStore.getState();
  const id = st.selectedRx;
  if (id === null) return false;
  if (st.locked[id]) {
    notify('That receiver is locked');
    return false;
  }
  // (out of range: said, and nothing changed, the mode included)
  const hz = xvtrctl.toIf(s.hz);
  if (!(hz >= 0 && hz <= F_MAX)) return tune.jump(id, hz);
  if (!split) vfoctl.undoSpotSplit();
  tune.jump(id, hz);
  const m = S.tuneFor(s);
  const p = modeFor(s, st.receivers[id]?.params?.mode);
  if (p) st.send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, p) } } as never);
  const t = txctl.get();
  if (m.mode !== null && t && (id === catctl.vfos().tx || (split && !catctl.vfos().split)) && t.data() !== m.data) t.setData(m.data);
  return true;
}

/** The cluster message for the server: the cluster (or RBN) to follow, with its startup commands, or none. */
export function clusterConfig(source: S.Telnet = 'cluster'): { host: string; port: number; call: string; source: S.Telnet; startup: string[] } {
  const c = useStore.getState().spotCfg;
  const h = source === 'rbn' ? (c.rbn ? parseHost(c.rbnHost) : null) : c.cluster ? parseHost(c.host) : null;
  const startup = S.startupLines(source === 'rbn' ? c.rbnStartup : c.clusterStartup);
  return h ? { ...h, call: loadStation().call, source, startup } : { host: '', port: 0, call: '', source, startup: [] };
}

/** Both to the server (after a reconnect, a change of call or of their settings). */
export function sendClusters(): void {
  const st = useStore.getState();
  for (const t of ['cluster', 'rbn'] as const) st.send({ case: 'cluster', value: clusterConfig(t) } as never);
}

/** A line for the cluster or RBN (signed-in sessions: the server refuses others'); false if it isn't one. */
export function command(source: S.Telnet, text: string): boolean {
  const t = S.cleanCommand(text);
  if (!t) return false;
  useStore.getState().send({ case: 'clusterCommand', value: { source, text: t } } as never);
  return true;
}

/** Post a spot to the DX cluster; null, or why not. */
export function postSpot(khz: number, call: string, remark: string): string | null {
  const st = useStore.getState();
  if (st.access !== 'full') return 'Sign in to post spots';
  if (!st.spotCfg.cluster || st.clusterStatus.state !== 'connected') return 'The DX cluster isn’t connected: the spot wasn’t posted';
  const cmd = S.dxCommand(khz, call, remark);
  if (!cmd) return 'That frequency or call can’t be spotted';
  command('cluster', cmd);
  return null;
}

/** A console line from the server. */
export function line(source: string, text: string): void {
  const t: S.Telnet = source === 'rbn' ? 'rbn' : 'cluster';
  const cur = useStore.getState().clusterLines;
  useStore.setState({ clusterLines: { ...cur, [t]: S.appendLines(cur[t], [text]) } });
}

// RBN's spots wait here, taken at most the chosen rate a second (spotsctl.run).
let rbnQueue: S.Spot[] = [];

/** An RBN spot in, in its turn. */
export function queueRbn(s: S.Spot): void {
  if (useStore.getState().spotCfg.rbn) rbnQueue = S.enqueue(rbnQueue, [s]);
}

/** The next second's RBN spots in. */
export function takeRbn(): void {
  if (!rbnQueue.length) return;
  const [now, rest] = S.dequeue(rbnQueue, useStore.getState().spotCfg.rbnRate);
  rbnQueue = rest;
  add(now);
}

// What the logbook (the one in use) has worked, kept until it, its QSOs or the country table change.
let tableKey = '';
let table: W.WorkedTable = { qsos: 0, by: new Map() };

export function workedTable(): W.WorkedTable | null {
  const s = LB.useLog.getState();
  const b = LB.activeBook(s);
  if (!b) return null;
  const k = `${b.id}|${s.version}|${s.lookup.idx.id.length}|${cty.entities().length}`;
  if (k !== tableKey) {
    tableKey = k;
    table = W.workedTable(s.lookup.idx, b.id, (call) => cty.lookup(call)?.name ?? null);
  }
  return table;
}

/** A spot's colour class by what the logbook has worked (null: off, or its country or band unknown). */
export function workedOf(s: Pick<S.Spot, 'call' | 'hz' | 'mode'>): W.SpotWorked | null {
  return useStore.getState().spotCfg.worked ? standing(s) : null;
}

/** What working a spot's station would be to the logbook in use (null: none, or its country or band unknown). */
function standing(s: Pick<S.Spot, 'call' | 'hz' | 'mode'>): W.SpotWorked | null {
  const t = workedTable();
  if (!t) return null;
  return W.spotWorked(t, cty.lookup(s.call)?.name ?? null, LF.bandOf(s.hz), W.spotModeGroup(s.mode, s.hz));
}

// ---------------------------------------------------------------------------------------------------------------
// The filters: one answer for the list and the labels alike

/** What the filters ask, answered from the logbook in use and the country table. */
function facts(now: number): F.Facts {
  const l = LB.useLog.getState();
  const book = LB.activeBook(l)?.id ?? -1;
  const today = now - (now % 86_400_000);
  return {
    cont: (call) => cty.lookup(call)?.continent ?? null,
    band: LF.bandOf,
    group: (s) => W.spotModeGroup(s.mode, s.hz),
    // (an activator is worked again each day: a new activation)
    worked: (s, mode) => {
      const band = LF.bandOf(s.hz);
      const g = W.spotModeGroup(s.mode, s.hz);
      return LF.workedOf(l.lookup, s.call).some((w) => w.book === book && w.band === band && (!mode || W.logModeGroup(w.mode) === g) && (!s.ref || w.at >= today));
    },
    countryDone: (s) => {
      const w = standing(s);
      return w === null ? null : w === 'worked';
    },
  };
}

/** Whether a rule can be judged at all: worked and needed want a logbook, those by country the country table. One that
 * can't hides nothing. */
function canJudge(r: F.Rule): boolean {
  if ((r === 'worked' || r === 'needed') && !LB.activeBook()) return false;
  return r === 'worked' || r === 'modes' || r === 'bands' || cty.entities().length > 0;
}

/** A filter without the rules that can't be judged now. */
function judged(f: F.SpotFilter): F.SpotFilter {
  return { ...f, worked: canJudge('worked') ? f.worked : '', needed: f.needed && canJudge('needed'), conts: canJudge('conts') ? f.conts : [], de: canJudge('de') ? f.de : [] };
}

/** Those of `spots` the filters leave. */
export function passing(spots: S.Spot[]): S.Spot[] {
  const f = judged(useStore.getState().spotCfg.filter);
  if (!F.filtering(f)) return spots;
  const q = facts(Date.now());
  return spots.filter((s) => F.passes(s, f, q));
}

let shownKey: unknown[] = [];
let shownWas: S.Spot[] = [];

/** The spots shown: those the filters leave (the same list while nothing they depend on changes). */
export function shown(): S.Spot[] {
  const st = useStore.getState();
  if (!F.filtering(st.spotCfg.filter)) return st.spots;
  const l = LB.useLog.getState();
  const k = [st.spots, st.spotCfg.filter, l.lookup, LB.activeBook(l)?.id, cty.entities().length, Math.floor(Date.now() / 86_400_000)];
  if (k.some((x, i) => x !== shownKey[i])) {
    shownKey = k;
    shownWas = passing(st.spots);
  }
  return shownWas;
}

/** As `shown`, in a component: drawn again as any of it changes. */
export function useShown(): S.Spot[] {
  useStore((s) => s.spots);
  useStore((s) => s.spotCfg.filter);
  LB.useLog((l) => l.lookup);
  LB.useLog((l) => LB.activeBook(l)?.id);
  return shown();
}

/** How many of `spots` each rule hides, or would with `f` (on or not). */
export function hiddenBy(spots: readonly S.Spot[], f: F.SpotFilter): Record<F.Rule, number> {
  const q = facts(Date.now());
  const j = judged(f);
  return Object.fromEntries(F.RULES.map((r) => [r, spots.reduce((n, s) => n + (F.hides(r, s, j, q) ? 1 : 0), 0)])) as Record<F.Rule, number>;
}

/** This station's continent, by its callsign (null: none set, or not known). */
export function myContinent(): F.Cont | null {
  const c = cty.lookup(loadStation().call)?.continent;
  return F.CONTS.find((x) => x === c) ?? null;
}

export const setFilter = (p: Partial<F.SpotFilter>): void => setCfg({ filter: F.choose(useStore.getState().spotCfg.filter, p) });

/** Every spot shown, the choices put by (`on`: those brought back). */
export const filterOn = (on: boolean): void => setCfg({ filter: { ...useStore.getState().spotCfg.filter, on } });

/** A spot's colour by what the logbook has worked, or null (its source's then). */
export function workedColour(s: Pick<S.Spot, 'call' | 'hz' | 'mode'>): string | null {
  const w = workedOf(s);
  return w ? useStore.getState().spotCfg.workedColours[w] : null;
}

// Smart spot filtering: its delay counts from when it was turned on (or the page opened with it on).
const smart = new SG.Smart();
smart.on = Date.now();
let pruned = 0;

export function smartOn(): void {
  smart.on = Date.now();
}

/** A spot's opacity under smart filtering: dimmed when it's a voice spot with no voice found near it by the radio's
 * signal scan. */
export function smartAlpha(s: S.Spot): number {
  const st = useStore.getState();
  const c = st.spotCfg.sig;
  if (!c.smart) return 1;
  const now = Date.now();
  if (now - pruned > 60_000) {
    pruned = now;
    smart.prune(now);
  }
  const voice = (st.scan?.signals ?? []).filter(SG.isVoice).map((m) => m.hz);
  return smart.alpha(s, voice, c, now);
}

/** EiBi's schedule fetched again now (signed-in pages). */
export async function eibiRefresh(): Promise<void> {
  try {
    const r = await fetch('/api/eibi/refresh', { method: 'POST' });
    if (!r.ok) throw new Error((await r.text()) || `${r.status}`);
    // (fetching, until the server says it's done: asked every 2 s meanwhile, below)
    const info = useStore.getState().eibiInfo;
    useStore.setState({ eibiInfo: { ...(info ?? { total: 0, fetchedMs: 0, nextMs: 0, error: '' }), fetching: true } });
    notify('EiBi: fetching the schedule');
  } catch (e) {
    notify(`EiBi: ${String((e as Error).message ?? e)}`);
  }
}

/** The selected receiver's tuning step (Hz; 0: none selected). */
export function stepNow(): number {
  const id = useStore.getState().selectedRx;
  return id === null ? 0 : tune.stepOf(id);
}

/** The bands in view (every pane) and the selected receiver's. */
function bandsWanted(): string[] {
  const st = useStore.getState();
  const out = new Set<string>();
  for (const p of st.layout.panes) for (const b of S.bandsIn(p.center - p.span / 2, p.center + p.span / 2)) out.add(b);
  if (st.selectedRx !== null) for (const b of S.bandsIn(tune.dialOf(st.selectedRx), tune.dialOf(st.selectedRx))) out.add(b);
  // (the whole HF view is every band: only the receivers' then)
  return out.size > 3 && st.selectedRx !== null ? S.bandsIn(tune.dialOf(st.selectedRx), tune.dialOf(st.selectedRx)) : [...out].slice(0, 3);
}

/** The programmes' activator feeds: asked of our server, which asks them (one answer for every page), while their source is on. */
const FEEDS = [
  { source: 'pota', read: S.fromPota },
  { source: 'sota', read: S.fromSota },
  { source: 'wwff', read: S.fromWwff },
] as const;
/** (SOTA's more seldom: a private service, run by volunteers) */
const FEED_EVERY_MS = { pota: 120_000, sota: 180_000, wwff: 120_000 };

/** A programme's spots asked for now, if its source is on: they take the place of its last ones, or why not is said
 * beside its switch (its last ones stay till they expire). */
export async function askFeed(source: 'pota' | 'sota' | 'wwff'): Promise<void> {
  const f = FEEDS.find((x) => x.source === source)!;
  const on = () => sourceOn(useStore.getState().spotCfg, source);
  const err = (e: string) => useStore.setState({ spotErr: { ...useStore.getState().spotErr, [source]: e } });
  if (!on()) return;
  try {
    const r = await fetch(`/api/spots/activators?source=${source}`, { cache: 'no-store' });
    if (!r.ok) throw new Error((await r.text()) || `${S.SOURCE_NAME[source]}: ${r.status}`);
    const j = (await r.json()) as unknown;
    if (!Array.isArray(j)) throw new Error(`${S.SOURCE_NAME[source]}: an answer that isn’t a list of spots`);
    if (!on()) return;
    const now = Date.now();
    const got = f.read(j, now);
    useStore.setState({ spots: S.replaceSource(useStore.getState().spots, source, got, now) });
    // (said, not taken for nobody being on a summit)
    if (source === 'sota' && !got.length && S.sotaRetired(j)) return err('SOTA has retired the address hl2trx asks: a newer version is needed');
    err('');
  } catch (e) {
    err(String((e as Error).message ?? e));
  }
}

/** Follow the sources while the page runs: POTA and WWFF every 2 minutes, SOTA every 3, PSKReporter every 5 (per band), old
 * spots out every 30 s. Returns the stop. */
export function run(): () => void {
  let stopped = false;
  const asked = new Map<string, number>();
  const psk = async (force = false) => {
    if (!useStore.getState().spotCfg.psk) return;
    const now = Date.now();
    for (const band of bandsWanted()) {
      if (!force && now - (asked.get(band) ?? 0) < 5 * 60_000) continue;
      asked.set(band, now);
      try {
        const r = await fetch(`/api/spots/pskreporter?band=${encodeURIComponent(band)}`, { cache: 'no-store' });
        if (!r.ok) throw new Error((await r.text()) || `PSKReporter: ${r.status}`);
        const j = (await r.json()) as unknown;
        if (stopped || !useStore.getState().spotCfg.psk) return;
        add(S.fromPsk(j, Date.now()));
        useStore.setState({ spotErr: { ...useStore.getState().spotErr, psk: '' } });
      } catch (e) {
        useStore.setState({ spotErr: { ...useStore.getState().spotErr, psk: String((e as Error).message ?? e) } });
      }
    }
  };
  // EiBi: the broadcasts on the air now in the panes, every minute (and soon after the panes move).
  let eibiAsked = '';
  const eibi = async (force = false) => {
    const st = useStore.getState();
    if (!st.spotCfg.eibi) return;
    const ranges = S.eibiRanges(st.layout.panes, st.selectedRx !== null ? tune.dialOf(st.selectedRx) : null);
    if (!force && ranges === eibiAsked) return;
    eibiAsked = ranges;
    try {
      const r = await fetch(`/api/eibi?ranges=${encodeURIComponent(ranges)}`, { cache: 'no-store' });
      if (!r.ok) throw new Error((await r.text()) || `EiBi: ${r.status}`);
      const j = (await r.json()) as { total?: number; fetchedMs?: number; nextMs?: number; fetching?: boolean; error?: string };
      if (stopped || !useStore.getState().spotCfg.eibi) return;
      useStore.setState({
        spots: S.replaceSource(useStore.getState().spots, 'eibi', ranges ? S.fromEibi(j, Date.now()) : [], Date.now()),
        eibiInfo: { total: Number(j.total) || 0, fetchedMs: Number(j.fetchedMs) || 0, nextMs: Number(j.nextMs) || 0, fetching: !!j.fetching, error: String(j.error ?? '') },
        spotErr: { ...useStore.getState().spotErr, eibi: '' },
      });
    } catch (e) {
      useStore.setState({ spotErr: { ...useStore.getState().spotErr, eibi: String((e as Error).message ?? e) } });
    }
  };
  for (const f of FEEDS) void askFeed(f.source);
  void psk();
  void eibi(true);
  const ivEibi = window.setInterval(() => void eibi(true), 60_000);
  // (and every 2 s while the server is fetching the schedule: its state shown as soon as it's done)
  const ivEibiMoved = window.setInterval(() => void eibi(!!useStore.getState().eibiInfo?.fetching), 2_000);
  const ivFeeds = FEEDS.map((f) => window.setInterval(() => void askFeed(f.source), FEED_EVERY_MS[f.source]));
  // (every 20 s: a band newly in view is asked soon; each band at most every 5 minutes)
  const ivPsk = window.setInterval(() => void psk(), 20_000);
  // (RBN's spots: the chosen number a second)
  const ivRbn = window.setInterval(takeRbn, 1000);
  const ivPrune = window.setInterval(() => {
    const st = useStore.getState();
    const p = S.prune(st.spots, Date.now());
    if (p !== st.spots) useStore.setState({ spots: p });
  }, 30_000);
  // A source switched on: asked at once.
  let last = useStore.getState().spotCfg;
  const unsub = useStore.subscribe((st) => {
    const c = st.spotCfg;
    if (c === last) return;
    for (const f of FEEDS) if (sourceOn(c, f.source) && !sourceOn(last, f.source)) void askFeed(f.source);
    if (c.eibi && !last.eibi) void eibi(true);
    if (c.psk && !last.psk) {
      asked.clear();
      void psk(true);
    }
    last = c;
  });
  return () => {
    stopped = true;
    for (const iv of ivFeeds) window.clearInterval(iv);
    window.clearInterval(ivEibi);
    window.clearInterval(ivEibiMoved);
    window.clearInterval(ivPsk);
    window.clearInterval(ivPrune);
    window.clearInterval(ivRbn);
    rbnQueue = [];
    unsub();
  };
}

// A new call: the cluster and RBN log in again with it.
let lastCall = '';
onStation(() => {
  const c = loadStation().call;
  if (c === lastCall) return;
  lastCall = c;
  const st = useStore.getState();
  if (st.spotCfg.cluster) st.send({ case: 'cluster', value: clusterConfig('cluster') } as never);
  if (st.spotCfg.rbn) st.send({ case: 'cluster', value: clusterConfig('rbn') } as never);
});
