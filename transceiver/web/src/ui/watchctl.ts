// Notifications from what the station hears and does (engine/watch.ts's and engine/health.ts's rules): the wanted
// list, called me, the watchlist, DXpeditions, band openings, the station's health, new confirmations. `Watcher` makes
// the decisions (tests give it an environment of their own); `start` joins it to the page: the skimmer's cycles, the
// decoder windows (FT8, FT4, FST4, WSPR, FST4W, CW, RTTY, PSK, JS8), transcripts, the spots, the transmitter, the logbook. Nothing here
// transmits: a notification's buttons tune, open a window, snooze, or dismiss.

import * as cty from '../engine/cty';
import * as candidates from '../engine/candidates';
import * as host from '../engine/decoders/host';
import type { PskInstance, PskSignal } from '../engine/decoders/psk';
import { MODE_NAME, PSK_NAME } from '../engine/decoders/spec';
import * as dxped from '../engine/dxped';
import * as ftqso from '../engine/ftqso';
import * as Hx from '../engine/health';
import * as H from '../engine/hearing';
import * as hearrun from '../engine/hearrun';
import * as J8 from '../engine/js8';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as N from '../engine/notify';
import * as P from '../engine/prefs';
import { onSkimCycle, type SkimCycle } from '../engine/skim/skimmer';
import * as runs from '../engine/transcribe/runs';
import * as Wt from '../engine/watch';
import * as W from '../engine/worked';
import { useStore } from '../store';
import type { TxOver, TxStatus } from '../wire/gen/control_pb';
import * as decwin from './decwin';
import * as needctl from './needctl';
import { lookingAt } from './digictl';
import * as notifyctl from './notifyctl';
import { workedTable } from './spotsctl';
import * as sttwin from './sttwin';
import * as tune from './tunectl';

export const CAT = {
  cq: 'wanted.cq',
  heard: 'wanted.heard',
  me: 'called.me',
  watch: 'watchlist',
  dx: 'dxped',
  health: 'health',
  opening: 'opening',
  confirmed: 'confirmed',
} as const;

export function registerCategories(): void {
  N.registerCategory({ key: CAT.cq, name: 'Wanted: calling CQ', description: 'An entity on your wanted list calling CQ (Notifications → Watching)', delivery: 'auto', sound: true });
  N.registerCategory({ key: CAT.heard, name: 'Wanted: heard', description: 'An entity on your wanted list heard, not calling CQ (entries set to "heard at all")', delivery: 'toast', sound: false });
  N.registerCategory({ key: CAT.me, name: 'Called me', description: 'A station sending your call: an FT or JS8 message to you, “YOURCALL DE …” in CW, RTTY or PSK, your call said in a transcript', delivery: 'auto', sound: true });
  N.registerCategory({ key: CAT.watch, name: 'Watchlist', description: 'A call, prefix or grid square on your watchlist heard or spotted', delivery: 'toast', sound: true });
  N.registerCategory({ key: CAT.dx, name: 'DXpeditions', description: 'An announced DXpedition heard or spotted (each band and mode once a day), its last day, QRT', delivery: 'toast', sound: true });
  N.registerCategory({ key: CAT.health, name: 'Station health', description: 'TX stopped by a trip or fault, SWR rising, an amplifier fault, PA temperature, the ATU finding no match, the reference clock lost', delivery: 'auto', sound: true });
  N.registerCategory({ key: CAT.opening, name: 'Band openings', description: 'A band filling with stations from a continent, against the hour before (what this page decodes)', delivery: 'toast', sound: false });
  N.registerCategory({ key: CAT.confirmed, name: 'New confirmations', description: 'A QSL or LoTW confirmation of a slot you needed confirmed (an entity, a band, a mode)', delivery: 'toast', sound: true });
}

/** A station heard, with where Tune goes (an FT decode's dial; a CW signal's own frequency) and the spot's source. */
export interface Seen extends Wt.Heard {
  tuneHz: number;
  spotSource?: string;
  spotter?: string;
}

export interface Env {
  now(): number;
  me(): string;
  cfg(): Wt.WatchCfg;
  entity(call: string): { name: string; continent: string; iso2: string } | null;
  slot(entity: string, band: string, mode: string, hz: number): Wt.Slot;
  /** The bands the logbook has an entity on. */
  workedBands(entity: string): string[];
  /** Positive evidence that `call` hears me (my own sent-my-call evidence aside), null none or against. */
  evidence(call: string, band: string, mode: string, entity: string): Wt.HeardEvidence | null;
  /** In a QSO with `call` (an FT sequencer's in hand). */
  inQso(call: string): boolean;
  /** An FT sequencer is transmitting for itself (Enable Tx): on receiver `rx`, or on any. */
  ftAuto(rx?: number): boolean;
  /** A QSO with `call` on the band in the mode's group logged in the last 12 hours. */
  loggedRecently(call: string, band: string, mode: string, hz: number): boolean;
  keyed(): boolean;
  dx(): readonly dxped.Dxped[];
  post(n: N.NoteIn): void;
  /** Whether a notification raised once only (its category and coalesce key) has been: in the session's history, or
   *  kept as raised (so a reload, another page of the session or the history cleared doesn't raise it again). */
  raised(category: string, key: string): boolean;
  /** One raised now: kept. */
  raise(category: string, key: string): void;
  /** Told every station heard or spotted, before anything's decided of it (the Needed panel's list). */
  seen?(h: Seen, toMe: boolean): void;
}

