// SDRs plugged into the server's own USB (an SDRplay RSP, an Airspy HF+), the page's side. The server opens the
// device and runs its own receiver chain on its I/Q, so such a receiver is like the radio's (every control works);
// any number of this server's receivers share one device (its window placed to cover them). Here: a device's name and
// state in words, its controls as its kind describes them (drawn without knowing the kind), its settings read and
// written as JSON, where a new receiver on it starts, what its badge says, and what's kept of it for a reload.

import { fromBinary, toBinary } from '@bufbuild/protobuf';
import { Mode, ReceiverParamsSchema, UsbCheckStep_State as Step, UsbRxState_Phase as Phase, type ReceiverParams, type UsbDevice, type UsbRxState } from '../wire/gen/control_pb';

/** A setting's value: JSON scalars only, their types kept (a select of numbers saves numbers). */
export type Scalar = boolean | number | string;

export interface Choice {
  value: Scalar;
  label: string;
}

/** One of a device's controls, as its kind describes it: its value is `settings[id]` (absent: `default`). */
export interface Control {
  id: string;
  label: string;
  kind: 'select' | 'toggle' | 'range';
  choices: Choice[];
  min?: number;
  max?: number;
  step?: number;
  unit: string;
  default: Scalar;
  /** Shown only while control `when[0]` has the value `when[1]`. */
  when?: [string, Scalar];
  help: string;
}

/** What a device offers: its controls, where it tunes, the widest it takes at once, and a note. */
export interface Options {
  controls: Control[];
  loHz: number;
  hiHz: number;
  maxSpanHz: number;
  note: string;
}

export type Settings = Record<string, Scalar>;

const isScalar = (v: unknown): v is Scalar => typeof v === 'boolean' || typeof v === 'string' || (typeof v === 'number' && Number.isFinite(v));
const finite = (v: unknown): number | undefined => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);
const text = (v: unknown): string => (typeof v === 'string' ? v : '');

function controlOf(v: unknown): Control | null {
  if (!v || typeof v !== 'object') return null;
  const c = v as Record<string, unknown>;
  const kind = c.kind;
  if (typeof c.id !== 'string' || !c.id || (kind !== 'select' && kind !== 'toggle' && kind !== 'range')) return null;
  const choices = Array.isArray(c.choices)
    ? (c.choices as unknown[]).flatMap((x) => {
        const o = (x ?? {}) as Record<string, unknown>;
        return isScalar(o.value) ? [{ value: o.value, label: typeof o.label === 'string' ? o.label : String(o.value) }] : [];
      })
    : [];
  if (kind === 'select' && !choices.length) return null;
  const min = finite(c.min);
  const max = finite(c.max);
  const step = finite(c.step);
  const def = isScalar(c.default) ? c.default : kind === 'toggle' ? false : kind === 'select' ? choices[0]!.value : (min ?? 0);
  const w = c.when;
  const when = Array.isArray(w) && w.length === 2 && typeof w[0] === 'string' && isScalar(w[1]) ? ([w[0], w[1]] as [string, Scalar]) : undefined;
  return {
    id: c.id,
    label: typeof c.label === 'string' && c.label ? c.label : c.id,
    kind,
    choices,
    ...(min !== undefined ? { min } : {}),
    ...(max !== undefined ? { max } : {}),
    ...(step !== undefined ? { step } : {}),
    unit: text(c.unit),
    default: def,
    ...(when ? { when } : {}),
    help: text(c.help),
  };
}

/** A device's options_json, read (null: none, or not understood: an unplugged one has none). */
export function optionsOf(json: string): Options | null {
  if (!json.trim()) return null;
  let v: unknown;
  try {
    v = JSON.parse(json);
  } catch {
    return null;
  }
  if (!v || typeof v !== 'object' || Array.isArray(v)) return null;
  const o = v as Record<string, unknown>;
  const controls = Array.isArray(o.controls) ? (o.controls as unknown[]).map(controlOf).filter((c): c is Control => !!c) : [];
  return { controls, loHz: finite(o.lo_hz) ?? 0, hiHz: finite(o.hi_hz) ?? 0, maxSpanHz: finite(o.max_span_hz) ?? 0, note: text(o.note) };
}

