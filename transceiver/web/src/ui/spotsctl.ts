// Spots: their settings, the sources the page follows (POTA asked here, PSKReporter through the server, the DX
// cluster, RBN and programs' spots from the server), the clusters' consoles, a spot's colour by what the logbook has
// worked, and tuning to one.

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
import * as txctl from './txctl';
import * as catctl from './catctl';
import * as cty from '../engine/cty';
import * as LF from '../engine/logfields';
import * as W from '../engine/worked';
import * as SG from '../engine/sigmarks';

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
  return s === 'cluster' ? c.cluster : s === 'signal' || s === 'qrm' ? c.sig[s === 'signal' ? 'signals' : 'qrm'] : c[s];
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
 * when this receiver is the one that transmits). */
export function tuneTo(s: S.Spot): void {
  // (looked up too, while the lookup window is open)
  qrz.clicked(s.call);
  LB.clicked(s.call);
  tuneSelected(s.hz, s.mode);
}

/** Tune the selected receiver to `hz` on the air (through a transverter: its IF), in `mode` if it names one ("CW",
 *  "SSB", "FT8": data on the transmitter for a data mode, when this receiver is the one that transmits). */
export function tuneSelected(hzOnAir: number, mode: string): void {
  const s = { hz: hzOnAir, mode };
  const st = useStore.getState();
  const id = st.selectedRx;
  if (id === null) return;
  if (st.locked[id]) {
    notify('That receiver is locked');
    return;
  }
  // (out of range: said, and nothing changed, the mode included)
  const hz = xvtrctl.toIf(s.hz);
  if (!tune.jump(id, hz)) return;
  const m = S.tuneFor(s);
  const p = st.receivers[id]?.params;
  if (m.mode !== null && p?.mode !== m.mode) {
    const w = m.data ? 3000 : (DEFAULT_WIDTH[m.mode] ?? 2700);
    const [lowHz, highHz] = passbandFor(m.mode, w);
    st.send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, { mode: m.mode, lowHz, highHz }) } } as never);
  }
  const t = txctl.get();
  if (m.mode !== null && t && id === catctl.vfos().tx && t.data() !== m.data) t.setData(m.data);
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
  const c = useStore.getState().spotCfg;
  if (!c.worked) return null;
  const t = workedTable();
  if (!t) return null;
  return W.spotWorked(t, cty.lookup(s.call)?.name ?? null, LF.bandOf(s.hz), W.spotModeGroup(s.mode, s.hz));
}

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

/** A spot's opacity under smart filtering: dimmed when it's a voice spot with no voice signal marked near it on
 * any pane. */
export function smartAlpha(s: S.Spot): number {
  const st = useStore.getState();
  const c = st.spotCfg.sig;
  if (!c.smart) return 1;
  const now = Date.now();
  if (now - pruned > 60_000) {
    pruned = now;
    smart.prune(now);
  }
  const voice = Object.values(st.sigMarks).flatMap((ms) => ms.filter((m) => !m.qrm).map((m) => m.hz));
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

/** Follow the sources while the page runs: POTA every 2 minutes, PSKReporter every 5 (per band, as it asks), old
 * spots out every 30 s. Returns the stop. */
export function run(): () => void {
  let stopped = false;
  const pota = async () => {
    if (!useStore.getState().spotCfg.pota) return;
    try {
      const r = await fetch('https://api.pota.app/spot/activator', { cache: 'no-store', credentials: 'omit', referrerPolicy: 'no-referrer' });
      if (!r.ok) throw new Error(`POTA: ${r.status}`);
      const j = (await r.json()) as unknown;
      if (stopped || !useStore.getState().spotCfg.pota) return;
      useStore.setState({ spots: S.replaceSource(useStore.getState().spots, 'pota', S.fromPota(j, Date.now()), Date.now()) });
      useStore.setState({ spotErr: { ...useStore.getState().spotErr, pota: '' } });
    } catch (e) {
      useStore.setState({ spotErr: { ...useStore.getState().spotErr, pota: String((e as Error).message ?? e) } });
    }
  };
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
  void pota();
  void psk();
  void eibi(true);
  const ivEibi = window.setInterval(() => void eibi(true), 60_000);
  // (and every 2 s while the server is fetching the schedule: its state shown as soon as it's done)
  const ivEibiMoved = window.setInterval(() => void eibi(!!useStore.getState().eibiInfo?.fetching), 2_000);
  const ivPota = window.setInterval(() => void pota(), 120_000);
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
    if (c.pota && !last.pota) void pota();
    if (c.eibi && !last.eibi) void eibi(true);
    if (c.psk && !last.psk) {
      asked.clear();
      void psk(true);
    }
    last = c;
  });
  return () => {
    stopped = true;
    window.clearInterval(ivPota);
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
