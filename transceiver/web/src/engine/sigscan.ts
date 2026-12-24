// The radio's signal scan, as the server reports it (what its DDCs cover, about once a second): voice (single
// sideband and AM) drawn in the panes as Voice spots, QRM (carriers, wideband noise, steady signals that hold) as QRM
// markers, both like spots; the Voice scan panel's list; and smart spot filtering, which dims voice spots with no
// voice found near them, so the stations actually on the air stand out.

import type { Spot } from './spots';
import { at, type BandPlan } from './bandplan';
import { ScanSignal_Kind, type ScanSignal, type SignalScan } from '../wire/gen/control_pb';

export interface SigCfg {
  /** QRM markers: carriers, wideband noise and steady signals that hold. */
  qrm: boolean;
  /** How long a QRM mark stays once its signal has gone (s, 15..300), and how long QRM must hold to be marked (s,
   * 3..30). */
  lifetimeS: number;
  /** How long voice stays listed and marked once last heard (s, 30..300): through the other side of a QSO unheard. */
  voiceLifetimeS: number;
  qrmGateS: number;
  /** Voice shown only this far over the noise, at least (dB, 0..30), at its best in the last three minutes. */
  minSnrDb: number;
  /** Voice shown only in the band plan's phone segments (else anywhere in the amateur bands). */
  phoneOnly: boolean;
  colours: { voice: string; qrm: string };
  /** A click on a mark tunes to the nearest step (the tuning step) rather than the mark's frequency. */
  snap: boolean;
  /** Smart spot filtering: voice spots with no voice found near them dimmed. */
  smart: boolean;
  /** How far they're dimmed (0..100; 100 hides them), after how long (s, 0..120: the scan has time to fill), and
   * how near voice must be (Hz, 100..5000). */
  smartOpacity: number;
  smartDelayS: number;
  smartMatchHz: number;
}

export const SIG_DEFAULTS: SigCfg = {
  qrm: false,
  lifetimeS: 60,
  voiceLifetimeS: 180,
  qrmGateS: 6,
  minSnrDb: 10,
  phoneOnly: true,
  colours: { voice: '#ffc800', qrm: '#ff0000' },
  snap: false,
  smart: false,
  smartOpacity: 80,
  smartDelayS: 30,
  smartMatchHz: 1000,
};