const FAST = new Set(['FT8', 'FT4', 'FT2', 'WSPR', 'FST4', 'FST4W']);
/** A series' gap: heard again within this, it's the same alert (freshened); later, a new one. */
const gapOf = (mode: string) => (FAST.has(mode) && !mode.startsWith('FST4') ? 2 * 60_000 : 10 * 60_000);
const CALLED_QUIET_MS = 3 * 60_000;
const SENT_MS = 3600_000;
const DAY_MS = 86_400_000;

export const mhz = (hz: number) => (hz / 1e6).toFixed(3);
export const snrText = (snr: number | null) => (snr === null ? '' : ` ${snr > 0 ? '+' : snr < 0 ? '−' : ''}${Math.abs(Math.round(snr))} dB`);
const flag = (iso2: string) => (iso2 ? cty.flag(iso2) : '');
const day = (ms: number) => Math.floor(ms / DAY_MS);

export class Watcher {
  private series = new Map<string, { n: number; last: number }>();
  private snoozed = new Map<string, number>();
  private held = new Map<string, N.NoteIn>();
  private sentMe = new Map<string, number>();
  private lastTx = -Infinity;
  private wasKeyed = false;
  readonly openings = new Wt.Openings();
  private dials = new Map<string, number>();
  readonly health = new Hx.Health();

  constructor(private readonly env: Env) {}

  /** A series' coalesce key: the same while it's heard within `gap`, a new one after. */
  private seriesKey(key: string, gap: number): string {
    const now = this.env.now();
    const s = this.series.get(key);
    if (s && now - s.last <= gap) {
      s.last = now;
      return `${key}#${s.n}`;
    }
    const n = (s?.n ?? 0) + 1;
    this.series.set(key, { n, last: now });
    if (this.series.size > 5000) for (const [k, v] of this.series) if (now - v.last > DAY_MS) this.series.delete(k);
    return `${key}#${n}`;
  }

  snooze(key: string, minutes: number): void {
    this.snoozed.set(key, this.env.now() + minutes * 60_000);
  }
  private isSnoozed(key: string): boolean {
    const u = this.snoozed.get(key);
    return !!u && this.env.now() < u;
  }

  /** Posted, or held while transmitting (each series' latest; posted once the transmitter is off). */
  private send(n: N.NoteIn): void {
    if (this.env.keyed() && n.category !== CAT.health) {
      this.held.set(`${n.category}|${n.coalesce ?? n.title}`, n);
      return;
    }
    this.env.post(n);
  }

  /** The transmitter keyed or not (as it changes): held notifications out once it's off. */
  keyed(on: boolean): void {
    const now = this.env.now();
    if (on || this.wasKeyed) this.lastTx = now;
    this.wasKeyed = on;
    if (on || !this.held.size) return;
    const held = [...this.held.values()];
    this.held.clear();
    for (const n of held) if (!N.expired(n, now)) this.env.post(n);
  }

  private actions(h: Seen, snoozeKey: string, snoozeLabel: string): N.Action[] {
    const a: N.Action[] = [{ label: 'Tune', run: 'tune', args: { hz: h.tuneHz, mode: h.mode } }];
    if (h.rx !== undefined && h.source === 'decoder') a.push({ label: 'Open decoder', run: 'window.focus', args: { id: decwin.winId(h.rx) }, dismiss: false });
    a.push({ label: 'Snooze 30 min', run: 'watch.snooze', args: { key: snoozeKey, minutes: 30, label: snoozeLabel } });
    return a;
  }

  private where(h: Seen): string {
    const by = h.source === 'spot' ? ` · spotted${h.spotSource ? ` (${h.spotSource}${h.spotter ? ` by ${h.spotter}` : ''})` : ''}` : h.source === 'skimmer' ? ' · skimmer' : '';
    // (FT and WSPR by their dial, as operators name them: "14.074 FT8")
    return `${mhz(FAST.has(h.mode) ? h.tuneHz : h.hz)} ${h.mode}${snrText(h.snr)}${by}`;
  }

