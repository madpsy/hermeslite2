// Diversity reception from the page's side: the server lines up two radios on one clock, combines them and
// demodulates; the page sends a receiver's settings and the button presses, and shows the state the server sends
// (about five a second). Everything here is arithmetic and words for that: the settings with their defaults, the
// weight as a gain and phase or a complex number, how loud any weight would be (the pad), the weight circle's
// mapping (dragging a point to a weight by hand), the slice's spectrum, the target band dragged across it, the
// toggle's status and the window's sentences.

import { DivAlign, DivAuto, DivLock, DivPartnerState, DivRef, DivSource, type Diversity, type DiversityState, type DivPolar } from '../wire/gen/control_pb';

/** A weight as a gain (dB) and phase (degrees), and as a complex number. */
export interface Polar {
  gainDb: number;
  phaseDeg: number;
}
export interface Cx {
  re: number;
  im: number;
}

/** A receiver's diversity settings, every field there (Diversity's, the optional dwell made plain). */
export interface DivSettings {
  on: boolean;
  partnerRadioId: number;
  source: DivSource;
  auto: DivAuto;
  hold: boolean;
  manual: boolean;
  manualGainDb: number;
  manualPhaseDeg: number;
  averagingS: number;
  reference: DivRef;
  targetOn: boolean;
  targetLowHz: number;
  targetHighHz: number;
  selectMarginDb: number;
  selectHoldS: number;
  selectDwellS: number;
}

/** Combined, Peak kept adjusting, following over 0.2 s, A the reference; Select switching on a 3 dB lead held for
 * half a second, at most every 2 s. */
export const DEFAULTS: Readonly<DivSettings> = {
  on: false,
  partnerRadioId: 0,
  source: DivSource.DIV_COMBINED,
  auto: DivAuto.DIV_PEAK,
  hold: false,
  manual: false,
  manualGainDb: 0,
  manualPhaseDeg: 0,
  averagingS: 0.2,
  reference: DivRef.A,
  targetOn: false,
  targetLowHz: 0,
  targetHighHz: 0,
  selectMarginDb: 3,
  selectHoldS: 0.5,
  selectDwellS: 2,
};

/** The ranges the server takes. */
export const LIMITS = {
  averagingS: [0.1, 2],
  selectMarginDb: [0.5, 10],
  selectHoldS: [0.1, 5],
  selectDwellS: [0, 10],
  manualGainDb: [-60, 40],
} as const;

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const fin = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) ? v : d);
/** A positive value, or the default (the server reads 0 as the default). */
const pos = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) && v > 0 ? v : d);

/** An angle into (−180, 180]. */
export function wrapDeg(d: number): number {
  const x = ((((d + 180) % 360) + 360) % 360) - 180;
  return x === -180 ? 180 : x;
}

/** A receiver's settings as they stand (zeros read as the server reads them, the defaults); the defaults when it has
 * none. */
export function settingsOf(d: Partial<Diversity> | undefined | null): DivSettings {
  if (!d) return { ...DEFAULTS };
  const [glo, ghi] = LIMITS.manualGainDb;
  return {
    on: d.on === true,
    partnerRadioId: fin(d.partnerRadioId, 0),
    source: d.source ?? DEFAULTS.source,
    auto: d.auto ?? DEFAULTS.auto,
    hold: d.hold === true,
    manual: d.manual === true,
    manualGainDb: clamp(fin(d.manualGainDb, 0), glo, ghi),
    manualPhaseDeg: wrapDeg(fin(d.manualPhaseDeg, 0)),
    averagingS: clamp(pos(d.averagingS, DEFAULTS.averagingS), ...LIMITS.averagingS),
    reference: d.reference ?? DEFAULTS.reference,
    targetOn: d.targetOn === true,
    targetLowHz: Math.round(fin(d.targetLowHz, 0)),
    targetHighHz: Math.round(fin(d.targetHighHz, 0)),
    selectMarginDb: clamp(pos(d.selectMarginDb, DEFAULTS.selectMarginDb), ...LIMITS.selectMarginDb),
    selectHoldS: clamp(pos(d.selectHoldS, DEFAULTS.selectHoldS), ...LIMITS.selectHoldS),
    selectDwellS: d.selectDwellS === undefined ? DEFAULTS.selectDwellS : clamp(fin(d.selectDwellS, DEFAULTS.selectDwellS), ...LIMITS.selectDwellS),
  };
}