const colour = (v: unknown, def: string) => (typeof v === 'string' && /^#[0-9a-f]{6}$/i.test(v) ? v.toLowerCase() : def);
const num = (v: unknown, lo: number, hi: number, def: number) => {
  const n = Math.round(Number(v));
  return Number.isFinite(n) && v !== null && v !== '' ? Math.max(lo, Math.min(hi, n)) : def;
};

/** Saved settings made whole and in range (the signal markers' saved before: their colour is Voice's). */
export function cleanSig(v: unknown): SigCfg {
  const c = (v && typeof v === 'object' ? v : {}) as Partial<Record<keyof SigCfg, unknown>>;
  const col = (c.colours && typeof c.colours === 'object' ? c.colours : {}) as Record<string, unknown>;
  return {
    qrm: c.qrm === true,
    lifetimeS: num(c.lifetimeS, 15, 300, SIG_DEFAULTS.lifetimeS),
    voiceLifetimeS: num(c.voiceLifetimeS, 30, 300, SIG_DEFAULTS.voiceLifetimeS),
    qrmGateS: num(c.qrmGateS, 3, 30, SIG_DEFAULTS.qrmGateS),
    minSnrDb: num(c.minSnrDb, 0, 30, SIG_DEFAULTS.minSnrDb),
    phoneOnly: c.phoneOnly !== false,
    colours: { voice: colour(col.voice ?? col.signals, SIG_DEFAULTS.colours.voice), qrm: colour(col.qrm, SIG_DEFAULTS.colours.qrm) },
    snap: c.snap === true,
    smart: c.smart === true,
    smartOpacity: num(c.smartOpacity, 0, 100, SIG_DEFAULTS.smartOpacity),
    smartDelayS: num(c.smartDelayS, 0, 120, SIG_DEFAULTS.smartDelayS),
    smartMatchHz: num(c.smartMatchHz, 100, 5000, SIG_DEFAULTS.smartMatchHz),
  };
}

/** The scan is wanted (asked of the server) while anything here uses it. */
export function wanted(voiceSpots: boolean, c: SigCfg, panel: boolean): boolean {
  return voiceSpots || c.qrm || c.smart || panel;
}

export const isVoice = (s: ScanSignal) => s.kind === ScanSignal_Kind.VOICE || s.kind === ScanSignal_Kind.AM;
/** Narrower than this: a carrier's or a data signal's width. */
const NARROW_HZ = 500;

/** Where voice is looked for: the band plan's amateur bands, to their edges (the server finds none outside them). */
export function scanBands(plan: BandPlan): { lowHz: number; highHz: number }[] {
  return plan.bands.map((b) => ({ lowHz: b.lo, highHz: b.hi }));
}

/** Voice as the settings show it: within the amateur bands, heard within the lifetime, over the least SNR, and only
 * in the phone segments when asked. Times are the server's (`now_ms`), so the page's clock doesn't matter. */
export function voiceShown(r: SignalScan, c: SigCfg, plan: BandPlan): ScanSignal[] {
  const now = Number(r.nowMs);
  return r.signals.filter((s) => {
    if (!isVoice(s) || now - Number(s.lastMs) > c.voiceLifetimeS * 1000 || s.snrDb < c.minSnrDb) return false;
    const w = at(plan, s.hz);
    return !!w.band && (!c.phoneOnly || w.segment?.kind === 'phone');
  });
}

/** QRM as the settings show it: held unbroken for the gate at some time, within the lifetime; a narrow one not in
 * the digital or beacon segments (data signals and beacons hold, and belong there). */
export function qrmShown(r: SignalScan, c: SigCfg, plan: BandPlan): ScanSignal[] {
  const now = Number(r.nowMs);
  return r.signals.filter((s) => {
    if (isVoice(s) || s.bestHeldMs < c.qrmGateS * 1000 || now - Number(s.lastMs) > c.lifetimeS * 1000) return false;
    const k = at(plan, s.hz).segment?.kind;
    return !(s.widthHz < NARROW_HZ && (k === 'digi' || k === 'beacon'));
  });
}

const KIND_NAME: Record<ScanSignal_Kind, string> = {
  [ScanSignal_Kind.VOICE]: 'Voice',
  [ScanSignal_Kind.AM]: 'AM',
  [ScanSignal_Kind.CARRIER]: 'Carrier',
  [ScanSignal_Kind.WIDEBAND]: 'Wideband',
  [ScanSignal_Kind.STEADY]: 'Steady signal',
};
export const kindName = (s: ScanSignal) => KIND_NAME[s.kind] ?? '?';
export const modeOf = (s: ScanSignal) => (s.kind === ScanSignal_Kind.AM ? 'AM' : s.kind === ScanSignal_Kind.VOICE ? (s.usb ? 'USB' : 'LSB') : '');

/** A width to read: 2.6 kHz, 300 Hz. */
export function widthText(hz: number): string {
  return hz >= 1000 ? `${(hz / 1000).toFixed(1)} kHz` : `${Math.round(hz / 10) * 10} Hz`;
}

/** Voice found this near a spot (a cluster's, POTA's...) is that station: its spot carries the voice mark rather than
 * a second label beside it. */
export const SAME_STATION_HZ = 1500;
/** Spots that name a station a Voice spot can stand for (not broadcasters, nor the marks themselves). */
const NAMED = new Set(['cluster', 'rbn', 'pota', 'sota', 'wwff', 'psk', 'tci', 'freedv']);

/** The marks as labels to draw: Voice spots (each with its S-meter reading) unless a spot of a named station is
 * near it, and QRM markers. `spots`: the spots drawn, for that. */
export function toSpots(r: SignalScan | null, voiceOn: boolean, c: SigCfg, plan: BandPlan, spots: Spot[], now: number): Spot[] {
  if (!r) return [];
  const out: Spot[] = [];
  if (voiceOn) {
    for (const s of voiceShown(r, c, plan)) {
      if (spots.some((p) => NAMED.has(p.source) && Math.abs(p.hz - s.hz) <= SAME_STATION_HZ)) continue;
      out.push({
        source: 'voice',
        call: `Voice ${s.label}`,
        hz: s.hz,
        mode: modeOf(s),
        comment: `${kindName(s)}${s.kind === ScanSignal_Kind.VOICE ? ` ${modeOf(s)}` : ''}, ${widthText(s.widthHz)} wide, ${Math.round(s.snrDb)} dB over the noise`,
        spotter: '',
        timeMs: now,
        expiresMs: now + c.voiceLifetimeS * 1000,
        argb: 0,
      });
    }
  }
  if (c.qrm) {
    for (const s of qrmShown(r, c, plan)) {
      out.push({
        source: 'qrm',
        call: s.label.replace(/^S/, 'QRM'),
        hz: s.hz,
        mode: '',
        comment: `QRM: ${kindName(s).toLowerCase()}, ${widthText(s.widthHz)} wide, held ${Math.round(s.bestHeldMs / 1000)} s`,
        spotter: '',
        timeMs: now,
        expiresMs: now + 60_000,
        argb: 0,
      });
    }
  }
  return out;
}

/** The spots of named stations with voice found on them (shown, as Voice spots would be): they carry the voice mark. */
export function voiceOnSpots(r: SignalScan | null, voiceOn: boolean, c: SigCfg, plan: BandPlan, spots: Spot[]): Set<Spot> {
  const out = new Set<Spot>();
  if (!r || !voiceOn) return out;
  const v = voiceShown(r, c, plan);
  for (const p of spots) if (NAMED.has(p.source) && v.some((s) => Math.abs(p.hz - s.hz) <= SAME_STATION_HZ)) out.add(p);
  return out;
}

/** A mark's colour: the settings' for its kind. */
export function markColour(s: Spot, c: SigCfg): string | null {
  return s.source === 'voice' ? c.colours.voice : s.source === 'qrm' ? c.colours.qrm : null;
}

/** Modes smart filtering leaves alone: CW and digital spots are confirmed by decoders, not by voice. */
const NOT_VOICE = ['CW', 'FT', 'FST4', 'JS8', 'PSK', 'RTTY', 'WSPR'];
/** A spot confirmed once stays bright for this long after (s). */
export const CONFIRM_GRACE_MS = 120_000;

/** Smart spot filtering: which voice spots to dim. `on` when it was turned on (the delay counts from then). */
export class Smart {
  private confirmed = new Map<string, number>();
  on = 0;

  /** The spot's opacity (1: as it is). `voice`: the voice found's frequencies. */
  alpha(s: Spot, voice: number[], c: SigCfg, now: number): number {
    // (broadcasters too: their schedule says they're on)
    if (!c.smart || s.source === 'voice' || s.source === 'qrm' || s.source === 'eibi' || now - this.on < c.smartDelayS * 1000 || !voice.length) return 1;
    const mu = s.mode.toUpperCase();
    if (NOT_VOICE.some((m) => mu.includes(m))) return 1;
    const k = `${s.call}@${Math.round(s.hz / 1000)}`;
    if (voice.some((hz) => Math.abs(s.hz - hz) <= c.smartMatchHz)) {
      this.confirmed.set(k, now);
      return 1;
    }
    if (now - (this.confirmed.get(k) ?? -Infinity) < CONFIRM_GRACE_MS) return 1;
    return 1 - c.smartOpacity / 100;
  }

  /** Forgotten: confirmations older than the grace. */
  prune(now: number): void {
    for (const [k, t] of this.confirmed) if (now - t >= CONFIRM_GRACE_MS) this.confirmed.delete(k);
  }
}

/** A click on a mark: its frequency, or the nearest tuning step's when snapping. */
export function tuneHz(hz: number, c: SigCfg, step: number): number {
  return c.snap && step > 0 ? Math.round(hz / step) * step : hz;
}

/** The amateur bands the scan doesn't cover now (no DDC on them): where the panel says to put a pane. */
export function uncovered(r: SignalScan | null, plan: BandPlan): string[] {
  const cov = r?.covered ?? [];
  return plan.bands.filter((b) => !cov.some((c) => c.lowHz < b.hi && c.highHz > b.lo)).map((b) => b.name);
}
