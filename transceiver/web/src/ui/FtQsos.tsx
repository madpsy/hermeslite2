// The FT QSO window (its own window, drawn by the main window as the decoders' are): the QSOs the page's FT, JS8, JTTY and
// RTTY decoders (JS8's and JTTY's messages and RTTY's overs in FT's shape: engine/js8qsos.ts, engine/jttyqsos.ts, engine/rttyqsos.ts) hear going on, as a table or on a map (each QSO's great
// circle, its ends; an end not heard here hollow), or the
// stations heard on a map (by SNR); over the last few minutes (chosen). Placed by the grid they sent (or sent before,
// grids.ts), else by their country's middle (cty.dat; drawn hollow, dashed). A click on a call looks it up.

import { useEffect, useMemo, useRef, useState } from 'react';
import L from 'leaflet';
import { create } from 'zustand';
import * as host from '../engine/decoders/host';
import { skimmer } from '../engine/skim/skimmer';
import type { FtDecode } from '../engine/decoders/ft';
import type { JttyInstance, JttyMsg } from '../engine/decoders/jtty';
import { asFt } from '../engine/jttyqsos';
import type { Js8Instance } from '../engine/decoders/js8';
import type { Msg as Js8Msg } from '../engine/js8';
import { asFt as js8AsFt } from '../engine/js8qsos';
import type { RttyInstance, RttyLine } from '../engine/decoders/rtty';
import { asFt as rttyAsFt } from '../engine/rttyqsos';
import * as cty from '../engine/cty';
import * as grids from '../engine/grids';
import * as LF from '../engine/logfields';
import * as P from '../engine/prefs';
import * as Q from '../engine/qrz';
import { toLatLon, type LatLon } from '../engine/maidenhead';
import { track, type Heard, type Qso, type Stage } from '../engine/ftqsos';
import * as ftqso from '../engine/ftqso';
import * as LB from '../engine/logbook';
import { chosen, current, gridOf, logged, type Whose } from '../engine/myqsos';
import { spread } from '../engine/mapplace';
import { useStation } from '../engine/station';
import { useLeaflet } from './leafmap';
import { drawSquares, HeatLayer } from './coverage';
import { CovKey } from './CovKey';
import { LOOKS, square, type MapLook } from '../engine/coverage';
import { useBandPick } from './BandPick';
import { PlaceFilters, useCtyIn } from './PlaceFilters';
import { placePasses } from '../engine/ftfilter';
import * as windows from '../engine/windows';
import { useStore } from '../store';
import * as D from '../engine/decoders/spec';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as W from '../engine/worked';
import { WorkedMap } from './WorkedMap';
import { HearingMap } from './HearingMap';
import { HeardBoard } from './HeardBoard';
import * as hearing from '../engine/hearing';
import * as hearrun from '../engine/hearrun';
import { drawWorking } from './mapmine';
import * as decwin from './decwin';
import { senderOf, type Mod } from '../engine/ftseq';

/** What it follows: a decoder (its receiver), every FT decoder of the page's (null), or the skimmer. */
type Source = number | null | 'skim';
const isSkim = (s: Source): s is 'skim' => s === 'skim';

/** The window (engine/windows.ts), and what it follows. */
export const QSO_WIN = 'ftqsos';
const useQsoWin = create<{ src: Source }>(() => ({ src: null }));

/** The QSO window opened (or brought forward), following what opened it: receiver `src`'s decoder, or the skimmer. */
export function openQsos(src: Source = null): void {
  useQsoWin.setState({ src });
  windows.open(QSO_WIN, { size: { w: 900, h: 640 }, at: P.get('ftQsoWin'), onMoved: (g) => P.put('ftQsoWin', g) });
}

const SPANS = [2, 5, 10, 15, 30, 60, 180, 360, 720, 1440, 10080];
/** The Hearing map's time at least (min): a receiver sends PSK Reporter what it heard every few minutes. */
const HEAR_MIN = 10;
const spanText = (m: number) => (m < 60 ? `${m} min` : m < 1440 ? `${m / 60} h` : m === 1440 ? '24 h' : `${m / 1440} days`);
const WHOSE_TEXT: [Whose, string, string][] = [
  ['all', 'Everyone’s', 'Every QSO heard going on'],
  ['now', 'Mine now', 'Only my QSO in hand: the call I’m calling or working'],
  ['before', 'My earlier', 'Only my QSOs logged earlier (FT8, FT4, FT2, FST4, JS8, JTTY, RTTY and PSK, the active logbook’s)'],
  ['both', 'All mine', 'My QSO in hand and those logged earlier'],
];

/** QRZ.com's grids, as asked (null: none there), and calls asked about: kept for the page's visit. */
const qrzGrids = new Map<string, string | null>();
const qrzAsked = new Set<string>();