/** What a change sends (ReceiverParams.diversity): the whole message, the change over what the receiver has, every
 * value in range. */
export function divParams(cur: Partial<Diversity> | undefined | null, patch: Partial<DivSettings>): DivSettings {
  return settingsOf({ ...settingsOf(cur), ...patch } as Partial<Diversity>);
}

// ---------------------------------------------------------------------------------------------------------------
// The weight

export function toCx(p: Polar): Cx {
  const m = 10 ** (p.gainDb / 20);
  const a = (p.phaseDeg * Math.PI) / 180;
  return { re: m * Math.cos(a), im: m * Math.sin(a) };
}

export function toPolar(c: Cx): Polar {
  const m = Math.hypot(c.re, c.im);
  return { gainDb: m > 0 ? 20 * Math.log10(m) : -Infinity, phaseDeg: m > 0 ? wrapDeg((Math.atan2(c.im, c.re) * 180) / Math.PI) : 0 };
}

/** A weight from the wire (null: absent, or not a number). */
export function polarOf(p: DivPolar | undefined | null): Polar | null {
  return p && Number.isFinite(p.gainDb) && Number.isFinite(p.phaseDeg) ? { gainDb: p.gainDb, phaseDeg: p.phaseDeg } : null;
}

/** The passband's figures: what any weight w lets through is aa + |w|² bb + 2 Re(conj(w) ab); floor its noise. */
export interface Pad {
  aa: number;
  bb: number;
  abRe: number;
  abIm: number;
  floor: number;
}

/** The state's pad, or null while it has none (nothing measured yet). */
export function padOf(s: Pick<DiversityState, 'padAa' | 'padBb' | 'padAbRe' | 'padAbIm' | 'padFloor'> | undefined | null): Pad | null {
  if (!s) return null;
  const ok = (v: number) => Number.isFinite(v) && v > 0;
  if (!ok(s.padAa) || !ok(s.padBb) || !Number.isFinite(s.padAbRe) || !Number.isFinite(s.padAbIm)) return null;
  return { aa: s.padAa, bb: s.padBb, abRe: s.padAbRe, abIm: s.padAbIm, floor: ok(s.padFloor) ? s.padFloor : NaN };
}

/** The power weight `w` would let through. */
export function padLevel(p: Pad, w: Cx): number {
  // conj(w)·ab = (re − i·im)(abRe + i·abIm): its real part re·abRe + im·abIm
  return p.aa + (w.re * w.re + w.im * w.im) * p.bb + 2 * (w.re * p.abRe + w.im * p.abIm);
}

/** What's heard with weight `w`: the level after the output's scale (1/max(|w|, 1), so a big weight on B doesn't
 * make the output louder than B alone). */
export function padHeard(p: Pad, w: Cx): number {
  // (scaled as the output is: by B's weighted power against A's, |w|²·bb/aa, when B weighted is the louder)
  const w2 = w.re * w.re + w.im * w.im;
  return padLevel(p, w) / Math.max(p.aa > 0 ? (w2 * p.bb) / p.aa : w2, 1);
}

/** What's heard with weight `w` against A alone (dB): the pad's shading. Below 0 quieter than A (a null), above
 * louder; held at −120 dB. */
export function againstA(p: Pad, w: Cx): number {
  return 10 * Math.log10(Math.max(padHeard(p, w), 0) / p.aa || 1e-12);
}

