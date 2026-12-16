// Signal markers: voice-width signals and lingering carriers (QRM) the server finds in each pane's spectrum, drawn on
// that pane as labels like spots (S7 amber, QRM7 red); and smart spot filtering, which dims voice spots with no
// signal marked near them, so the stations actually on the air stand out.

import type { Spot } from './spots';
import type { BandPlan } from './bandplan';
import { Mode, type SignalMarker } from '../wire/gen/control_pb';

export interface SigCfg {
  /** Markers for voice-width signals, and for carriers and wideband signals that hold (QRM). */
  signals: boolean;
  qrm: boolean;
  /** How long a marker stays unseen (s, 15..300), and how long a carrier must hold to be QRM (s, 3..30). */
  lifetimeS: number;
  qrmGateS: number;
  colours: { signals: string; qrm: string };
  /** A click on a marker tunes to the nearest step (the tuning step) rather than the marker's frequency. */
  snap: boolean;
  /** Smart spot filtering: voice spots with no signal marked near them dimmed. */
  smart: boolean;
  /** How far they're dimmed (0..100; 100 hides them), after how long (s, 0..120: the markers have time to fill), and
   * how near a marker must be (Hz, 100..5000). */
  smartOpacity: number;
  smartDelayS: number;
  smartMatchHz: number;
}

export const SIG_DEFAULTS: SigCfg = {
  signals: false,
  qrm: false,
  lifetimeS: 60,
  qrmGateS: 6,
  colours: { signals: '#ffc800', qrm: '#ff0000' },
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

/** Saved settings made whole and in range. */
export function cleanSig(v: unknown): SigCfg {
  const c = (v && typeof v === 'object' ? v : {}) as Partial<Record<keyof SigCfg, unknown>>;
  const col = (c.colours && typeof c.colours === 'object' ? c.colours : {}) as Record<string, unknown>;
  return {
    signals: c.signals === true,
    qrm: c.qrm === true,
    lifetimeS: num(c.lifetimeS, 15, 300, SIG_DEFAULTS.lifetimeS),
    qrmGateS: num(c.qrmGateS, 3, 30, SIG_DEFAULTS.qrmGateS),
    colours: { signals: colour(col.signals, SIG_DEFAULTS.colours.signals), qrm: colour(col.qrm, SIG_DEFAULTS.colours.qrm) },
    snap: c.snap === true,
    smart: c.smart === true,
    smartOpacity: num(c.smartOpacity, 0, 100, SIG_DEFAULTS.smartOpacity),
    smartDelayS: num(c.smartDelayS, 0, 120, SIG_DEFAULTS.smartDelayS),
    smartMatchHz: num(c.smartMatchHz, 100, 5000, SIG_DEFAULTS.smartMatchHz),
  };
}

/** A view's marker settings for the server: the switches, times, the band plan's phone segments and the selected
 * receiver's sideband. Smart filtering needs the voice markers, so it asks for them even with them not shown. */
export function marksParams(c: SigCfg, plan: BandPlan, mode: Mode | undefined) {
  return {
    signals: c.signals || c.smart,
    qrm: c.qrm,
    lifetimeS: c.lifetimeS,
    qrmGateS: c.qrmGateS,
    voice: plan.bands.flatMap((b) => b.segments.filter((s) => s.kind === 'phone').map((s) => ({ lowHz: s.lo, highHz: s.hi }))),
    sideband: mode === Mode.USB ? 1 : mode === Mode.LSB ? 2 : 0,
  };
}

/** The markers as labels to draw (voice ones only while shown: smart filtering may have asked for them alone). */
export function toSpots(marks: SignalMarker[], c: SigCfg, now: number): Spot[] {
  const out: Spot[] = [];
  for (const m of marks) {
    if (!m.qrm && !c.signals) continue;
    if (m.qrm && !c.qrm) continue;
    const width = Math.round(m.widthHz);
    out.push({
      source: m.qrm ? 'qrm' : 'signal',
      call: m.label,
      hz: m.hz,
      mode: m.qrm ? '' : m.usb ? 'USB' : 'LSB',
      comment: m.qrm ? `QRM, ${width} Hz wide` : m.voiceOnQrm ? `Voice on a QRM channel, ${width} Hz wide` : `Voice, ${width} Hz wide`,
      spotter: '',
      timeMs: now,
      expiresMs: now + 60_000,
      argb: 0,
    });
  }
  return out;
}

/** A marker's colour: the settings' for its kind. */
export function markColour(s: Spot, c: SigCfg): string | null {
  return s.source === 'signal' ? c.colours.signals : s.source === 'qrm' ? c.colours.qrm : null;
}

/** Modes smart filtering leaves alone: CW and digital spots are confirmed by decoders, not by a voice marker. */
const NOT_VOICE = ['CW', 'FT', 'JS8', 'PSK', 'RTTY', 'WSPR'];
/** A spot confirmed once stays bright for this long after (s). */
export const CONFIRM_GRACE_MS = 120_000;

/** Smart spot filtering: which voice spots to dim. `on` when it was turned on (the delay counts from then). */
export class Smart {
  private confirmed = new Map<string, number>();
  on = 0;

  /** The spot's opacity (1: as it is). `voice`: the voice markers' frequencies on any pane. */
  alpha(s: Spot, voice: number[], c: SigCfg, now: number): number {
    // (broadcasters too: outside the amateur bands' phone segments, where voice markers are looked for)
    if (!c.smart || s.source === 'signal' || s.source === 'qrm' || s.source === 'eibi' || now - this.on < c.smartDelayS * 1000 || !voice.length) return 1;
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

/** A click on a marker: its frequency, or the nearest tuning step's when snapping. */
export function tuneHz(hz: number, c: SigCfg, step: number): number {
  return c.snap && step > 0 ? Math.round(hz / step) * step : hz;
}