/** A device's settings_json, read: its values by control id (anything else, or not an object: none). */
export function settingsOf(json: string): Settings {
  let v: unknown;
  try {
    v = JSON.parse(json || '{}');
  } catch {
    return {};
  }
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {};
  const out: Settings = {};
  for (const [k, x] of Object.entries(v as Record<string, unknown>)) if (isScalar(x)) out[k] = x;
  return out;
}

/** A control's value now: as set, else its default. */
export function valueOf(s: Settings, c: Control): Scalar {
  const v = s[c.id];
  return v === undefined ? c.default : v;
}

/** Whether a control is shown: always, or while the control it depends on has its value. */
export function shown(c: Control, controls: Control[], s: Settings): boolean {
  if (!c.when) return true;
  const [id, want] = c.when;
  const other = controls.find((x) => x.id === id);
  const now = other ? valueOf(s, other) : s[id];
  return now === want;
}

/** The controls shown now, in their order. */
export const shownControls = (controls: Control[], s: Settings): Control[] => controls.filter((c) => shown(c, controls, s));

/** The settings to save: every control's value now (the controls' ids only, each its own type). */
export function settingsJson(controls: Control[], s: Settings): string {
  const out: Settings = {};
  for (const c of controls) out[c.id] = valueOf(s, c);
  return JSON.stringify(out);
}

/** A range control's value from its input, held to its range and step. */
export function rangeValue(c: Control, raw: string): number {
  let v = Number(raw);
  if (!Number.isFinite(v)) v = typeof c.default === 'number' ? c.default : (c.min ?? 0);
  if (c.step && c.step > 0) v = (c.min ?? 0) + Math.round((v - (c.min ?? 0)) / c.step) * c.step;
  if (c.min !== undefined) v = Math.max(c.min, v);
  if (c.max !== undefined) v = Math.min(c.max, v);
  return Math.round(v * 1e6) / 1e6;
}

/** A choice's place among a select's choices (-1: none of them). */
export const choiceIndex = (c: Control, v: Scalar): number => c.choices.findIndex((x) => x.value === v);

/** Its name: as saved, else its model and serial (and an RSPduo's tuner). */
export function nameOf(d: Pick<UsbDevice, 'label' | 'model' | 'serial' | 'tuner'>): string {
  if (d.label.trim()) return d.label.trim();
  return defaultName(d);
}

/** Its model and serial (and an RSPduo's tuner): its name when none is saved. */
export function defaultName(d: Pick<UsbDevice, 'model' | 'serial' | 'tuner'>): string {
  return [d.model || 'USB SDR', d.serial].filter(Boolean).join(' ') + (d.tuner ? ` tuner ${d.tuner}` : '');
}

/** What it is: "SDRplay RSPduo · 223408D934 · tuner 1". */
export function modelLine(d: Pick<UsbDevice, 'kind' | 'model' | 'serial' | 'tuner'>): string {
  const maker = d.kind === 'sdrplay' ? 'SDRplay' : d.kind === 'airspyhf' && !/airspy/i.test(d.model) ? 'Airspy' : '';
  return [[maker, d.model].filter(Boolean).join(' '), d.serial, d.tuner ? `tuner ${d.tuner}` : ''].filter(Boolean).join(' · ');
}

export type DevState = 'unplugged' | 'busy' | 'ours' | 'free';

/** How it is now: unplugged, in use by another program, open here, or plugged in and free. */
export function stateOf(d: Pick<UsbDevice, 'present' | 'inUse' | 'ours'>): DevState {
  if (d.ours) return 'ours';
  if (!d.present) return 'unplugged';
  return d.inUse ? 'busy' : 'free';
}