  /** A station heard (a decode, a CQ in CW or RTTY copy, a spot): the wanted list, the watchlist, DXpeditions. */
  heard(h: Seen): void {
    const env = this.env;
    const me = env.me();
    if (!h.call || (me && Wt.sameStation(h.call, me))) return;
    env.seen?.(h, false);
    const now = env.now();
    const cfg = env.cfg();
    const ent = env.entity(h.call);
    const qrt = h.source === 'spot' && Wt.saysQrt(h.text);
    const d = Wt.dxpedOf(h.call, env.dx(), now);
    if (d && qrt) {
      if (!this.isSnoozed(`c:${h.call}`))
        this.send({ category: CAT.dx, level: 'info', title: `${h.call} QRT`, body: `${d.entity} · spotted on ${mhz(h.hz)}${h.spotter ? ` by ${h.spotter}` : ''}${h.text ? `: “${h.text}”` : ''}`, glyph: flag(ent?.iso2 ?? ''), coalesce: `qrt:${h.call}:${day(now)}`, quiet: true });
      return;
    }
    if (qrt) return;
    let told = false;
    // the wanted list
    if (ent && (h.source !== 'spot' || cfg.wantedSpots) && cfg.wanted.length && !this.isSnoozed(`e:${ent.name}`)) {
      const slot = env.slot(ent.name, h.band, h.mode, h.hz);
      const m = Wt.matchWanted(h, cfg.wanted, {
        entity: ent,
        myContinent: env.entity(me)?.continent ?? '',
        slot,
        evidence: () => {
          const sent = this.sentMe.get(Wt.coreOf(h.call));
          if (sent !== undefined && now - sent <= SENT_MS) return { kind: 'sent', ageMs: now - sent };
          return env.evidence(h.call, h.band, h.mode, ent.name);
        },
      });
      if (m && !env.inQso(h.call) && !env.loggedRecently(h.call, h.band, h.mode, h.hz)) {
        const cq = h.cq;
        const body = [this.where(h), Wt.NEWS_TEXT[m.news], m.evidence && Wt.evidenceText(m.evidence), m.entry.note].filter(Boolean).join(' · ');
        this.send({
          category: cq ? CAT.cq : CAT.heard,
          level: m.level,
          // (a spot says it's on the air, not that it's calling CQ)
          title: `${h.call}, ${ent.name}, ${h.source === 'spot' ? `spotted on ${h.band || mhz(h.hz)}${h.mode ? ` ${h.mode}` : ''}` : cq ? `calling CQ${h.cqTo ? ` ${h.cqTo}` : ''}` : 'heard'}`,
          body,
          glyph: flag(ent.iso2) || '🎯',
          actions: this.actions(h, `e:${ent.name}`, ent.name),
          coalesce: this.seriesKey(`w:${h.call}:${h.band}:${h.mode}`, gapOf(h.mode)),
          expires: now + gapOf(h.mode),
          quiet: true,
        });
        told = true;
      }
    }
    // DXpeditions (each band and mode once a day)
    if (d && !told && !this.isSnoozed(`c:${h.call}`) && !this.isSnoozed(`e:${ent?.name ?? d.entity}`)) {
      const slot = ent ? env.slot(ent.name, h.band, h.mode, h.hz) : { worked: null, confirmed: null };
      const news = slot.worked === 'dxcc' ? 'a new one' : slot.worked === 'band' ? 'a new band' : slot.worked === 'mode' ? 'a new mode' : '';
      this.send({
        category: CAT.dx,
        level: slot.worked === 'dxcc' ? 'alarm' : news ? 'warn' : 'info',
        title: `${h.call} ${h.source === 'spot' ? 'spotted' : 'heard'} on ${h.band || mhz(h.hz)} ${h.mode}: ${ent?.name ?? d.entity}`,
        body: [this.where(h), news, `the DXpedition runs until ${new Date(d.endUnix * 1000).toISOString().slice(0, 10)}`].filter(Boolean).join(' · '),
        glyph: flag(ent?.iso2 ?? '') || '🏝',
        actions: this.actions(h, `c:${h.call}`, h.call),
        coalesce: `dx:${h.call}:${h.band}:${h.mode}:${day(now)}`,
        expires: now + gapOf(h.mode),
        quiet: true,
      });
      told = true;
    }
    // the watchlist
    if (!told && cfg.words.length && (h.source !== 'spot' || cfg.wordSpots) && !this.isSnoozed(`c:${h.call}`)) {
      const word = Wt.watchMatch(h, cfg.words);
      if (word)
        this.send({
          category: CAT.watch,
          level: 'info',
          title: `${h.call} ${h.source === 'spot' ? 'spotted' : 'heard'} on ${h.band || mhz(h.hz)} ${h.mode}`,
          body: [this.where(h), ent?.name, `watching ${word}`, h.source === 'spot' && h.text ? `“${h.text}”` : ''].filter(Boolean).join(' · '),
          glyph: flag(ent?.iso2 ?? '') || '👁',
          actions: this.actions(h, `c:${h.call}`, h.call),
          coalesce: this.seriesKey(`wl:${h.call}:${h.band}`, 30 * 60_000),
          expires: now + gapOf(h.mode),
          quiet: true,
        });
    }
  }