/** The deepest one weight can go against A (dB): 1 − the passband's coherence, |ab|² / (aa·bb). */
export function wellDb(p: Pad): number {
  return 10 * Math.log10(Math.max(1 - (p.abRe * p.abRe + p.abIm * p.abIm) / (p.aa * p.bb), 1e-12));
}

/** The weight that lets through least (the null: −ab/bb). */
export function padNull(p: Pad): Cx {
  return { re: -p.abRe / p.bb, im: -p.abIm / p.bb };
}

/** The pad's colour for a level against A (dB), as RGB: a dark ground at 0 dB, glowing teal the deeper the null (full
 * at −30 dB), a dull red where it is louder than A (full at +9 dB). */
export function wellColour(db: number): [number, number, number] {
  const base = [9, 11, 19];
  const [to, u] = db < 0 ? [[40, 215, 175], Math.min(1, Math.max(0, -db / 30)) ** 0.75] : [[150, 44, 40], Math.min(1, Math.max(0, db / 9))];
  return [0, 1, 2].map((k) => Math.round(base[k]! + (to[k]! - base[k]!) * u)) as [number, number, number];
}

/** How far the weight in use is from the null: gain (dB) and phase (degrees, the short way round). */
export function toNull(nul: Polar, w: Polar): { gainDb: number; phaseDeg: number } {
  return { gainDb: nul.gainDb - w.gainDb, phaseDeg: wrapDeg(nul.phaseDeg - w.phaseDeg) };
}

// ---------------------------------------------------------------------------------------------------------------
// The weight pad: the gain outwards, linear in dB (the centre −60 dB, the edge +40: two radios can differ in scale by
// tens of dB, so B's weight can sit well off 0 dB), the phase round (0° to the right, counter-clockwise). Coordinates
// in the unit circle, y down (as drawn).

export const PLOT_DB: readonly [number, number] = [-60, 40];

/** How far out a gain is drawn (0 the centre, 1 the edge; held inside). */
export const radiusOf = (gainDb: number): number => clamp((gainDb - PLOT_DB[0]) / (PLOT_DB[1] - PLOT_DB[0]), 0, 1);
/** The gain drawn at radius r. */
export const gainAt = (r: number): number => PLOT_DB[0] + clamp(r, 0, 1) * (PLOT_DB[1] - PLOT_DB[0]);

export function plotXY(p: Polar): { x: number; y: number } {
  const r = radiusOf(Number.isFinite(p.gainDb) ? p.gainDb : PLOT_DB[0]);
  const a = (p.phaseDeg * Math.PI) / 180;
  return { x: r * Math.cos(a), y: -r * Math.sin(a) };
}

/** The weight at a point of the plot (outside it: on its edge). */
export function plotPolar(x: number, y: number): Polar {
  const r = Math.hypot(x, y);
  return { gainDb: gainAt(r), phaseDeg: r > 0 ? wrapDeg((Math.atan2(-y, x) * 180) / Math.PI) : 0 };
}

/** The plot shows the non-reference against the reference (DiversityState's weight); the manual weight is B against
 * A (Diversity's): the same with A the reference, the inverse (gain and phase negated) with B. Either way round. */
export function swapFrame(p: Polar, reference: DivRef): Polar {
  return reference === DivRef.B ? { gainDb: -p.gainDb, phaseDeg: wrapDeg(-p.phaseDeg) } : { gainDb: p.gainDb, phaseDeg: wrapDeg(p.phaseDeg) };
}

/** A point dragged to on the plot as the manual weight: gain to 0.1 dB, phase to the degree. */
export function dragToManual(x: number, y: number, reference: DivRef): { manualGainDb: number; manualPhaseDeg: number } {
  const p = swapFrame(plotPolar(x, y), reference);
  return { manualGainDb: Math.round(p.gainDb * 10) / 10, manualPhaseDeg: wrapDeg(Math.round(p.phaseDeg)) };
}

/** A key on the plot: the arrows move the weight (up/down the gain 0.5 dB, left/right the phase 2°; with Shift 3 dB
 * and 15°). Null: not one of its keys. */