/** QRZ.com's grid for each call that has none otherwise (with an account): a count that moves as they come in. */
function useQrzGrids(calls: string[]): number {
  const [got, setGot] = useState(0);
  const account = Q.useQrz((s) => s.account);
  const key = calls.join(' ');
  useEffect(() => {
    if (!Q.signedIn(account)) return;
    let live = true;
    for (const c of calls) {
      if (qrzAsked.has(c) || !LF.lookupable(c)) continue;
      qrzAsked.add(c);
      void Q.record(c).then((r) => {
        qrzGrids.set(c, (r?.record.grid ?? '').trim() || null);
        if (live) setGot((n) => n + 1);
      });
    }
    return () => void (live = false);
    // (asked again only for calls new to the list)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, account]);
  return got;
}

/** My QSOs in hand: each FT decoder's sequencer's, again as any changes. */
function useInHand(): number {
  const [n, setN] = useState(0);
  useEffect(() => {
    let offs: (() => void)[] = [];
    const watch = () => {
      for (const f of offs) f();
      offs = ftqso.all().map(([, q]) => q.subscribe(() => setN((x) => x + 1)));
      setN((x) => x + 1);
    };
    watch();
    const offHost = host.onChange(watch);
    return () => {
      offHost();
      for (const f of offs) f();
    };
  }, []);
  return n;
}

/** The active logbook's QSOs (the newest 2,000), read again as the logbooks change; none unless `want`. */
function useLogRows(want: boolean): LB.QsoRow[] {
  const [rows, setRows] = useState<LB.QsoRow[]>([]);
  useEffect(() => {
    if (!want) return setRows([]);
    let live = true;
    const read = () => {
      const b = LB.activeBook();
      if (!b) return setRows([]);
      LB.qsos(b.id, '', 2000).then(
        (r) => live && setRows(r),
        () => live && setRows([]),
      );
    };
    read();
    const off = LB.onChange(read);
    return () => {
      live = false;
      off();
    };
  }, [want]);
  return rows;
}
/** QSOs listed at most (the skimmer hears thousands an hour; the map has them all). */
const ROWS = 500;
const STAGE_TEXT: Record<Stage, string> = { calling: 'Calling', report: 'Report', roger: 'Roger', ending: 'RR73', done: 'Done' };
const STAGE_TITLE: Record<Stage, string> = {
  calling: 'A call answered (a grid sent), no report yet',
  report: 'A report sent',
  roger: 'A report rogered (R and a report)',
  ending: 'RRR or RR73 sent: as good as done',
  done: '73 sent: finished',
};
const hhmmss = (ms: number) => new Date(ms).toISOString().slice(11, 19);

/** A decoder the window can follow: an FT decoder, or a JS8, JTTY, RTTY or PSK one (in FT's shape,
 * engine/js8qsos.ts, engine/jttyqsos.ts, engine/rttyqsos.ts and engine/pskband.ts). */
interface Dec {
  kind: Exclude<W.WorkedModes, 'any'>;
  decodes: () => FtDecode[];
  /** How long back a CQ is still answered, ms. */
  cqMs: number;
  subscribe: (fn: () => void) => () => void;
}

/** A JTTY decoder's messages in FT's shape, made again only when they change. */
const jttyShaped = new WeakMap<readonly JttyMsg[], FtDecode[]>();
function jttyDecodes(i: JttyInstance): FtDecode[] {
  const msgs = i.get().msgs;
  let d = jttyShaped.get(msgs);
  if (!d) jttyShaped.set(msgs, (d = asFt(msgs)));
  return d;
}

/** An RTTY decoder's overs in FT's shape, the same way. */
const rttyShaped = new WeakMap<readonly RttyLine[], FtDecode[]>();
function rttyDecodes(i: RttyInstance): FtDecode[] {
  const lines = i.get().lines;
  let d = rttyShaped.get(lines);
  if (!d) rttyShaped.set(lines, (d = rttyAsFt(lines)));
  return d;
}

/** A JS8 decoder's messages in FT's shape, the same way. */
const js8Shaped = new WeakMap<readonly Js8Msg[], FtDecode[]>();
function js8Decodes(i: Js8Instance): FtDecode[] {
  const { msgs } = i.get();
  let d = js8Shaped.get(msgs);
  if (!d) js8Shaped.set(msgs, (d = js8AsFt(msgs)));
  return d;
}

/** The page's decoders the window can follow, by receiver: FT's, then JS8's, JTTY's, RTTY's and PSK's. */
function allDecoders(): [number, Dec][] {
  return [
    ...host.ftInstances().map(([r, i]): [number, Dec] => [r, { kind: 'ft', cqMs: Math.max(W.CQ_ANSWER_MS, D.recentMs(i.mode)), decodes: () => i.get().decodes, subscribe: i.subscribe }]),
    ...host.js8Instances().map(([r, i]): [number, Dec] => [r, { kind: 'js8', cqMs: W.CQ_ANSWER_MS, decodes: () => js8Decodes(i), subscribe: i.subscribe }]),
    ...host.jttyInstances().map(([r, i]): [number, Dec] => [r, { kind: 'jtty', cqMs: W.CQ_ANSWER_MS, decodes: () => jttyDecodes(i), subscribe: i.subscribe }]),
    ...host.rttyInstances().map(([r, i]): [number, Dec] => [r, { kind: 'rtty', cqMs: W.CQ_ANSWER_MS, decodes: () => rttyDecodes(i), subscribe: i.subscribe }]),
    ...host.pskInstances().map(([r, i]): [number, Dec] => [r, { kind: 'psk', cqMs: W.CQ_ANSWER_MS, decodes: () => i.get().overs as FtDecode[], subscribe: i.subscribe }]),
  ];
}

/** The decoders (receivers) followed: one, or all (null). */
const followed = (src: Source) => (isSkim(src) ? [] : allDecoders().filter(([r]) => src === null || r === src));

/** The followed FT decoders' decodes, in the order heard; again when any changes. (The skimmer's bands come in all at
 * once: again once a second at most.) */
function useDecodes(src: Source): FtDecode[] {
  const [tick, setTick] = useState(0);
  const skim = isSkim(src);
  useEffect(() => {
    if (skim) {
      let t = 0;
      const off = skimmer().onDecodes(() => {
        t ||= window.setTimeout(() => ((t = 0), setTick((n) => n + 1)), 1000);
      });
      return () => (off(), window.clearTimeout(t));
    }
    let offs: (() => void)[] = [];
    const watch = () => {
      for (const f of offs) f();
      offs = allDecoders().map(([, i]) => i.subscribe(() => setTick((n) => n + 1)));
      setTick((n) => n + 1);
    };
    watch();
    const offHost = host.onChange(watch);
    return () => {
      offHost();
      for (const f of offs) f();
    };
  }, [skim]);
  return useMemo(() => {
    if (isSkim(src)) {
      // (its bands' decodes come as they're done: put in the order of their periods; its own list, copied)
      return [...skimmer().ftDecodes()].sort((a, b) => a.periodMs - b.periodMs || a.id - b.id);
    }
    const ins = followed(src);
    const all = ins.flatMap(([, i]) => i.decodes());
    return all.length && ins.length > 1 ? all.sort((a, b) => a.periodMs - b.periodMs || a.id - b.id) : all;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tick, src]);
}

/** Where a call is: in its grid square (as sent, or heard before), else around its country's middle (`exact`
 * false); each call moved by its own amount so those placed alike don't sit on one another (mapplace.ts). */
export function placeOf(call: string, grid: string): { at: LatLon; exact: boolean } | null {
  const g = grid || grids.gridOf(call);
  const at = g ? toLatLon(g) : null;
  if (at) return { at: spread(call, at, g, true), exact: true };
  const e = cty.lookup(call);
  return e ? { at: spread(call, { lat: e.lat, lon: e.lon }, '', false), exact: false } : null;
}

/** A colour for an SNR (dB), in steps (the map's key). */
export const SNR_STEPS: { min: number; colour: string; text: string }[] = [
  { min: 0, colour: '#4cb860', text: '≥ 0 dB' },
  { min: -10, colour: '#c8c24a', text: '−10 to −1' },
  { min: -20, colour: '#e0913a', text: '−20 to −11' },
  { min: -Infinity, colour: '#d0453a', text: '< −20' },
];
export const snrColour = (snr: number) => SNR_STEPS.find((s) => snr >= s.min)!.colour;
/** My QSO in hand: the transmit colour (red), on every map; my own place stays pink. */
export const MINE_COLOUR = '#ff3b47';
/** A call's country, as the Worked map counts it. */
const placeForWorked: W.PlaceOf = (call) => {
  const e = cty.lookup(call);
  return e ? { name: e.name, continent: e.continent, iso2: e.iso2 } : null;
};
const STAGE_COLOUR: Record<Stage, string> = { calling: '#6aa9ff', report: '#6aa9ff', roger: '#6aa9ff', ending: '#9b8cff', done: '#7d8590' };

export function QsoWindow() {
  const [view, setView] = useState(() => P.get('ftQsoView'));
  const [span, setSpan] = useState(() => P.get('ftQsoSpan'));
  const [done, setDone] = useState(() => P.get('ftQsoDone'));
  const [labels, setLabels] = useState(() => P.get('ftQsoLabels'));
  const [whose, setWhose] = useState(() => P.get('ftQsoWhose'));
  const [place, setPlace] = useState<{ countries: string[]; continents: string[] }>({ countries: [], continents: [] });
  const ctyIn = useCtyIn();
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 5000);
    return () => window.clearInterval(t);
  }, []);
  const src = useQsoWin((s) => s.src);
  // (the receiver followed, if it's one)
  const rx = isSkim(src) ? null : src;
  const skims = isSkim(src) || skimmer().settings.on;
  const decoderList = useStore((s) => s.decoders);
  const receivers = useStore((s) => s.receivers);
  const decoderName = (r: number) => {
    const sp = decoderList[r];
    return `${sp ? D.label(sp) : 'FT8'} on ${V.letter(Object.keys(receivers).map(Number), r)}`;
  };
  const { decodes, band: picked, pick } = useBandPick(useDecodes(src));
  const { qsos: allQsos, heard: allHeard } = useMemo(() => track(decodes, Math.max(now, Date.now()), span * 60_000), [decodes, now, span]);
  // (mine: the sequencers' QSOs in hand, the logbook's)
  const me = useStation();
  // (who hears me: followed while this window is open, whatever it shows, so the Hearing map never starts empty)
  useEffect(() => hearrun.want(), []);
  const inHand = useInHand();
  // (the band: the one chosen, else the decoder's followed; '' all)
  const rr0 = rx === null ? undefined : receivers[rx];
  const band = picked || (rr0 ? LF.bandOf(vfo.rxHz(rr0.params)) : '');
  const logRows = useLogRows(whose === 'before' || whose === 'both');
  const mine = useMemo(() => {
    const t = Math.max(now, Date.now());
    const nowQ = ftqso
      .all()
      .filter(([r]) => rx === null || r === rx)
      .map(([, q]) => q.inHand)
      .filter((h): h is NonNullable<typeof h> => !!h)
      .map((h) => current(h, me.call, me.locator, decodes, t))
      .filter((q) => !picked || LF.bandOf(q.dialHz) === picked);
    // (logged: the band chosen, else one decoder's band and mode, followed; any FT QSO, all)
    const sp = rx === null ? undefined : decoderList[rx];
    const mode = (sp?.kind === 'ft' ? D.MODE_NAME[sp.opts.mode] : sp?.kind === 'js8' ? 'JS8' : sp?.kind === 'jtty' ? 'JTTY' : sp?.kind === 'rtty' ? 'RTTY' : sp?.kind === 'psk' ? D.PSK_NAME[sp.opts.mode] : '').toUpperCase();
    const before = logged(logRows, me.call, me.locator, t, span * 60_000).filter((q) => (!band || LF.bandOf(q.dialHz) === band) && (!mode || q.mode === mode));
    return { now: nowQ, before };
  }, [inHand, decodes, logRows, me.call, me.locator, now, span, rx, picked, decoderList, band]);
  const whoseQsos = useMemo(() => chosen(whose, allQsos, mine.now, mine.before), [whose, allQsos, mine]);
  // (QRZ.com's grid for the other end of mine, when neither the decodes nor the log have it)
  // (the stations I'm working now are asked about too: every map shows them)
  const inHandCalls = ftqso
    .all()
    .map(([, q]) => q.inHand)
    .filter((h): h is NonNullable<typeof h> => !!h && !h.grid && !grids.gridOf(h.call))
    .map((h) => h.call.toUpperCase());
  const askQrz = useMemo(
    () => [...new Set([...(whose === 'all' ? [] : whoseQsos).filter((q) => !q.gridB && !grids.gridOf(q.b)).map((q) => q.b), ...inHandCalls])].sort(),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [whose, whoseQsos, inHandCalls.join(' ')],
  );
  const qrzGot = useQrzGrids(askQrz);
  // (every decoder's, whatever the map's filters: the decoder followed, the band, places, CQ only)
  const working = useMemo(() => {
    const t = Math.max(now, Date.now());
    return ftqso
      .all()
      .map(([, q]) => q.inHand)
      .filter((h): h is NonNullable<typeof h> => !!h)
      .map((h) => current(h, me.call, me.locator, decodes, t))
      .map((q) => ({ ...q, gridB: gridOf(q, (c) => qrzGrids.get(c) ?? undefined) }));
  }, [inHand, decodes, me.call, me.locator, now, qrzGot]);
  // (by place: a QSO with either end there, a station heard there)
  const { qsos, heard } = useMemo(() => {
    const ok = (call: string) => placePasses(place, cty.lookup(call));
    const withGrids = whoseQsos.map((q) => (q.mine ? { ...q, gridB: gridOf(q, (c) => qrzGrids.get(c) ?? undefined) } : q));
    const mineOnly = whose !== 'all';
    return { qsos: withGrids.filter((q) => (mineOnly ? ok(q.b) : ok(q.a) || ok(q.b))), heard: allHeard.filter((h) => ok(h.call)) };
  }, [whoseQsos, allHeard, place, ctyIn, qrzGot, whose]);
  const shown = done ? qsos : qsos.filter((q) => q.stage !== 'done');
  // (worked: the logbook in use, on the band; the stations heard on it that would be new)
  const [wModes, setWModes] = useState(() => P.get('ftWorkedModes'));
  const [wCq, setWCq] = useState(() => P.get('ftWorkedCq'));
  const lookup = LB.useLog((s) => s.lookup);
  const book = LB.useLog((s) => LB.activeBook(s));
  const worked = useMemo(() => (view === 'worked' && book ? W.workedOn(lookup.idx, book.id, band, wModes, placeForWorked, grids.gridOf) : null), [view, book, lookup, band, wModes, ctyIn]);
  // (CQ only: those whose newest message is a CQ, calling now rather than in a QSO)
  const bandHeard = useMemo(() => heard.filter((h) => (!band || LF.bandOf(h.dialHz) === band) && (!wCq || /^CQ\b/.test(h.last))), [heard, band, wCq]);
  const needed = useMemo(() => (worked ? W.neededOf(bandHeard, worked, placeForWorked, grids.gridOf) : []), [worked, bandHeard]);
  // (a needed station's CQ, answerable: its newest decode a CQ of the last 2 minutes, heard by an FT decoder of this
  // page's (not the skimmer) on the band)
  const cqOf = (call: string, t: number): { rx: number; d: FtDecode } | null => {
    if (isSkim(src)) return null;
    let best: { rx: number; d: FtDecode } | null = null;
    for (const [r, inst] of followed(src)) {
      // (a JS8, JTTY, RTTY or PSK CQ isn't answered from here: its own window does)
      if (inst.kind !== 'ft') continue;
      const rr = receivers[r];
      if (band && (!rr || LF.bandOf(vfo.rxHz(rr.params)) !== band)) continue;
      const d = W.cqNow(inst.decodes(), call, t, inst.cqMs, (m) => senderOf(m).call);
      if (d && (!best || d.periodMs > best.d.periodMs)) best = { rx: r, d };
    }
    return best;
  };
  const answerable = useMemo(() => {
    const t = Math.max(now, Date.now());
    return new Set(view === 'worked' ? needed.filter((n) => cqOf(n.heard.call, t)).map((n) => n.heard.call) : []);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [view, needed, decodes, now, src, band, receivers]);
  /** A double-click on a needed station: its CQ answered, as a double-click on it in its decoder's window. */
  const answer = (call: string, mods: Mod[]): boolean => {
    const c = cqOf(call, Date.now());
    const q = c ? decwin.ftQsoOf(c.rx) : null;
    if (!c || !q) return false;
    void q.doubleClick(c.d, mods);
    return true;
  };
  // (who hears me: the band I'm on, the transmitter's, followed as it changes; or every band, or one)
  const [hearBand, setHearBand] = useState(() => P.get('hearBand'));
  const [hearColour, setHearColour] = useState(() => P.get('hearColour'));
  const [hearPaths, setHearPaths] = useState(() => P.get('hearPaths'));
  const putHearBand = (v: string) => (P.put('hearBand', v), setHearBand(v));
  const putHearColour = (v: 'snr' | 'age' | 'band') => (P.put('hearColour', v), setHearColour(v));
  const putHearPaths = (v: boolean) => (P.put('hearPaths', v), setHearPaths(v));
  // (the Worked and Hearing maps' markers animated, or still)
  // (the Heard and Hearing maps: markers, squares or a heat map)
  const [look, setLook] = useState(() => P.get('ftMapLook'));
  const putLook = (v: MapLook) => (P.put('ftMapLook', v), setLook(v));
  const [mapAnim, setMapAnim] = useState(() => P.get('ftMapAnim'));
  const putMapAnim = (v: boolean) => (P.put('ftMapAnim', v), setMapAnim(v));
  const txOn = useStore((s) => s.txRx ?? s.selectedRx);
  const bandNow = (txOn !== null && receivers[txOn] ? LF.bandOf(vfo.rxHz(receivers[txOn]!.params)) : '') || band;
  const hearShown = hearBand === 'now' ? bandNow : hearBand === 'all' ? '' : hearBand;
  const hearSpan = Math.max(span, HEAR_MIN);
  const spots = hearing.useHearing((s) => s.spots);
  const hear = useMemo(() => {
    if (view !== 'hearing') return null;
    const sinceMs = Math.max(now, Date.now()) - hearSpan * 60_000;
    // (my own reports of me left out: the skimmer's, the decoders' uploads)
    const ok = (call: string) => !hearing.isMine(call, me.call) && placePasses(place, cty.lookup(call));
    const pick = { band: hearShown, modes: wModes, sinceMs, ok };
    return { sinceMs, hearers: hearing.hearers(spots, pick), spots: hearing.chosenSpots(spots, { ...pick, band: '' }), bands: hearing.byBand(spots, { modes: wModes, sinceMs, ok }) };
  }, [view, spots, hearShown, wModes, hearSpan, now, place, ctyIn, me.call]);
  // (those I hear too, on the band shown: both ways)
  const heardHere = useMemo(() => new Map(allHeard.filter((h) => !hearShown || LF.bandOf(h.dialHz) === hearShown).map((h) => [h.call, h.best] as const)), [allHeard, hearShown]);
  const decoders = allDecoders();
  const putView = (v: 'table' | 'map' | 'heard' | 'worked' | 'hearing') => (P.put('ftQsoView', v), setView(v));
  const putWModes = (v: W.WorkedModes) => (P.put('ftWorkedModes', v), setWModes(v));
  // (following a JTTY decoder, JTTY's QSOs and spots count; an FT one, FT's; and so on: "any" is left as chosen)
  const followedKind = rx === null ? undefined : decoderList[rx]?.kind;
  useEffect(() => {
    const kind = W.WORKED_MODES.find((k) => k === followedKind);
    if (kind && wModes !== 'any' && wModes !== kind) putWModes(kind);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [followedKind]);
  const putWCq = (v: boolean) => (P.put('ftWorkedCq', v), setWCq(v));
  const putSpan = (v: number) => (P.put('ftQsoSpan', v), setSpan(v));
  const putDone = (v: boolean) => (P.put('ftQsoDone', v), setDone(v));
  const putLabels = (v: boolean) => (P.put('ftQsoLabels', v), setLabels(v));
  const putWhose = (v: Whose) => (P.put('ftQsoWhose', v), setWhose(v));

  return (
    <div className={`ftq${!mapAnim && (view === 'worked' || view === 'hearing') ? ' ftq-still' : ''}`}>
      <div className="ftq-bar">
        <div className="seg" role="radiogroup" aria-label="Show">
          {(
            [
              ['table', 'QSOs', 'The QSOs heard going on, as a table'],
              ['map', 'QSO map', 'The QSOs heard going on, on a map: each one’s great circle'],
              ['heard', 'Heard', 'The stations heard (decoded here), on a map, by SNR'],
              ['worked', 'Worked', 'What the logbook in use has worked on the band (its countries, grid squares and continents), and the stations heard now that would be new'],
              ['hearing', 'Hearing', 'Who hears me: the stations reporting my signal to PSK Reporter, live, on the band I’m on'],
            ] as const
          ).map(([k, t, title]) => (
            <button key={k} type="button" role="radio" aria-checked={view === k} className={`btn ${view === k ? 'on' : ''}`} title={title} onClick={() => putView(k)}>
              {t}
            </button>
          ))}
        </div>
        {view !== 'hearing' && (decoders.length > 1 || skims || (rx !== null && !decoders.some(([r]) => r === rx))) ? (
          <label className="ftq-field" title="Which decoder’s QSOs and stations">
            Decoder
            <select
              value={src ?? ''}
              onChange={(e) => {
                const v = e.target.value;
                useQsoWin.setState({ src: v === '' ? null : v === 'skim' ? 'skim' : Number(v) });
              }}
            >
              <option value="">{skims ? 'All decoders' : 'All'}</option>
              {decoders.map(([r]) => (
                <option key={r} value={r}>
                  {decoderName(r)}
                </option>
              ))}
              {skims && <option value="skim">Skimmer</option>}
            </select>
          </label>
        ) : null}
        {view !== 'hearing' && pick}
        {view === 'hearing' && (
          <label className="ftq-field" title="Which band’s spots: the band I’m on (it follows a band change), every band, or one">
            Band
            <select value={hearBand === 'now' || hearBand === 'all' ? hearBand : hearBand} onChange={(e) => putHearBand(e.target.value)}>
              <option value="now">{bandNow ? `On now (${bandNow.replace(/(c?m)$/, ' $1')})` : 'On now'}</option>
              <option value="all">All bands</option>
              {[...new Set([...(hear?.bands.map((b) => b[0]) ?? []), ...(hearBand !== 'now' && hearBand !== 'all' ? [hearBand] : [])])]
                .sort((a, b) => parseFloat(b) * (b.endsWith('cm') ? 0.01 : 1) - parseFloat(a) * (a.endsWith('cm') ? 0.01 : 1))
                .map((b) => (
                  <option key={b} value={b}>
                    {b.replace(/(c?m)$/, ' $1')}
                  </option>
                ))}
            </select>
          </label>
        )}
        <label className="ftq-field" title={view === 'hearing' ? `How far back to look (${HEAR_MIN} minutes at least here: receivers send their spots every few minutes)` : 'How far back to look'}>
          Last
          <select value={view === 'hearing' ? hearSpan : span} onChange={(e) => putSpan(Number(e.target.value))}>
            {SPANS.filter((m) => view !== 'hearing' || m >= HEAR_MIN).map((m) => (
              <option key={m} value={m}>
                {spanText(m)}
              </option>
            ))}
          </select>
        </label>
        {(view === 'worked' || view === 'hearing') && (
          <label className="ftq-field" title={view === 'hearing' ? 'Which modes’ spots of me count' : 'Which of the logbook’s QSOs count as worked'}>
            Count
            <select value={wModes} onChange={(e) => putWModes(e.target.value as W.WorkedModes)}>
              <option value="ft">FT8, FT4, FT2, FST4</option>
              <option value="js8">JS8</option>
              <option value="jtty">JTTY</option>
              <option value="rtty">RTTY</option>
              <option value="psk">PSK31, PSK63</option>
              <option value="any">Any mode</option>
            </select>
          </label>
        )}
        {view === 'worked' && (
          <label className="dec-check" title="Only the stations calling CQ (their newest message a CQ), not those in a QSO">
            <input type="checkbox" checked={wCq} onChange={(e) => putWCq(e.target.checked)} />
            CQ only
          </label>
        )}
        {(view === 'heard' || view === 'hearing') && (
          <div className="seg ftq-look" role="radiogroup" aria-label="Show">
            {LOOKS.map(([k, t, title]) => (
              <button key={k} type="button" role="radio" aria-checked={look === k} className={`btn ${look === k ? 'on' : ''}`} title={title} onClick={() => putLook(k)}>
                {t}
              </button>
            ))}
          </div>
        )}
        {view === 'hearing' && look === 'markers' && (
          <label className="ftq-field" title="What a receiver’s colour shows: how well it heard me (its best report), how lately, or the band">
            Colour
            <select value={hearColour} onChange={(e) => putHearColour(e.target.value as 'snr' | 'age' | 'band')}>
              <option value="snr">Signal</option>
              <option value="age">Age</option>
              <option value="band">Band</option>
            </select>
          </label>
        )}
        {view !== 'heard' && view !== 'worked' && view !== 'hearing' && (
          <label className="ftq-field" title="Whose QSOs: everyone’s heard, or only mine (the one in hand, those logged earlier)">
            Whose
            <select value={whose} onChange={(e) => putWhose(e.target.value as Whose)}>
              {WHOSE_TEXT.map(([k, t, title]) => (
                <option key={k} value={k} title={title}>
                  {t}
                </option>
              ))}
            </select>
          </label>
        )}
        <PlaceFilters f={place} onChange={setPlace} what={view === 'hearing' ? 'stations hearing me' : view === 'heard' || view === 'worked' ? 'stations' : 'QSOs with a station'} />
        {view === 'hearing' && (
          <label className="dec-check" title="A great circle from here to each station hearing me">
            <input type="checkbox" checked={hearPaths} onChange={(e) => putHearPaths(e.target.checked)} />
            Paths
          </label>
        )}
        {(view === 'worked' || view === 'hearing') && (
          <label className="dec-check" title="Markers pulse and fade, paths march: untick for still markers">
            <input type="checkbox" checked={mapAnim} onChange={(e) => putMapAnim(e.target.checked)} />
            Animate
          </label>
        )}
        {view !== 'heard' && view !== 'worked' && view !== 'hearing' && (
          <label className="dec-check" title="QSOs finished (73 sent) too">
            <input type="checkbox" checked={done} onChange={(e) => putDone(e.target.checked)} />
            Finished too
          </label>
        )}
        {view !== 'table' && (
          <label className="dec-check" title="Every call labelled on the map (else on hovering)">
            <input type="checkbox" checked={labels} onChange={(e) => putLabels(e.target.checked)} />
            Calls
          </label>
        )}
        <span className="ftq-count">{view === 'hearing' ? `${hear?.hearers.length ?? 0} hearing ${me.call || 'me'}` : view === 'worked' ? `${needed.length} new of ${bandHeard.length} ${wCq ? 'calling CQ' : 'heard'}` : view === 'heard' ? `${heard.length} stations heard` : `${shown.length} QSO${shown.length === 1 ? '' : 's'}`}</span>
      </div>
      {view !== 'hearing' && isSkim(src) && !skimmer().settings.on && <p className="dim ftq-empty">The skimmer is off (its panel turns it on): these are what it heard before.</p>}
      {view !== 'hearing' && !isSkim(src) && decoders.length === 0 && <p className="dim ftq-empty">No FT8, FT4, FT2, FST4, JS8, JTTY, RTTY or PSK decoder is running: start one from a receiver’s Decode menu.</p>}
      {view === 'hearing' ? (
        me.call ? (
          <HearingMap
            hearers={hear?.hearers ?? []}
            spots={hear?.spots ?? []}
            bands={hear?.bands ?? []}
            band={hearShown}
            bandNow={bandNow}
            pickBand={putHearBand}
            modes={wModes}
            spanMin={hearSpan}
            sinceMs={hear?.sinceMs ?? 0}
            colour={hearColour}
            paths={hearPaths}
            labels={labels}
            heardHere={heardHere}
            placeOf={placeOf}
            working={working}
            look={look}
          />
        ) : (
          <p className="dim ftq-empty">No callsign set for this session: set one (Station) to see who hears it.</p>
        )
      ) : view === 'table' ? (
        <QsoTable qsos={shown} mine={whose !== 'all'} />
      ) : view === 'worked' ? (
        <WorkedMap worked={worked} needed={needed} heard={bandHeard} band={band} modes={wModes} cqOnly={wCq} answerable={answerable} answer={answer} book={book?.name ?? ''} labels={labels} placeOf={placeOf} working={working} />
      ) : (
        <QsoMap view={view as 'map' | 'heard'} qsos={shown} heard={heard} labels={labels} working={working} look={look} />
      )}
    </div>
  );
}

export function Call({ call, heard }: { call: string; heard: boolean }) {
  const e = cty.lookup(call);
  const f = e ? cty.flag(e.iso2) : '';
  return (
    <button type="button" className={`ftq-call ${heard ? '' : 'unheard'}`} title={`${call}${e ? ` · ${e.name}` : ''}${heard ? '' : ' · not heard here (only sent to)'}${Q.windowOpen() ? ' · click: look up' : ''}`} onClick={() => Q.clicked(call)}>
      {f ? <span className="flag">{f}</span> : null}
      {call}
    </button>
  );
}

function QsoTable({ qsos, mine }: { qsos: Qso[]; mine: boolean }) {
  return (
    <div className="ftq-list">
      <table className="dec-table ftq-table">
        <thead>
          <tr>
            <th>Last</th>
            <th>Band</th>
            <th>Mode</th>
            <th className="ftq-pair" colSpan={3}>
              Stations
            </th>
            <th title="How far it has got">Stage</th>
            <th className="num" title="How long since it started, min:s">Since</th>
            <th className="num" title="Messages heard in it">Msgs</th>
            <th className="num">dB</th>
            <th className="num">Freq</th>
            <th className="dec-msg">Last message</th>
          </tr>
        </thead>
        <tbody>
          {qsos.slice(0, ROWS).map((q) => {
            const s = Math.round((q.lastMs - q.firstMs) / 1000);
            return (
              <tr key={q.key} className={`${q.stage === 'done' ? 'ftq-done' : ''} ${q.mine === 'now' ? 'ftq-mine' : ''}`}>
                <td>{hhmmss(q.lastMs)}</td>
                <td>{LF.bandOf(q.dialHz)}</td>
                <td>{q.mode ?? ''}</td>
                {/* (each call in its own column, so both line up down the table) */}
                <td className="ftq-end">
                  <Call call={q.a} heard={q.heardA} />
                </td>
                <td className="ftq-arrow">⇄</td>
                <td className="ftq-end">
                  <Call call={q.b} heard={q.heardB} />
                </td>
                <td>
                  <span className={`ftq-stage ftq-${q.stage}`} title={STAGE_TITLE[q.stage]}>
                    {STAGE_TEXT[q.stage]}
                  </span>
                </td>
                <td className="num">{`${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`}</td>
                <td className="num">{q.mine === 'before' ? '' : q.count}</td>
                <td className="num">{Number.isFinite(q.snr) ? q.snr : ''}</td>
                <td className="num">{q.freq ? Math.round(q.freq) : ''}</td>
                <td className="dec-msg">{q.last}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {qsos.length > ROWS && <p className="dim ftq-empty">{`The newest ${ROWS} of ${qsos.length.toLocaleString('en-GB')}.`}</p>}
      {!qsos.length && <p className="dim ftq-empty">{mine ? 'None of mine in this time.' : 'No QSOs heard in this time.'}</p>}
    </div>
  );
}

export function QsoMap({ view, qsos, heard, labels, working = [], look = 'markers' }: { view: 'map' | 'heard'; qsos: Qso[]; heard: Heard[]; labels: boolean; working?: Qso[]; look?: MapLook }) {
  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const layer = useRef<L.LayerGroup | null>(null);
  const me = useStation();
  const fitted = useRef('');
  const [fitNow, setFitNow] = useState(0);
  useEffect(() => {
    if (!map) return;
    layer.current = L.layerGroup().addTo(map);
    return () => void (layer.current = null);
  }, [map]);
  // (the coverage looks: each station heard at its locator, with my latest report of it)
  const cover = view === 'heard' && look !== 'markers';
  const heat = useRef(new HeatLayer());
  const cov = useMemo(() => (cover ? heard.map((h) => ({ call: h.call, grid: h.grid || grids.gridOf(h.call), snr: h.snr })) : []), [cover, heard]);
  const unplaced = useMemo(() => cov.filter((p) => !square(p.grid)).length, [cov]);
  useEffect(() => {
    const m = map;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const pts: [number, number][] = [];
    if (cover && look === 'heat') {
      if (!m.hasLayer(heat.current)) heat.current.addTo(m);
      heat.current.setPoints(cov);
    } else if (m.hasLayer(heat.current)) m.removeLayer(heat.current);
    if (cover && look === 'squares') drawSquares(g, cov, (call) => Q.clicked(call), labels);
    const tip = () => ({ permanent: labels, direction: 'top' as const, className: 'qrz-tip', offset: L.point(0, -4) });
    const dot = (at: [number, number], o: { colour: string; filled: boolean; exact: boolean; r?: number }, text: string, call?: string) => {
      const c = L.circleMarker(at, { radius: o.r ?? 5, color: o.filled ? '#0b0d0f' : o.colour, weight: o.filled ? 1.5 : 2, dashArray: o.exact ? undefined : '2 3', fillColor: o.colour, fillOpacity: o.filled ? 0.95 : 0.15 });
      c.bindTooltip(text, tip());
      if (call) c.on('click', () => Q.clicked(call));
      g.addLayer(c);
      pts.push(at);
    };
    const here = me.locator ? toLatLon(me.locator) : null;
    if (view === 'heard') {
      // the weakest first, the strongest on top
      for (const h of [...heard].sort((a, b) => a.snr - b.snr)) {
        const p = placeOf(h.call, h.grid);
        if (!p) continue;
        if (look === 'squares') {
          pts.push([p.at.lat, p.at.lon]);
          continue;
        }
        const e = cty.lookup(h.call);
        const where = h.grid || grids.gridOf(h.call) || (e ? `${e.name} (country)` : '');
        const text = labels ? h.call : `${h.call} · ${h.snr} dB (best ${h.best})${h.dbm !== undefined ? ` · ${h.dbm} dBm` : ''} · ${where} · ${LF.bandOf(h.dialHz)} · ${hhmmss(h.lastMs)}`;
        // (on the heat map, small dots where the stations are)
        if (look === 'heat') dot([p.at.lat, p.at.lon], { colour: '#ffffff', filled: true, exact: p.exact, r: 2.5 }, text, h.call);
        else dot([p.at.lat, p.at.lon], { colour: snrColour(h.snr), filled: true, exact: p.exact }, text, h.call);
      }
    } else {
      for (const q of [...qsos].reverse()) {
        // (mine: from my own locator, where I'm marked)
        const pa = q.mine && here ? { at: here, exact: true } : placeOf(q.a, q.gridA ?? '');
        const pb = placeOf(q.b, q.gridB ?? '');
        const colour = q.mine === 'now' ? MINE_COLOUR : STAGE_COLOUR[q.stage];
        const text = `${q.a} ⇄ ${q.b} · ${STAGE_TEXT[q.stage]} · ${LF.bandOf(q.dialHz)} · ${q.last}`;
        let atB: [number, number] | null = pb ? [pb.at.lat, pb.at.lon] : null;
        if (pa && pb) {
          const path = Q.greatCircle(pa.at, pb.at);
          const line = L.polyline(path, { color: colour, weight: q.stage === 'done' ? 1.5 : 2.5, opacity: q.stage === 'done' ? 0.55 : 0.9, dashArray: pa.exact && pb.exact ? undefined : '5 5' });
          line.bindTooltip(text, { sticky: true, className: 'qrz-tip' });
          g.addLayer(line);
          atB = path[path.length - 1]!;
        }
        if (pa) dot([pa.at.lat, pa.at.lon], { colour, filled: q.heardA, exact: pa.exact }, labels ? q.a : text, q.a);
        if (pb && atB) dot(atB, { colour, filled: q.heardB, exact: pb.exact }, labels ? q.b : text, q.b);
      }
    }
    // (the station I'm working: on every view; the QSO map's own drawing of it, where it has one, kept)
    drawWorking(g, working, here, placeOf, new Set(view === 'map' ? qsos.filter((q) => q.mine === 'now').map((q) => q.b) : []));
    if (here) {
      const c = L.circleMarker([here.lat, here.lon], { radius: 6, color: '#0b0d0f', weight: 2, fillColor: '#e86fb0', fillOpacity: 1 });
      c.bindTooltip(me.call || 'You', { direction: 'top', className: 'qrz-tip' });
      g.addLayer(c);
    }
    // (fitted to what's shown when the view changes, or asked; not on each update: a pan or zoom stays)
    const want = `${view}|${fitNow}`;
    if (fitted.current !== want && pts.length) {
      fitted.current = want;
      m.fitBounds(L.latLngBounds(here ? [...pts, [here.lat, here.lon]] : pts), { padding: [30, 30], maxZoom: 6 });
    } else if (fitted.current !== want && !pts.length) m.setView(here ? [here.lat, here.lon] : [30, 0], 2);
  }, [map, view, qsos, heard, labels, me.locator, me.call, fitNow, working, look, cov, cover]);

  const hereAt = useMemo(() => (me.locator ? toLatLon(me.locator) : null), [me.locator]);
  // (a station picked on the board: brought into the middle of what the board leaves open, and looked up)
  const show = (call: string) => {
    Q.clicked(call);
    const h = heard.find((x) => x.call === call);
    const p = h ? placeOf(h.call, h.grid) : null;
    if (!map || !p) return;
    const z = Math.max(map.getZoom(), 5);
    const board = box.current?.parentElement?.querySelector('.wk-board')?.getBoundingClientRect().width ?? 0;
    map.flyTo(map.unproject(map.project([p.at.lat, p.at.lon], z).add([board / 2, 0]), z), z, { duration: 0.8 });
  };

  return (
    <div className="ftq-mapwrap">
      <div ref={box} className="qrz-map ftq-map" aria-label={view === 'heard' ? 'A map of the stations heard' : 'A map of the QSOs heard'} />
      {view === 'heard' && <HeardBoard heard={heard} here={hereAt} placeOf={placeOf} show={show} />}
      <div className="ftq-key">
        {cover ? (
          <CovKey look={look} unplaced={unplaced} />
        ) : view === 'heard' ? (
          <>
            {SNR_STEPS.map((s) => (
              <span key={s.text}>
                <i style={{ background: s.colour }} />
                {s.text}
              </span>
            ))}
            {working.length > 0 && (
              <span>
                <i style={{ background: MINE_COLOUR }} />
                Working now
              </span>
            )}
          </>
        ) : (
          <>
            <span>
              <i style={{ background: MINE_COLOUR }} />
              Mine now
            </span>
            <span>
              <i style={{ background: STAGE_COLOUR.calling }} />
              Going on
            </span>
            <span>
              <i style={{ background: STAGE_COLOUR.ending }} />
              RR73 / RRR
            </span>
            <span>
              <i style={{ background: STAGE_COLOUR.done }} />
              Finished
            </span>
            <span>
              <i className="hollow" />
              Not heard here
            </span>
          </>
        )}
        {!cover && (
          <span>
            <i className="hollow dashed" />
            Placed by country (no grid heard)
          </span>
        )}
        <button type="button" className="btn" title="Fit the map to what's shown" onClick={() => setFitNow((n) => n + 1)}>
          Fit
        </button>
      </div>
    </div>
  );
}