  /** A station sending my call (an FT message to me; "MYCALL DE CALL" in CW or RTTY). `seen`: it's in front of the
   *  operator already, so nothing's said. */
  calledMe(h: Seen, seen = false): void {
    const env = this.env;
    const now = env.now();
    this.sentMe.set(Wt.coreOf(h.call), now);
    env.seen?.(h, true);
    if (seen || this.isSnoozed(`c:${h.call}`) || env.inQso(h.call)) return;
    if (FAST.has(h.mode)) {
      // (an FT sequencer transmitting for itself answers on its own)
      if (env.ftAuto(h.source === 'decoder' ? h.rx : undefined)) return;
    } else if (now - this.lastTx < CALLED_QUIET_MS || env.keyed()) return; // (in a QSO: every over has my call)
    const ent = env.entity(h.call);
    const slot = ent ? env.slot(ent.name, h.band, h.mode, h.hz) : null;
    this.send({
      category: CAT.me,
      level: slot?.worked === 'dxcc' ? 'alarm' : 'warn',
      title: `${h.call} is calling you`,
      body: [this.where(h), ent?.name, slot && slot.worked !== 'worked' && slot.worked ? Wt.NEWS_TEXT[slot.worked] : '', `“${h.text.trim().slice(-80)}”`].filter(Boolean).join(' · '),
      glyph: flag(ent?.iso2 ?? '') || '📣',
      actions: this.actions(h, `c:${h.call}`, h.call),
      coalesce: this.seriesKey(`me:${h.call}:${h.band}`, gapOf(h.mode)),
      expires: now + gapOf(h.mode),
      quiet: true,
    });
  }

  /** A transcript's line with my call said in it. */
  saidMyCall(rx: number, hz: number, mode: string, text: string): void {
    const now = this.env.now();
    if (now - this.lastTx < CALLED_QUIET_MS || this.env.keyed() || this.isSnoozed(`said:${rx}`)) return;
    this.send({
      category: CAT.me,
      level: 'warn',
      title: `Your call heard on ${mhz(hz)} ${mode}`,
      body: `“${text.trim().slice(0, 160)}”`,
      glyph: '🗣',
      actions: [
        { label: 'Open the transcript', run: 'window.focus', args: { id: sttwin.winId(rx) }, dismiss: false },
        { label: 'Snooze 30 min', run: 'watch.snooze', args: { key: `said:${rx}`, minutes: 30, label: 'this receiver' } },
      ],
      coalesce: this.seriesKey(`said:${rx}`, 2 * 60_000),
      expires: now + 10 * 60_000,
      quiet: true,
    });
  }

  /** A decode cycle on a band (with stations or none), its dial: for openings. */
  cycle(band: string, dialHz: number, at: number): void {
    if (!band) return;
    this.openings.cycle(band, at);
    this.dials.set(band, dialHz);
  }

  /** Band openings now. */
  checkOpenings(): void {
    const now = this.env.now();
    for (const o of this.openings.check(now)) {
      const dial = this.dials.get(o.band);
      this.send({
        category: CAT.opening,
        level: 'info',
        title: `${o.band} open to ${Wt.CONTINENT_NAME[o.continent] ?? o.continent}: ${o.stations} stations in 10 min`,
        body: `${o.calls.join(', ')}${o.stations > o.calls.length ? ', …' : ''} · the hour before: ${o.before} per 10 min`,
        glyph: '📈',
        actions: dial ? [{ label: 'Tune', run: 'tune', args: { hz: dial, mode: 'FT8' } }] : [],
        coalesce: `open:${o.band}:${o.continent}:${Math.floor(now / 3600_000)}`,
        expires: now + 30 * 60_000,
      });
    }
  }

  /** Now and then: DXpeditions' last days (an entity wanted or not in the log at all), each raised once a day: not
   *  again by the next check, the list refreshed, a reload or another page of the session. */
  tick(): void {
    const env = this.env;
    const now = env.now();
    const wanted = new Set(env.cfg().wanted.filter((w) => w.on).flatMap((w) => w.entities));
    for (const d of env.dx()) {
      if (d.prefixOnly || !Wt.lastDay(d, now)) continue;
      const key = `last:${d.call}:${day(now)}`;
      if (env.raised(CAT.dx, key)) continue;
      // (the logbooks count by cty.dat's names: the call's entity, not the announcement's words)
      const name = env.entity(d.call)?.name ?? d.entity;
      const bands = env.workedBands(name);
      if (!wanted.has(name) && bands.length) continue;
      if (this.isSnoozed(`e:${name}`)) continue;
      this.send({
        category: CAT.dx,
        level: 'warn',
        title: `${d.call} (${name}) ends today`,
        body: bands.length ? `In your log on ${bands.join(', ')}${wanted.has(name) ? ' · on your wanted list' : ''}` : `${name} isn't in your log`,
        glyph: '⏳',
        coalesce: key,
        expires: now + DAY_MS,
        // (a repeat all the same, from a page racing this one: read stays read, no toast or sound)
        quiet: true,
      });
      env.raise(CAT.dx, key);
    }
    // (held ones that expired meanwhile: gone)
    for (const [k, n] of this.held) if (N.expired(n, now)) this.held.delete(k);
  }

  /** What the transmitter's status says (TxStatus). */
  txStatus(s: Hx.Status): void {
    for (const n of this.health.status(s, this.env.now())) this.healthNote(n);
  }
  /** An over ended (TxOver). */
  txOver(o: Hx.Over): void {
    for (const n of this.health.over(o, this.env.now())) this.healthNote(n);
  }
  private healthNote(n: Hx.HealthNote): void {
    this.send({ category: CAT.health, level: n.level, title: n.title, body: n.body, glyph: n.level === 'alarm' ? '⚠' : '🔧', coalesce: n.key, quiet: true });
  }