export const STATE_TEXT: Record<DevState, string> = {
  unplugged: 'not plugged in',
  busy: 'in use by another program',
  ours: 'open here',
  free: 'plugged in',
};

/** Why a receiver can't be started on it ('' when it can). Open here already: another receiver shares it. */
export function listenReason(d: Pick<UsbDevice, 'present' | 'inUse' | 'ours'>): string {
  const s = stateOf(d);
  if (s === 'busy') return 'In use by another program: close that first';
  if (s === 'unplugged') return 'Not plugged in';
  return '';
}

/** The devices a new receiver can be started on (plugged in), free and open here first, in use elsewhere last. */
export function listable(devices: UsbDevice[]): UsbDevice[] {
  return devices.filter((d) => d.present || d.ours).sort((a, b) => Number(a.inUse && !a.ours) - Number(b.inUse && !b.ours));
}

/** A check step's state in a word. */
export const STEP_TEXT: Record<Step, string> = { [Step.OK]: 'ok', [Step.FAIL]: 'failed', [Step.SKIP]: 'skipped', [Step.WARN]: 'warning' };

/** A kind's name for its check. */
export function kindName(kind: string): string {
  return kind === 'sdrplay' ? 'SDRplay' : kind === 'airspyhf' ? 'Airspy HF+' : kind;
}

/** Where a new receiver on a device starts: the selected receiver's tuning when the device reaches it (the same
 * signal on the other antenna), else 20 m FT8's dial if it reaches that, else the middle of its range. */
export function startAt(sel: { hz: number; mode: Mode } | null, o: Options | null): { hz: number; mode: Mode; same: boolean } {
  const lo = o && o.hiHz > o.loHz ? o.loHz : 0;
  const hi = o && o.hiHz > o.loHz ? o.hiHz : Infinity;
  if (sel && sel.hz > 0 && sel.hz >= lo && sel.hz <= hi) return { hz: sel.hz, mode: sel.mode, same: true };
  if (14.074e6 >= lo && 14.074e6 <= hi) return { hz: 14.074e6, mode: Mode.USB, same: false };
  return { hz: Math.round((lo + hi) / 2), mode: Mode.USB, same: false };
}

const mhz = (hz: number) => (hz / 1e6).toFixed(3);

/** A sample rate in a few characters: "2 MS/s", "912 kS/s". */
export function rateText(rate: number): string {
  return rate >= 1e6 ? `${+(rate / 1e6).toFixed(3)} MS/s` : `${+(rate / 1e3).toFixed(1)} kS/s`;
}

/** Its window now: "14.100 MHz · 13.500–14.700 MHz · 2 MS/s" ("" before it has one). */
export function windowText(st: Pick<UsbRxState, 'centerHz' | 'rate' | 'loHz' | 'hiHz'>): string {
  if (!(st.rate > 0)) return '';
  return [`${mhz(st.centerHz)} MHz`, st.hiHz > st.loHz ? `${mhz(st.loHz)}–${mhz(st.hiHz)} MHz` : '', rateText(st.rate)].filter(Boolean).join(' · ');
}

/** Where it tunes: "0.009–260 MHz". */
export const rangeMHz = (lo: number, hi: number): string => `${+(lo / 1e6).toFixed(3)}–${+(hi / 1e6).toFixed(3)} MHz`;

/** A width: "1.18 MHz", "912 kHz". */
export const spanText = (hz: number): string => (hz >= 1e6 ? `${+(hz / 1e6).toFixed(2)} MHz` : `${+(hz / 1e3).toFixed(0)} kHz`);

/** Its gain ahead of the ADC: "32.0 dB". */
export const gainText = (db: number): string => `${db.toFixed(1)} dB`;

/** Samples lost since it opened, in words ("" for none). */
export function droppedText(n: bigint | number): string {
  const v = Number(n);
  return v > 0 ? `${v.toLocaleString('en-GB')} sample${v === 1 ? '' : 's'} dropped` : '';
}