export function nudge(p: Polar, key: string, big: boolean): Polar | null {
  const g = big ? 3 : 0.5;
  const ph = big ? 15 : 2;
  const [lo, hi] = LIMITS.manualGainDb;
  switch (key) {
    case 'ArrowUp':
      return { gainDb: clamp(p.gainDb + g, lo, hi), phaseDeg: p.phaseDeg };
    case 'ArrowDown':
      return { gainDb: clamp(p.gainDb - g, lo, hi), phaseDeg: p.phaseDeg };
    case 'ArrowLeft':
      return { gainDb: p.gainDb, phaseDeg: wrapDeg(p.phaseDeg + ph) };
    case 'ArrowRight':
      return { gainDb: p.gainDb, phaseDeg: wrapDeg(p.phaseDeg - ph) };
    default:
      return null;
  }
}

/** The pad's shading: n×n pixels over the plot, RGBA (transparent outside the disc), each the colour of what that
 * weight would let through against A. */
export function shade(p: Pad, n: number): Uint8ClampedArray<ArrayBuffer> {
  const out = new Uint8ClampedArray(new ArrayBuffer(n * n * 4));
  for (let j = 0; j < n; j++) {
    for (let i = 0; i < n; i++) {
      const x = ((i + 0.5) / n) * 2 - 1;
      const y = ((j + 0.5) / n) * 2 - 1;
      if (x * x + y * y > 1.0004) continue;
      const [r, g, b] = wellColour(againstA(p, toCx(plotPolar(x, y))));
      out.set([r, g, b, 255], (j * n + i) * 4);
    }
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// The slice's spectrum

/** One byte a bin: dB = min + v / 2. */
export function decodeSpec(b: Uint8Array | undefined | null, dbMin: number): Float32Array {
  const out = new Float32Array(b?.length ?? 0);
  for (let i = 0; i < out.length; i++) out[i] = dbMin + b![i]! / 2;
  return out;
}

/** The middle of bin i of n spanning lo..hi (Hz from the receiver's frequency). */
export const binHz = (i: number, n: number, lo: number, hi: number): number => lo + ((i + 0.5) * (hi - lo)) / n;

export interface Slice {
  lo: number;
  hi: number;
  a: Float32Array;
  b: Float32Array;
  out: Float32Array;
}

/** The state's spectrum, or null while it sends none. */
export function sliceOf(s: Pick<DiversityState, 'specLoHz' | 'specHiHz' | 'specDbMin' | 'specA' | 'specB' | 'specOut'> | undefined | null): Slice | null {
  if (!s || !(s.specHiHz > s.specLoHz)) return null;
  const a = decodeSpec(s.specA, s.specDbMin);
  const b = decodeSpec(s.specB, s.specDbMin);
  const out = decodeSpec(s.specOut, s.specDbMin);
  if (!a.length && !b.length && !out.length) return null;
  return { lo: s.specLoHz, hi: s.specHiHz, a, b, out };
}

/** The frequency at x across a width w showing lo..hi (held inside), and back. */
export const xToHz = (x: number, w: number, lo: number, hi: number): number => lo + clamp(w > 0 ? x / w : 0, 0, 1) * (hi - lo);
export const hzToX = (hz: number, w: number, lo: number, hi: number): number => (hi > lo ? ((hz - lo) / (hi - lo)) * w : 0);

/** A target band's narrowest (Hz): a drag shorter than this is a click. */
export const TARGET_MIN_HZ = 50;

/** A drag across the spectrum from x0 to x1 as the target band (either way; to 10 Hz), or null if it's too short. */
export function dragTarget(x0: number, x1: number, w: number, lo: number, hi: number): { targetLowHz: number; targetHighHz: number } | null {
  const f0 = Math.round(xToHz(Math.min(x0, x1), w, lo, hi) / 10) * 10;
  const f1 = Math.round(xToHz(Math.max(x0, x1), w, lo, hi) / 10) * 10;
  return f1 - f0 >= TARGET_MIN_HZ ? { targetLowHz: f0, targetHighHz: f1 } : null;
}

// ---------------------------------------------------------------------------------------------------------------
// Words

export type Tone = 'ok' | 'warn' | 'bad' | 'dim' | '';

/** The status beside the receiver's toggle: null while it's off. */
export function toggleStatus(d: Pick<DivSettings, 'on' | 'source'>, s: DiversityState | undefined | null): { text: string; tone: Tone; title: string } | null {
  if (!d.on) return null;
  if (!s) return { text: 'Starting', tone: 'dim', title: 'Diversity is starting' };
  switch (s.partner) {
    case DivPartnerState.DIV_PARTNER_NONE:
      return { text: 'No partner', tone: 'bad', title: 'No second radio is paired with this one: open the Diversity window to pair one' };
    case DivPartnerState.DIV_PARTNER_UNAVAILABLE:
      return { text: 'Unavailable', tone: 'bad', title: `${s.partnerName || 'The second radio'} isn't available${s.partnerProblem ? `: ${s.partnerProblem}` : ''}` };
    case DivPartnerState.DIV_PARTNER_STARTING:
      return { text: 'Starting', tone: 'dim', title: `Starting ${s.partnerName || 'the second radio'}` };
  }
  if (s.clockProblem) return { text: 'Clock', tone: 'bad', title: s.clockProblem };
  // (an RSPduo's two tuners: one clock by construction)
  const two = s.oneDevice ? 'the RSPduo’s two tuners' : 'the two radios';
  switch (s.lock) {
    case DivLock.LOCKED:
      return { text: 'Locked', tone: 'ok', title: s.oneDevice ? 'The RSPduo’s two tuners: one clock, the phase between them holding' : 'The two radios are on one clock' };
    case DivLock.NOT_LOCKED:
      return {
        text: 'Not locked',
        tone: d.source === DivSource.DIV_COMBINED ? 'warn' : 'dim',
        title: `The phase between ${two} turns: combining is off (A, B, Highest SNR and Stereo still work)`,
      };
    default:
      // (combining already: the radios show one clock; the phase is still being watched)
      return s.combining
        ? { text: 'On', tone: 'ok', title: s.oneDevice ? 'Combining: one RSPduo, one clock (the phase between its tuners is still being watched)' : 'Combining: the radios show they share one clock (the phase between them is still being watched)' }
        : { text: 'Checking', tone: 'dim', title: `Checking that ${two} are on one clock` };
  }
}

const num = (v: number, dp: number) => (Number.isFinite(v) ? v.toFixed(dp) : '–');

/** Null, Peak and Reset while A + B is paused (diversity on, A + B chosen, not combining): what it waits for, and
 * that a press now acts then; null while combining (or before any state). `pressed`: the last one pressed while
 * waiting. */
export function waitingText(s: DiversityState | undefined, pressed: string | null): string | null {
  if (!s || s.combining) return null;
  const why = s.clockProblem
    ? 'the radios’ clocks are checked'
    : s.align !== DivAlign.ALIGNED
      ? 'A and B are lined up'
      : s.lock === DivLock.NOT_LOCKED
        ? 'the two are back on one clock'
        : 'the two are seen on one clock';
  return pressed ? `${pressed}: done once ${why}, when A + B starts.` : `Waiting until ${why}: you hear A alone meanwhile. Null and Peak pressed now act then.`;
}

/** What combining does, in a few words. */
export function combiningText(d: Pick<DivSettings, 'auto' | 'hold' | 'manual'>): string {
  if (d.auto === DivAuto.DIV_OFF) return d.manual ? 'the weight set by hand' : 'the weight set once';
  if (d.auto === DivAuto.DIV_NULL) return d.hold ? 'Null, held' : 'Null kept adjusting (cancelling what both antennas hear)';
  return d.hold ? 'Peak, held' : 'Peak kept adjusting (the best signal)';
}

/** Highest SNR's line: who's heard, the switches, the time since the last. */
export function selectText(s: Pick<DiversityState, 'selectedB' | 'switches' | 'sinceSwitchS'>): string {
  const n = s.switches;
  const since = n > 0 && Number.isFinite(s.sinceSwitchS) ? `, the last ${fmtSince(s.sinceSwitchS)} ago` : '';
  return `Hearing ${s.selectedB ? 'B' : 'A'} now · ${n} switch${n === 1 ? '' : 'es'}${since}`;
}

export function fmtSince(s: number): string {
  if (s < 60) return `${Math.round(s)} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
  return `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`;
}

/** The output's SNR over the better single receiver's (dB; NaN when not known). */
export function improvementDb(s: Pick<DiversityState, 'snrADb' | 'snrBDb' | 'snrOutDb'>): number {
  const best = Math.max(s.snrADb, s.snrBDb);
  return Number.isFinite(best) && Number.isFinite(s.snrOutDb) ? s.snrOutDb - best : NaN;
}

export interface Line {
  text: string;
  tone: Tone;
  /** A small detail line under it. */
  detail?: string;
}

/** The receive filter pins as written (the I/O header's OC byte). */
export const pinsText = (v: number): string => `0x${(v & 0xff).toString(16).padStart(2, '0')}`;

/** The receive filters: B uses A's. Matched, or why not (boards of different kinds, B still catching up), with each
 * radio's pins as a detail. */
export function filterLine(s: Pick<DiversityState, 'filterProblem' | 'rxOcA' | 'rxOcB'>): Line {
  const detail = `Filter pins: A ${pinsText(s.rxOcA)}, B ${pinsText(s.rxOcB)}`;
  return s.filterProblem ? { text: `Filters: ${s.filterProblem}`.replace(/\.?$/, '.'), tone: 'warn', detail } : { text: 'Filters: matched (B uses A’s receive filters).', tone: 'ok', detail };
}

/** The window's status: the partner, the clocks, the lock, the alignment, what's heard and why, each a sentence. */
/** A USB SDR's receiver can run diversity: an RSPduo's tuner (its key "sdrplay:<serial>:1" or ":2"), the other
 * tuner its partner. */
export function usbPairable(key: string | undefined | null): boolean {
  return !!key && /^sdrplay:.+:[12]$/.test(key);
}

/** The RSPduo's two tuners streaming at once: what that costs, said in the panel. */
export const DUAL_TUNER_NOTE = 'Both tuners at once (dual-tuner mode): 2 MS/s each, 1.4 MHz across, so panes on either tuner are narrower.';

export function statusLines(s: DiversityState | undefined | null, d: DivSettings, names: { a: string; b: string; wired?: string }): Line[] {
  if (!d.on) return [{ text: `Diversity is off: you hear ${names.a} alone.`, tone: 'dim' }];
  if (!s) return [{ text: 'Starting…', tone: 'dim' }];
  const out: Line[] = [];
  const b = s.partnerName || names.b || 'the second radio';
  switch (s.partner) {
    case DivPartnerState.DIV_PARTNER_NONE:
      out.push({ text: 'No second radio is paired with this one. Choose one and how they share a clock (Wiring…).', tone: 'bad' });
      return out;
    case DivPartnerState.DIV_PARTNER_UNAVAILABLE:
      out.push({ text: `${b} isn't available${s.partnerProblem ? `: ${s.partnerProblem}` : ''}. You hear ${names.a} alone.`, tone: 'bad' });
      break;
    case DivPartnerState.DIV_PARTNER_STARTING:
      out.push({ text: `Starting ${b}…`, tone: 'dim' });
      break;
    default:
      out.push({ text: `Receiving on ${names.a} (A) and ${b} (B).`, tone: '' });
  }
  if (s.clockProblem) out.push({ text: `Clock: ${s.clockProblem}.`.replace(/\.\.$/, '.'), tone: 'bad' });
  if (s.oneDevice) out.push({ text: DUAL_TUNER_NOTE, tone: 'dim' });
  if (s.partner !== DivPartnerState.DIV_PARTNER_RUNNING) return out;
  // (one device's tuners: no receive filters to match)
  if (!s.oneDevice) out.push(filterLine(s));
  const combined = d.source === DivSource.DIV_COMBINED;
  switch (s.lock) {
    case DivLock.LOCKED:
      out.push({
        text: `● In step: one clock, the phase between them holding (${Math.abs(s.turnHz) >= 0.001 ? `turning ${num(Math.abs(s.turnHz), 3)} Hz, ` : ''}scatter ${num(s.scatterDeg, 0)}°).`,
        tone: 'ok',
      });
      break;
    case DivLock.NOT_LOCKED:
      out.push(
        names.wired === 'none'
          ? { text: `Not on one clock, as wired (not linked): combining can't work; A, B, Highest SNR and Stereo do.`, tone: combined ? 'warn' : 'dim' }
          : {
              text: `Not on one clock: the phase between them turns at ${num(Math.abs(s.turnHz), 2)} Hz. Check the clock cable and both radios' clock settings.`,
              tone: combined ? 'bad' : 'warn',
            },
      );
      break;
    default:
      out.push(
        s.oneDevice
          ? { text: '● One RSPduo: both tuners on its one clock; the phase between them being watched…', tone: 'ok' }
          : s.combining
            ? { text: '● One clock, as both radios show (each locked to it); the phase between them being watched…', tone: 'ok' }
            : { text: 'Checking that the two radios are on one clock…', tone: 'dim' },
      );
  }
  switch (s.align) {
    case DivAlign.ALIGNED:
      out.push(
        s.oneDevice
          ? { text: 'Lined up by the sample count the two tuners share (to the sample, nothing to search for).', tone: '' }
          : { text: `Lined up: B ${num(s.kTicks, 0)} ticks from A (residual ${num(s.residualUs, 2)} µs, scatter ±${num(s.sdUs, 2)} µs).`, tone: '' },
      );
      break;
    case DivAlign.ACQUIRING:
      out.push({ text: 'Lining A and B up…', tone: 'dim' });
      break;
    default:
      out.push({ text: 'Lining A and B up: waiting for both radios’ samples…', tone: 'dim' });
  }
  const ref = d.reference === DivRef.B ? 'B' : 'A';
  switch (d.source) {
    case DivSource.DIV_COMBINED:
      out.push(
        s.combining
          ? { text: `A + B: ${combiningText(d)}.`, tone: 'ok' }
          : { text: `A + B is paused: you hear ${ref} alone. It starts by itself once the two are in step and lined up.`, tone: s.lock === DivLock.NOT_LOCKED ? 'warn' : 'dim' },
      );
      break;
    case DivSource.DIV_A:
      out.push({ text: 'You hear A alone.', tone: '' });
      break;
    case DivSource.DIV_B:
      out.push({ text: 'You hear B alone.', tone: '' });
      break;
    case DivSource.DIV_SELECT:
      out.push({ text: `Highest SNR: ${selectText(s)}.`, tone: '' });
      break;
    case DivSource.DIV_STEREO:
      out.push({ text: 'A left · B right: each radio in one ear, your brain does the diversity.', tone: '' });
      break;
  }
  if (s.stale && combined) out.push({ text: 'The phase setting no longer applies (the receiver was retuned): press Null or Peak again, or set Keep adjusting.', tone: 'warn' });
  const late = Number(s.bLate);
  const gaps = Number(s.bGaps);
  if (late > 0 || gaps > 0) out.push({ text: `B's samples came late ${late} time${late === 1 ? '' : 's'} (A alone then) · ${gaps} gap${gaps === 1 ? '' : 's'}.`, tone: 'dim' });
  return out;
}