  /** The logbook's index changed: new confirmations that fill a slot. */
  logIndex(before: Wt.ConfIndex, after: Wt.ConfIndex, book: number | null, entityOf: (call: string) => string | null): void {
    if (book === null || !before.id.length) return;
    const c = Wt.newConfirmations(before, after, book, entityOf, (m) => W.logModeGroup(m));
    const n = Wt.confirmationNote(c);
    if (!n) return;
    const key = c.list.map((x) => `${x.call}${x.band}${x.mode}`).join('|');
    this.send({ category: CAT.confirmed, level: n.level === 'alarm' ? 'success' : 'info', title: n.title, body: n.body, glyph: '✅', coalesce: `conf:${key.slice(0, 200)}`, quiet: true });
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The page's

let cfgNow: Wt.WatchCfg = Wt.DEFAULT_WATCH;
const cfgSubs = new Set<() => void>();

export const cfg = (): Wt.WatchCfg => cfgNow;
export function setCfg(c: Wt.WatchCfg): void {
  cfgNow = Wt.cleanWatchCfg(c);
  P.put('watch', cfgNow);
  for (const f of [...cfgSubs]) f();
}
export function onCfg(f: () => void): () => void {
  cfgSubs.add(f);
  return () => void cfgSubs.delete(f);
}

let one: Watcher | null = null;
/** The page's watcher (null before start). */
export const watcher = (): Watcher | null => one;

const HEARS_MS = 20 * 60_000;

/** What the page knows of whether `call` hears me: its PSK Reporter report of me (any mode, the band), else a
 * reporter in its entity's; null when it's a reporter that missed my overs, or nothing is known. */
function evidenceNow(call: string, band: string, mode: string, entity: string, now: number): Wt.HeardEvidence | null {
  const direct = candidates.evidence(call, band, mode, now);
  if (direct.kind === 'not') return null;
  if (direct.kind === 'hears') return { kind: 'hears', snr: direct.snr, ageMs: direct.ageMs };
  const spots = H.useHearing.getState().spots;
  let best: H.Spot | null = null;
  for (const s of spots) if (s.band === band && now - s.tMs <= HEARS_MS && Wt.sameStation(s.rx, call) && (!best || s.tMs > best.tMs)) best = s;
  if (best) return { kind: 'hears', snr: best.snr, ageMs: Math.max(0, now - best.tMs) };
  return Wt.nearbyOf(spots, entity, band, now, HEARS_MS, (c) => cty.lookup(c)?.name ?? null);
}

function slotNow(entity: string, band: string, mode: string, hz: number): Wt.Slot {
  const t = workedTable();
  if (!t || !band) return { worked: null, confirmed: null };
  const g = W.spotModeGroup(mode === 'SSB' ? 'SSB' : mode, hz);
  return { worked: W.spotWorked(t, entity, band, g), confirmed: W.spotConfirmed(t, entity, band, g) };
}

function loggedRecently(call: string, band: string, mode: string, hz: number, now: number): boolean {
  const s = LB.useLog.getState();
  const b = LB.activeBook(s);
  if (!b) return false;
  const idx = s.lookup.idx;
  const c = call.toUpperCase();
  const g = W.spotModeGroup(mode, hz);
  for (let i = idx.id.length - 1; i >= 0; i--) {
    if ((idx.at[i] ?? 0) < now - 12 * 3600_000) break;
    if (idx.book[i] === b.id && idx.band[i] === band && Wt.sameStation(idx.call[i] ?? '', c) && W.logModeGroup(idx.mode[i] ?? '') === g) return true;
  }
  return false;
}

const pageEnv: Env = {
  seen: needctl.heard,
  now: () => Date.now(),
  me: () => hearrun.ftCall(),
  cfg: () => cfgNow,
  entity: (call) => {
    const e = cty.lookup(call);
    return e ? { name: e.name, continent: e.continent, iso2: e.iso2 } : null;
  },
  slot: slotNow,
  workedBands: (entity) => [...(workedTable()?.by.get(entity)?.keys() ?? [])].sort((a, b) => parseFloat(b) - parseFloat(a)),
  evidence: (call, band, mode, entity) => evidenceNow(call, band, mode, entity, Date.now()),
  inQso: (call) => ftqso.all().some(([, q]) => !!q.inHand && Wt.sameStation(q.inHand.call, call)),
  ftAuto: (rx) => ftqso.all().some(([r, q]) => (rx === undefined || r === rx) && q.seq.auto),
  loggedRecently: (call, band, mode, hz) => loggedRecently(call, band, mode, hz, Date.now()),
  keyed: () => !!useStore.getState().tx?.keyed,
  dx: () => dxped.feed().entries,
  post: (n) => notifyctl.post(n),
  raised: (category, key) => raisedHere(category, key),
  raise: (category, key) => raiseHere(category, key, Date.now()),
};

/** A notification raised once only: in the session's history (the server's, as every page of it has it), or kept as
 *  raised in the session's state. */
export function raisedHere(category: string, key: string): boolean {
  return N.useNotify.getState().history.some((n) => n.category === category && n.coalesce === key) || `${category}|${key}` in P.get('watchRaised');
}
export function raiseHere(category: string, key: string, now: number): void {
  P.put('watchRaised', Wt.addRaised(P.get('watchRaised'), `${category}|${key}`, now));
}

/** An FT decode as heard. */
export function ftSeen(d: { message: string; snr: number; freq: number; dialHz: number; lowConfidence: boolean; ap?: number; periodMs: number }, mode: string, source: Wt.Source, me: string, rx?: number): { seen: Seen; toMe: boolean } | null {
  const f = Wt.fromFt(d.message, me);
  if (!f) return null;
  const hz = d.dialHz + d.freq;
  const seen: Seen = { call: f.call, band: LF.bandOf(hz), mode, hz, tuneHz: d.dialHz, snr: Math.round(d.snr), at: d.periodMs, source, cq: f.cq, cqTo: f.cqTo, grid: f.grid, text: d.message, lowConfidence: d.lowConfidence || !!d.ap, ...(rx !== undefined ? { rx } : {}) };
  return { seen, toMe: f.toMe };
}

function ftCycle(w: Watcher, decodes: readonly { message: string; snr: number; freq: number; dialHz: number; lowConfidence: boolean; ap?: number; periodMs: number }[], mode: string, source: Wt.Source, dialHz: number, periodMs: number, rx?: number): void {
  const me = pageEnv.me();
  const band = LF.bandOf(dialHz);
  w.cycle(band, dialHz, periodMs);
  for (const d of decodes) {
    const x = ftSeen(d, mode, source, me, rx);
    if (!x) continue;
    const ent = x.seen.lowConfidence ? null : cty.lookup(x.seen.call);
    if (ent) w.openings.add(x.seen.band, ent.continent, x.seen.call, periodMs, x.seen.snr ?? -30);
    if (x.toMe && !x.seen.lowConfidence) w.calledMe(x.seen);
    else w.heard(x.seen);
  }
  w.checkOpenings();
}

function wsprCycle(w: Watcher, decodes: readonly { call: string; grid: string; snr: number; freqMhz: number; dialHz: number; message: string; periodMs: number }[], source: Wt.Source, rx?: number, mode = 'WSPR'): void {
  for (const d of decodes) {
    const call = d.call.replace(/[<>]/g, '');
    if (!call || call.includes('.')) continue;
    const hz = d.freqMhz * 1e6;
    w.heard({ call, band: LF.bandOf(hz), mode, hz, tuneHz: d.dialHz, snr: d.snr, at: d.periodMs, source, cq: false, cqTo: '', grid: d.grid, text: d.message, ...(rx !== undefined ? { rx } : {}) });
  }
}

/** CW, RTTY and PSK copy: each line's CQs and calls to me, once each. */
const textSeen = new Map<string, Set<string>>();
function textLines(w: Watcher, rx: number, mode: string, lines: readonly { freqHz: number; atMs: number; text: string; tx?: unknown; gen?: number; id?: number }[]): void {
  const me = pageEnv.me();
  // (the last overs; a PSK passband's signals, each its own)
  for (const l of lines[0]?.id ? lines : lines.slice(-6)) {
    if (l.tx || !l.text) continue;
    const k = l.id ? `${rx}|signal ${l.id}` : `${rx}|${l.atMs}|${l.gen ?? 0}`;
    let done = textSeen.get(k);
    if (!done) textSeen.set(k, (done = new Set()));
    const band = LF.bandOf(l.freqHz);
    const base = { band, mode, hz: l.freqHz, tuneHz: l.freqHz, snr: null, at: l.atMs, source: 'decoder' as const, rx, grid: '', text: l.text.slice(-200) };
    for (const c of Wt.textCqs(l.text)) {
      if (done.has(`cq:${c.call}`)) continue;
      done.add(`cq:${c.call}`);
      w.heard({ ...base, call: c.call, cq: true, cqTo: c.to });
    }
    for (const call of Wt.textToMe(l.text, me)) {
      if (done.has(`me:${call}`)) continue;
      done.add(`me:${call}`);
      w.calledMe({ ...base, call, cq: false, cqTo: '' });
    }
  }
  if (textSeen.size > 400) for (const k of [...textSeen.keys()].slice(0, 200)) textSeen.delete(k);
}

/** A PSK decoder's passband: every signal's copy (the one being worked is one of them), in its mode. */
const pskTold = new WeakMap<object, readonly PskSignal[]>();
export function pskLines(w: Watcher, rx: number, inst: PskInstance): void {
  const { signals } = inst.get();
  if (pskTold.get(inst) === signals) return;
  pskTold.set(inst, signals);
  const dial = tune.dialOf(rx);
  for (const s of signals) if (s.text) textLines(w, rx, PSK_NAME[s.mode], [{ freqHz: dial, atMs: s.textMs, text: s.text, id: s.id }]);
}

/** A skimmer's cycle. */
function skimCycle(w: Watcher, c: SkimCycle): void {
  if (c.mode === 'WSPR') wsprCycle(w, c.wspr, 'skimmer');
  else if (c.mode === 'JS8') {
    const band = LF.bandOf(c.dialHz);
    w.cycle(band, c.dialHz, c.periodMs);
    for (const m of c.js8 ?? []) {
      const ent = m.unsure || !J8.isCall(m.from) ? null : cty.lookup(m.from);
      if (ent) w.openings.add(band, ent.continent, m.from, m.atMs, m.snr);
      js8Message(w, undefined, m);
    }
    w.checkOpenings();
  } else ftCycle(w, c.ft, c.mode, 'skimmer', c.dialHz, c.periodMs);
}

/** A JS8 message (receiver `rx`'s decoder's; none: the skimmer's): a CQ or a heartbeat heard, or one to me. */
function js8Message(w: Watcher, rx: number | undefined, m: J8.Msg): void {
  if (m.unsure || !J8.isCall(m.from)) return;
  const x: Seen = { call: m.from, band: LF.bandOf(m.dialHz), mode: 'JS8', hz: m.dialHz + m.freq, tuneHz: m.dialHz, snr: m.snr, at: m.atMs, source: rx === undefined ? 'skimmer' : 'decoder', ...(rx === undefined ? {} : { rx }), cq: J8.isCq(m), cqTo: '', grid: m.grid, text: J8.says(m).slice(0, 200) };
  // (in the window the operator is in, it's there to see: the notice would only cover the box he types in)
  if (m.toMe) w.calledMe(x, rx !== undefined && lookingAt(rx));
  else w.heard(x);
}

const SPOT_SOURCES = new Set(['cluster', 'rbn', 'pota', 'sota', 'wwff']);
const SPOT_NAME: Record<string, string> = { cluster: 'cluster', rbn: 'RBN', pota: 'POTA', sota: 'SOTA', wwff: 'WWFF' };
const spotMode = (m: string) => (['USB', 'LSB', 'SSB', 'PHONE', 'AM', 'FM'].includes(m.toUpperCase()) ? 'SSB' : m.toUpperCase());

/** Start: from now on, until the function given is called. */
export function start(): () => void {
  registerCategories();
  cfgNow = P.get('watch');
  const w = (one = new Watcher(pageEnv));
  N.registerAction('watch.snooze', (args) => {
    const a = (args && typeof args === 'object' ? args : {}) as Record<string, unknown>;
    const min = Math.max(1, Math.min(24 * 60, Number(a.minutes) || 30));
    if (typeof a.key !== 'string') throw new Error('nothing to snooze');
    w.snooze(a.key, min);
    // (its others on screen go too: put off is put off)
    const same = (x: N.Action) => x.run === 'watch.snooze' && (x.args as { key?: unknown } | undefined)?.key === a.key;
    for (const t of N.useNotify.getState().toasts) if (t.note.actions.some(same)) N.dismissToast(t.note.id);
    N.chatter(`${typeof a.label === 'string' && a.label ? a.label : 'That'}: quiet for ${min} min`);
  });
  const offs: (() => void)[] = [];

  // the skimmer
  offs.push(onSkimCycle((c) => skimCycle(w, c)));

  // the decoder windows
  const hooked = new Map<object, () => void>();
  const hook = () => {
    const now = new Set<object>();
    for (const [rx, inst] of host.ftInstances()) {
      now.add(inst);
      if (!hooked.has(inst)) hooked.set(inst, inst.onDecodes((d, periodMs) => ftCycle(w, d, MODE_NAME[inst.mode], 'decoder', d[0]?.dialHz ?? tune.dialOf(rx), periodMs, rx)));
    }
    for (const [rx, inst] of host.wsprInstances()) {
      now.add(inst);
      if (!hooked.has(inst)) hooked.set(inst, inst.onDecodes((d) => wsprCycle(w, d, 'decoder', rx)));
    }
    for (const [rx, inst] of host.fst4wInstances()) {
      now.add(inst);
      if (!hooked.has(inst)) hooked.set(inst, inst.onDecodes((d) => wsprCycle(w, d.map((x) => ({ ...x, freqMhz: (x.dialHz + x.freq) / 1e6 })), 'decoder', rx, 'FST4W')));
    }
    for (const [rx, inst] of host.textInstances()) {
      now.add(inst);
      const mode = host.cwInstance(rx) === inst ? 'CW' : 'RTTY';
      if (!hooked.has(inst)) hooked.set(inst, inst.subscribe(() => textLines(w, rx, mode, inst.get().lines)));
    }
    for (const [rx, inst] of host.pskInstances()) {
      now.add(inst);
      if (!hooked.has(inst)) hooked.set(inst, inst.subscribe(() => pskLines(w, rx, inst)));
    }
    for (const [rx, inst] of host.js8Instances()) {
      now.add(inst);
      if (!hooked.has(inst)) hooked.set(inst, inst.onMessage((m) => js8Message(w, rx, m)));
    }
    for (const [inst, off] of hooked)
      if (!now.has(inst)) {
        off();
        hooked.delete(inst);
      }
  };
  offs.push(host.onChange(hook));
  hook();

  // transcripts
  const sttHooked = new Map<object, () => void>();
  const sttHook = () => {
    const now = new Set<object>();
    for (const [rx, t] of runs.all()) {
      now.add(t);
      if (!sttHooked.has(t))
        sttHooked.set(
          t,
          t.onSettled((lines) => {
            const me = pageEnv.me();
            for (const l of lines) if (!l.tx && Wt.saysCall(l.text, me)) w.saidMyCall(rx, tune.dialOf(rx), 'SSB', l.text);
          }),
        );
    }
    for (const [t, off] of sttHooked)
      if (!now.has(t)) {
        off();
        sttHooked.delete(t);
      }
  };
  offs.push(runs.onChange(sttHook));
  sttHook();

  // spots (new ones, not older than 10 minutes)
  const spotSeen = new Set<string>();
  const spotsIn = (list: readonly { source: string; call: string; hz: number; mode: string; comment: string; spotter: string; timeMs: number; snr?: number }[]) => {
    const now = Date.now();
    for (const s of list) {
      if (!SPOT_SOURCES.has(s.source) || now - s.timeMs > 10 * 60_000) continue;
      const k = `${s.source}|${s.call}|${s.timeMs}|${Math.round(s.hz / 100)}`;
      if (spotSeen.has(k)) continue;
      spotSeen.add(k);
      w.heard({ call: s.call.toUpperCase(), band: LF.bandOf(s.hz), mode: spotMode(s.mode), hz: s.hz, tuneHz: s.hz, snr: s.snr ?? null, at: s.timeMs, source: 'spot', cq: true, cqTo: s.source === 'pota' || s.source === 'sota' || s.source === 'wwff' ? SPOT_NAME[s.source]! : '', grid: '', text: s.comment, spotSource: SPOT_NAME[s.source] ?? s.source, spotter: s.spotter });
    }
    if (spotSeen.size > 20_000) spotSeen.clear();
  };
  offs.push(useStore.subscribe((s, p) => void (s.spots !== p.spots && spotsIn(s.spots))));

  // the transmitter
  offs.push(useStore.subscribe((s, p) => void (!!s.tx?.keyed !== !!p.tx?.keyed && w.keyed(!!s.tx?.keyed))));

  // the logbook's confirmations
  offs.push(LB.useLog.subscribe((s, p) => void (s.lookup.idx !== p.lookup.idx && w.logIndex(p.lookup.idx, s.lookup.idx, LB.activeBook(s)?.id ?? null, (c) => cty.lookup(c)?.name ?? null))));

  // who hears me, while an entry needs it
  let hearing: (() => void) | null = null;
  const hearNeed = () => {
    const need = cfgNow.wanted.some((x) => x.on && x.heardMe !== 'off');
    if (need && !hearing) hearing = hearrun.want();
    else if (!need && hearing) {
      hearing();
      hearing = null;
    }
  };
  offs.push(onCfg(hearNeed));
  hearNeed();

  // DXpeditions (the server's list) and the minute's checks; the settings as other pages of the session change them
  void dxped.refresh();
  const ivDx = window.setInterval(() => void dxped.refresh(), dxped.POLL_MS);
  const iv = window.setInterval(() => {
    const c = P.get('watch');
    if (JSON.stringify(c) !== JSON.stringify(cfgNow)) {
      cfgNow = c;
      for (const f of [...cfgSubs]) f();
    }
    w.tick();
  }, 30_000);
  return () => {
    for (const f of offs) f();
    for (const off of hooked.values()) off();
    for (const off of sttHooked.values()) off();
    hearing?.();
    window.clearInterval(ivDx);
    window.clearInterval(iv);
    one = null;
  };
}

/** From /ws/tx (ui/Transmit.tsx). */
export function txStatus(s: TxStatus): void {
  one?.txStatus({ faults: s.faults, warning: s.warning, atuBusy: s.atuBusy, atu: s.atu, atuFailed: s.atuFailed, atuSwr: s.atuSwr, amp: s.amp ? { link: s.amp.link, model: s.amp.model, fault: s.amp.fault, faultDetail: s.amp.faultDetail } : undefined });
}
export function txOver(o: TxOver): void {
  one?.txOver({ startMs: Number(o.startMs), freqHz: o.freqHz, band: o.band, mode: o.mode, result: o.result, cut: o.cut, faults: o.faults, swrAvg: o.swrAvg, swrMax: o.swrMax, peakW: o.peakW, amp: o.amp });
}

/** Whether an entity is on the wanted list (an entry switched on names it). */
export const isWanted = (entity: string, c: Wt.WatchCfg = cfgNow): boolean => c.wanted.some((w) => w.on && w.entities.includes(entity));

/** "Want this": an entity on the wanted list (an entry of its own, the defaults: calling CQ, until worked), or off it
 * again (out of every entry; an entry left naming none goes). Says which. */
export function toggleWanted(entity: string): boolean {
  if (!entity) return false;
  const c = cfgNow;
  if (isWanted(entity, c)) {
    const wanted = c.wanted.map((w) => ({ ...w, entities: w.entities.filter((e) => e !== entity) })).filter((w) => w.any || w.entities.length);
    setCfg({ ...c, wanted });
    N.chatter(`${entity} is off your wanted list`);
    return false;
  }
  setCfg({ ...c, wanted: [...c.wanted, { ...Wt.newWanted(`w${Date.now().toString(36)}`), entities: [entity] }] });
  N.chatter(`${entity} is on your wanted list: you'll hear when it calls CQ (Notifications → Watching)`);
  return true;
}