/** How many of this server's receivers share it ("" for this one alone). */
export function sharedText(n: number): string {
  return n > 1 ? `shared by ${n} receivers on this server` : '';
}

/** Outside the device's window: why it's silent. */
export function outsideText(st: Pick<UsbRxState, 'outside' | 'message'>): string {
  return st.outside ? st.message.trim() || 'outside its window (following another receiver): silent until tuned back into it' : '';
}

/** The receiver's state in a few words, for its badge. */
export function phaseText(st: UsbRxState, now: number): string {
  switch (st.phase) {
    case Phase.CONNECTING:
      return 'opening…';
    case Phase.RETRYING: {
      const s = Math.max(0, Math.ceil((Number(st.retryMs) - now) / 1000));
      // (the countdown first: a narrow badge cuts the end off)
      return `trying again${s > 0 ? ` in ${s} s` : '…'}${st.message ? `: ${st.message}` : ''}`;
    }
    case Phase.ENDED:
      return st.message ? `ended: ${st.message}` : 'ended';
    default:
      return st.outside ? 'outside its window' : 'live';
  }
}

/** The badge's colour: live, waiting, or stopped (an overload, or outside its window, marks a live one). */
export function phaseClass(st: UsbRxState): 'ok' | 'warn' | 'wait' | 'bad' {
  switch (st.phase) {
    case Phase.LIVE:
      return st.overload || st.outside ? 'warn' : 'ok';
    case Phase.ENDED:
      return 'bad';
    default:
      return 'wait';
  }
}

/** The badge's tooltip: the device, its state, its window, gain, losses and who shares it. */
export function badgeTitle(st: UsbRxState, now: number): string {
  return [
    `USB SDR: ${st.label}`,
    phaseText(st, now),
    outsideText(st),
    windowText(st) && `Window: ${windowText(st)}`,
    st.phase === Phase.LIVE ? `Gain: ${gainText(st.gainDb)}` : '',
    st.overload ? 'Overload in the last second' : '',
    droppedText(st.dropped),
    sharedText(st.receivers),
    'Click for its details',
  ]
    .filter(Boolean)
    .join('\n');
}

/** What's kept of a receiver on a device (to come back after a reload or a reconnect): the device and every setting. */
export interface Kept {
  key: string;
  label: string;
  /** Its parameters (protobuf, base64). */
  params: string;
}

const b64 = (b: Uint8Array) => btoa(String.fromCharCode(...b));
const unb64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

export function keptOf(st: UsbRxState, params: ReceiverParams): Kept {
  return { key: st.key, label: st.label, params: b64(toBinary(ReceiverParamsSchema, params)) };
}

/** The highest any of them tunes (an RSP: 2 GHz). */
export const MAX_HZ = 2.1e9;

/** A kept receiver's parameters, if they still make sense. */
export function paramsOf(k: Kept): ReceiverParams | null {
  try {
    const p = fromBinary(ReceiverParamsSchema, unb64(k.params));
    const hz = Number(p.freqMhz ?? 0n) / 1000;
    return hz > 0 && hz <= MAX_HZ && p.mode !== undefined ? p : null;
  } catch {
    return null;
  }
}

/** A device key as the server makes them: "sdrplay:<serial>:<tuner>" or "airspyhf:<serial>". */
const KEY = /^[a-z0-9]{1,32}:[^\s]{1,200}$/;

export function cleanKept(v: unknown): Kept[] | undefined {
  if (!Array.isArray(v)) return undefined;
  const out: Kept[] = [];
  for (const x of v.slice(0, 16) as Partial<Kept>[]) {
    if (!x || typeof x !== 'object' || typeof x.params !== 'string' || !x.params || typeof x.key !== 'string' || !KEY.test(x.key)) continue;
    out.push({ key: x.key, label: typeof x.label === 'string' ? x.label.slice(0, 60) : '', params: x.params });
  }
  return out;
}
