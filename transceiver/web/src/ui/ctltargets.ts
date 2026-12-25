// What a binding does: the catalogue's entries (engine/catalogue.ts) carried out, the same for the keyboard, MIDI,
// the HID knobs, the E-Coder, the RC-28 and the TM-2, wherever the device is plugged in. HANDLERS has one handler an
// entry, each through the setter the page's own control uses (the store, the *ctl.ts modules, a panel's offer in
// ui/fnreg.ts); knob(), fader() and button() apply a mapping to it: adjust, set (with soft takeover), press, toggle,
// hold, step, set to, cycle. Anything that transmits needs a signed-in page and goes through the transmitter's own
// guards; what a control holds (PTT, a value held) is let go when it's released, its device goes, the page hides or
// its link drops, and nothing keys again by itself.

import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as Cat from '../engine/catalogue';
import { type Bound, type Choice, type Fn, type Kind } from '../engine/catalogue';
import { shuttleRate } from '../engine/controllers';
import * as T from '../engine/tuning';
import * as V from '../engine/vfos';
import * as mem from '../engine/memories';
import * as M from '../engine/cwmem';
import * as LB from '../engine/logbook';
import * as panes from '../engine/panes';
import * as C from '../engine/rxcaps';
import * as bandplan from '../engine/bandplan';
import { fromWire as notchState } from '../engine/notches';
import { GainMode, Mode, NbFill, NbKind, ReceiverParamsSchema, RxAgc, RxGainSetSchema, type ReceiverParams } from '../wire/gen/control_pb';
import { run, type ActionContext } from './actions';
import { AGCS, MODES, modeParams, passbandFor, widths } from './Receiver';
import * as decwin from './decwin';
import * as fnreg from './fnreg';
import * as notch from './notchctl';
import * as readout from './readoutctl';
import * as recctl from './recctl';
import * as spotsctl from './spotsctl';
import * as tune from './tunectl';
import * as txctl from './txctl';
import * as vfoctl from './vfoctl';
import * as xvtrctl from './xvtrctl';
import * as D from '../engine/dock';
import { closeOpenings, openOpenings } from './openctl';
import { edit, useDock } from './Dock';

let ctx: ActionContext | null = null;
/** The keyboard's action context (the band buttons' stacking, the focused pane). */
export function setContext(c: ActionContext): void {
  ctx = c;
}

/** Where a control's move goes: its receiver (a deck's, or the selected one), its device (its layer and fine
 * switch), its own id (what it holds), and what came with it. */
export interface Ctx {
  rx: number | null;
  device: string;
  key: string;
  fine: boolean;
  velocity?: number;
  /** No readout (the keyboard's repeats, a test). */
  quiet?: boolean;
}

interface H {
  get?(c: Ctx): number | undefined;
  set?(v: number, c: Ctx): void;
  /** A value chosen outright (a memory's frequency, a set-to button): where it differs from set (out of range: said). */
  to?(v: number, c: Ctx): void;
  /** A relative turn, `step` a detent (0: the handler's own), instead of get/set. */
  turn?(d: number, step: number, c: Ctx): void;
  /** The values a list-valued entry takes now (the mode's filter widths). */
  values?(c: Ctx): number[];
  on?(c: Ctx): boolean | undefined;
  setOn?(on: boolean, c: Ctx): void;
  run?(c: Ctx): void;
  choice?(c: Ctx): string | undefined;
  choose?(v: string, c: Ctx): void;
  list?(c: Ctx): Choice[];
}

const st = () => useStore.getState();
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const ids = () => Object.keys(st().receivers).map(Number);
const pOf = (c: Ctx): ReceiverParams | undefined => (c.rx !== null ? st().receivers[c.rx]?.params : undefined);
/** What the receiver's demodulator has (a demodulator elsewhere's modes, widths, AGC speeds). */
const capsOf = (c: Ctx): C.Caps => C.capsOf(c.rx !== null ? st().receivers[c.rx] : undefined);

function update(rx: number | null, p: Partial<ReceiverParams>): void {
  if (rx === null || !st().receivers[rx]) return;
  st().send({ case: 'receiverUpdate', value: { receiverId: rx, params: create(ReceiverParamsSchema, p) } } as never);
}

const mixOf = (rx: number) => st().mix[rx] ?? { level: 1, pan: 0, mute: false, solo: false };
function setMix(rx: number | null, p: Partial<ReturnType<typeof mixOf>>): void {
  if (rx === null) return;
  st().set({ mix: { ...st().mix, [rx]: { ...mixOf(rx), ...p } } });
}

/** An entry offered by a panel (ui/fnreg.ts): nothing while that panel isn't there. */
const offered = (id: string): H => ({
  get: () => fnreg.provider(id)?.get?.(),
  set: (v) => fnreg.provider(id)?.set?.(v),
  on: () => fnreg.provider(id)?.on?.(),
  setOn: (on) => fnreg.provider(id)?.setOn?.(on),
  run: () => {
    const p = fnreg.provider(id);
    if (p?.run) p.run();
    else notify(`${Cat.fnLabel(id)}: not available now`);
  },
});

const action = (id: string): H => ({ run: () => void (ctx && run(id as never, ctx)) });

const MODE_NAME = new Map(MODES.map(([m, n]) => [m, n]));
const AGC_V: Record<string, RxAgc> = { off: RxAgc.OFF, fast: RxAgc.FAST, medium: RxAgc.MEDIUM, slow: RxAgc.SLOW };
const NB_V: Record<string, NbKind> = { off: NbKind.NB_OFF, nb: NbKind.NB_GATE, nb2: NbKind.NB_FILL };
const width = (p: ReceiverParams | undefined) => (p?.highHz ?? 0) - (p?.lowHz ?? 0);

function focused(): panes.PaneSpec | undefined {
  const l = st().layout;
  return l.panes.find((p) => p.key === l.focus) ?? l.panes[0];
}
function setDisplay(p: Partial<panes.Display>): void {
  const f = focused();
  if (!f) return;
  const l = panes.setPaneDisplay(st().layout, f.key, { ...panes.cleanDisplay(f.display ?? {}), ...p });
  panes.saveLayout(l);
  st().set({ layout: l });
}
function setGeom(center: number, span: number): void {
  if (ctx?.view) ctx.view({ center, span });
}

function memories(): mem.Memory[] {
  return mem.load(localStorage);
}
function recall(m: mem.Memory, rx: number | null): void {
  if (rx === null) return;
  xvtrctl.use(m.xvtr && xvtrctl.list().some((x) => x.name === m.xvtr) ? m.xvtr : '');
  tune.jump(rx, Number(BigInt(m.freq)) / 1000, { mode: m.mode, lowHz: m.lowHz, highHz: m.highHz });
}
/** The next memory (or spot) up or down from the receiver's dial. */
function nextBy<T>(list: T[], hzOf: (x: T) => number, rx: number | null, dir: number): T | undefined {
  if (rx === null) return undefined;
  const at = tune.dialOf(rx);
  const s = [...list].sort((a, b) => hzOf(a) - hzOf(b));
  return dir > 0 ? s.find((x) => hzOf(x) > at + 5) : [...s].reverse().find((x) => hzOf(x) < at - 5);
}

const decoderMode: Record<string, string> = { ft8: 'ft8', ft4: 'ft4', ft2: 'ft2', fst4: 'fst4', wspr: 'wspr', fst4w: 'fst4w', cw: 'cw', rtty: 'rtty', psk: 'psk', jtty: 'jtty', js8: 'js8', sstv: 'sstv', packet: 'packet' };
const ftOf = (c: Ctx) => (c.rx !== null ? decwin.ftQsoOf(c.rx) : null);
function ftNeed(c: Ctx) {
  const q = ftOf(c);
  if (!q) notify('No FT8, FT4, FT2 or FST4 decoder on that receiver');
  return q;
}

/** What each layer and fine switch is now, per device. */
const layers = new Map<string, number>();
const fines = new Map<string, boolean>();
export const layerOf = (device: string) => layers.get(device) ?? 0;
export const fineOf = (device: string) => !!fines.get(device);
const devSubs = new Set<() => void>();
export function onDeviceState(f: () => void): () => void {
  devSubs.add(f);
  return () => void devSubs.delete(f);
}
const devChanged = () => devSubs.forEach((f) => f());

const W = (k: 'ctlOpen' | 'spotsOpen' | 'propOpen' | 'recOpen' | 'stationOpen' | 'bandPlanOpen' | 'pickerOpen' | 'transcriptsOpen'): H => ({
  on: () => !!st()[k],
  setOn: (on) => st().set({ [k]: on } as never),
});

/** A side panel folded to its rail (on), or expanded (off: opened too, if the Panels menu had closed it); widgets: none
 * of them open, or those that were. */
const Side = (side: 'left' | 'right'): H => ({
  on: () => D.sideAway(useDock.getState().layout, side),
  setOn: (on) => edit((l) => D.putAway(l, side, on)),
});

export const HANDLERS: Record<string, H> = {
  // Tuning
  'tune.vfo': {
    get: (c) => (c.rx !== null ? tune.dialOf(c.rx) : undefined),
    set: (v, c) => c.rx !== null && tune.tuneTo(c.rx, v),
    to: (v, c) => void (c.rx !== null && tune.jump(c.rx, v)),
    turn: (d, step, c) => {
      if (c.rx === null) return;
      if (step > 0) tune.tuneTo(c.rx, tune.dialOf(c.rx) + Math.round(d * step));
      else tune.tuneSteps(c.rx, Math.round(d) || Math.sign(d));
    },
  },
  'tune.shuttle': {},
  'tune.up': action('tune.up'),
  'tune.down': action('tune.down'),
  'tune.up10': action('tune.up10'),
  'tune.down10': action('tune.down10'),
  'tune.step': {
    get: (c) => T.stepFor(st().steps, pOf(c)?.mode),
    set: (v, c) => {
      const steps = T.withStep(st().steps, pOf(c)?.mode, v);
      T.saveSteps(steps);
      st().set({ steps });
    },
  },
  'step.up': action('step.up'),
  'step.down': action('step.down'),
  band: {
    list: () => [...st().bandPlan.bands].sort((a, b) => a.lo - b.lo).map((b) => ({ v: b.name, label: b.name })),
    choice: (c) => (c.rx !== null ? bandplan.at(st().bandPlan, tune.dialOf(c.rx)).band?.name : undefined),
    choose: (v) => ctx?.goBand?.(v),
    turn: (d) => ctx?.band(Math.sign(d)),
  },
  'band.up': action('band.up'),
  'band.down': action('band.down'),
  'bm.add': action('bm.add'),
  'bm.next': action('bm.next'),
  'bm.prev': action('bm.prev'),
  'bm.open': action('bm.open'),
  'rx.rit': {
    get: (c) => pOf(c)?.rit?.hz ?? 0,
    set: (v, c) => update(c.rx, { rit: { on: true, hz: Math.round(v) } as never }),
  },
  'rit.toggle': {
    on: (c) => !!pOf(c)?.rit?.on,
    setOn: (on, c) => update(c.rx, { rit: { on, hz: pOf(c)?.rit?.hz ?? 0 } as never }),
  },
  'rit.clear': { run: (c) => update(c.rx, { rit: { on: !!pOf(c)?.rit?.on, hz: 0 } as never }) },
  'tx.xit': { get: () => txctl.get()?.xitHz() ?? 0, set: (v) => txctl.get()?.setXitHz(Math.round(v)) },
  'xit.toggle': offered('xit.toggle'),
  'xit.clear': { run: () => txctl.get()?.setXitHz(0) },
  'rx.lock': {
    on: (c) => c.rx !== null && !!st().locked[c.rx],
    setOn: (on, c) => {
      if (c.rx === null) return;
      const next = { ...st().locked };
      if (on) next[c.rx] = true;
      else delete next[c.rx];
      st().set({ locked: next });
    },
  },
  'cw.zero': action('cw.zero'),
  split: { on: () => vfoctl.splitOn(), setOn: (on) => vfoctl.split(on) },
  'tx.pin': {
    on: (c) => c.rx !== null && vfoctl.txLocked() === c.rx,
    setOn: (on, c) => {
      if (on) vfoctl.lockTx(c.rx);
      else if (c.rx !== null && vfoctl.txLocked() === c.rx) vfoctl.lockTx(null);
    },
  },
  'tx.splitup': offered('tx.splitup'),
  'vfo.new': action('vfo.new'),
  'vfo.swap': action('vfo.swap'),
  'vfo.copy': action('vfo.copy'),
  'vfo.track': { on: () => st().track !== null, setOn: (on) => void vfoctl.track(on) },
  // Receive
  ...Object.fromEntries([1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => [`rx.${n}`, action(`rx.${n}`)])),
  'rx.select': {
    list: () => V.order(ids()).map((id) => ({ v: String(id), label: V.letter(ids(), id) })),
    choice: () => (st().selectedRx === null ? undefined : String(st().selectedRx)),
    choose: (v) => st().receivers[Number(v)] && st().set({ selectedRx: Number(v) }),
  },
  'rx.mode': {
    choice: (c) => MODE_NAME.get(pOf(c)?.mode ?? Mode.USB),
    choose: (v, c) => {
      const m = MODES.find(([, n]) => n === v)?.[0];
      if (m !== undefined && C.hasMode(capsOf(c), m)) update(c.rx, modeParams(m, width(pOf(c)), capsOf(c).maxWidthHz));
    },
  },
  'mode.next': action('mode.next'),
  'mode.prev': action('mode.prev'),
  'rx.width': {
    get: (c) => width(pOf(c)),
    values: (c) => widths(pOf(c)?.mode ?? Mode.USB, capsOf(c).maxWidthHz),
    set: (v, c) => {
      const [lowHz, highHz] = passbandFor(pOf(c)?.mode ?? Mode.USB, v);
      update(c.rx, { lowHz, highHz });
    },
  },
  'filter.wider': action('filter.wider'),
  'filter.narrower': action('filter.narrower'),
  'rx.shift': {
    get: (c) => {
      const p = pOf(c);
      if (!p) return undefined;
      const [lo, hi] = passbandFor(p.mode ?? Mode.USB, width(p));
      return ((p.lowHz ?? 0) + (p.highHz ?? 0)) / 2 - (lo + hi) / 2;
    },
    set: (v, c) => {
      const p = pOf(c);
      if (!p) return;
      const w = width(p);
      const [lo, hi] = passbandFor(p.mode ?? Mode.USB, w);
      const mid = (lo + hi) / 2 + Math.round(v);
      update(c.rx, { lowHz: Math.round(mid - w / 2), highHz: Math.round(mid + w / 2) });
    },
  },
  'rx.low': {
    get: (c) => pOf(c)?.lowHz,
    set: (v, c) => {
      const p = pOf(c);
      if (p) update(c.rx, { lowHz: Math.round(Math.min(v, (p.highHz ?? 0) - 50)), highHz: p.highHz });
    },
  },
  'rx.high': {
    get: (c) => pOf(c)?.highHz,
    set: (v, c) => {
      const p = pOf(c);
      if (p) update(c.rx, { lowHz: p.lowHz, highHz: Math.round(Math.max(v, (p.lowHz ?? 0) + 50)) });
    },
  },
  'rx.agc': {
    choice: (c) => Object.entries(AGC_V).find(([, a]) => a === pOf(c)?.agc?.speed)?.[0],
    choose: (v, c) => AGC_V[v] !== undefined && C.hasAgc(capsOf(c), AGC_V[v]) && update(c.rx, { agc: { speed: AGC_V[v], gainDb: pOf(c)?.agc?.gainDb } as never }),
  },
  'agc.next': action('agc.next'),
  'rx.rfgain': {
    get: () => st().rxGain?.gainDb,
    set: (v) => st().send({ case: 'rxGainSet', value: create(RxGainSetSchema, { mode: GainMode.MANUAL, gainDb: Math.round(v) }) } as never),
  },
  'rx.gainauto': {
    on: () => st().rxGain?.mode === GainMode.AGC,
    setOn: (on) => st().send({ case: 'rxGainSet', value: create(RxGainSetSchema, { mode: on ? GainMode.AGC : GainMode.MANUAL }) } as never),
  },
  'rx.squelch': {
    get: (c) => pOf(c)?.squelch?.snrDb ?? 10,
    set: (v, c) => {
      const q = pOf(c)?.squelch;
      update(c.rx, { squelch: { on: !!q?.on, snrDb: Math.round(v), hangMs: q?.hangMs ?? 500 } as never });
    },
  },
  sql: {
    on: (c) => !!pOf(c)?.squelch?.on,
    setOn: (on, c) => {
      const q = pOf(c)?.squelch;
      update(c.rx, { squelch: { on, snrDb: q?.snrDb ?? 10, hangMs: q?.hangMs ?? 500 } as never });
    },
  },
  nr: {
    on: (c) => !!pOf(c)?.nr?.enabled,
    setOn: (on, c) => {
      const n = pOf(c)?.nr;
      update(c.rx, { nr: { enabled: on, strength: n?.strength ?? 1, model: n?.model ?? 0 } as never });
    },
  },
  'rx.nrlevel': {
    get: (c) => pOf(c)?.nr?.strength ?? 1,
    set: (v, c) => {
      const n = pOf(c)?.nr;
      update(c.rx, { nr: { enabled: !!n?.enabled, strength: v, model: n?.model ?? 0 } as never });
    },
  },
  nb: {
    choice: (c) => Object.entries(NB_V).find(([, k]) => k === (pOf(c)?.nb?.kind ?? NbKind.NB_OFF))?.[0],
    choose: (v, c) => {
      const b = pOf(c)?.nb;
      if (NB_V[v] !== undefined) update(c.rx, { nb: { kind: NB_V[v], level: b?.level ?? 50, fill: b?.fill ?? NbFill.ZERO } as never });
    },
  },
  'rx.nblevel': {
    get: (c) => pOf(c)?.nb?.level ?? 50,
    set: (v, c) => {
      const b = pOf(c)?.nb;
      update(c.rx, { nb: { kind: b?.kind ?? NbKind.NB_OFF, level: v, fill: b?.fill ?? NbFill.ZERO } as never });
    },
  },
  anf: {
    on: (c) => notchState(pOf(c)?.notches).anf,
    setOn: (on, c) => c.rx !== null && notch.sendNotches(c.rx, { ...notchState(pOf(c)?.notches), anf: on }),
  },
  'notch.carrier': { run: (c) => void (c.rx !== null && notch.addAtCarrier(c.rx)) },
  'notch.clear': { run: (c) => c.rx !== null && notch.sendNotches(c.rx, { ...notchState(pOf(c)?.notches), list: [] }) },
  'rx.cwpitch': { get: (c) => pOf(c)?.cwPitchHz ?? 600, set: (v, c) => update(c.rx, { cwPitchHz: Math.round(v) }) },
  'rx.apf': {
    on: (c) => !!pOf(c)?.apf?.on,
    setOn: (on, c) => {
      const a = pOf(c)?.apf;
      update(c.rx, { apf: { on, widthHz: a?.widthHz ?? 100, gainDb: a?.gainDb ?? 12 } as never });
    },
  },
  'rx.apfwidth': {
    get: (c) => pOf(c)?.apf?.widthHz ?? 100,
    set: (v, c) => {
      const a = pOf(c)?.apf;
      update(c.rx, { apf: { on: !!a?.on, widthHz: v, gainDb: a?.gainDb ?? 12 } as never });
    },
  },
  'rx.binaural': { on: (c) => !!pOf(c)?.binaural, setOn: (on, c) => update(c.rx, { binaural: on }) },
  // Audio & mix
  'audio.volume': { get: () => st().volume, set: (v) => st().set({ volume: v }) },
  'rx.level': { get: (c) => (c.rx !== null ? mixOf(c.rx).level : undefined), set: (v, c) => setMix(c.rx, { level: v }) },
  'rx.pan': { get: (c) => (c.rx !== null ? mixOf(c.rx).pan : undefined), set: (v, c) => setMix(c.rx, { pan: v }) },
  mute: { on: (c) => c.rx !== null && mixOf(c.rx).mute, setOn: (on, c) => setMix(c.rx, { mute: on }) },
  'rx.solo': { on: (c) => c.rx !== null && mixOf(c.rx).solo, setOn: (on, c) => setMix(c.rx, { solo: on }) },
  'mix.ab': {
    get: () => {
      const [a, b] = V.order(ids());
      if (a === undefined || b === undefined) return undefined;
      const la = mixOf(a).level;
      const lb = mixOf(b).level;
      return la < 1 ? 1 - la : lb < 1 ? lb - 1 : 0;
    },
    set: (v) => {
      const [a, b] = V.order(ids());
      if (a === undefined || b === undefined) return;
      const mix = { ...st().mix, [a]: { ...mixOf(a), level: Math.round((v <= 0 ? 1 : 1 - v) * 100) / 100 }, [b]: { ...mixOf(b), level: Math.round((v >= 0 ? 1 : 1 + v) * 100) / 100 } };
      st().set({ mix });
    },
  },
  stereo: { on: () => vfoctl.stereo.length >= 0 && isStereo(), setOn: (on) => void vfoctl.stereo(on) },
  'audio.hear': { choice: () => st().hear, choose: (v) => (v === 'sel' || v === 'all') && st().set({ hear: v }) },
  'rec.toggle': {
    on: () => recctl.recording(),
    setOn: (on) => {
      if (!on) return recctl.stop();
      const why = recctl.start(false);
      if (why) notify(`Recording: ${why}`);
    },
  },
  // Transmit (PTT itself: button() below)
  'tx.ptt': {},
  'tx.tune': {
    on: () => !!txctl.get()?.tune(),
    setOn: (on) => {
      const t = txctl.get();
      if (!t) return notify('Tune: the Transmit panel isn’t connected');
      const why = t.catTune(on);
      if (why) notify(`Tune: ${why}`);
    },
  },
  'tx.atu': offered('tx.atu'),
  'tx.tone': offered('tx.tone'),
  'tx.stop': {
    run: () => {
      const t = txctl.get();
      releaseAll();
      t?.drop('all');
      t?.cwStop();
    },
  },
  'tx.vox': offered('tx.vox'),
  'tx.voxthr': offered('tx.voxthr'),
  'tx.mic': offered('tx.mic'),
  'tx.lock': offered('tx.lock'),
  'tx.drive': { get: () => txctl.get()?.drive()?.driveDb, set: (v) => txctl.get()?.setDriveDb(v) },
  'tx.tunelevel': offered('tx.tunelevel'),
  'tx.micgain': offered('tx.micgain'),
  'tx.comp': offered('tx.comp'),
  'tx.compthr': offered('tx.compthr'),
  'tx.monitor': offered('tx.monitor'),
  'tx.monlevel': offered('tx.monlevel'),
  'tx.data': { on: () => txctl.get()?.data(), setOn: (on) => txctl.get()?.setData(on) },
  'tx.ps': offered('tx.ps'),
  'tx.rehearse': offered('tx.rehearse'),
  // CW & voice keyer
  'cw.wpm': { get: () => txctl.get()?.cwWpm(), set: (v) => txctl.get()?.setCwWpm(Math.round(v)) },
  'tx.sidetone': offered('tx.sidetone'),
  ...Object.fromEntries(
    Array.from({ length: Cat.CW_MEMORIES }, (_, i) => [
      `cw.mem.${i + 1}`,
      {
        run: () => {
          const k = M.keyerFor(M.CW_BOOK.key);
          if (!k) notify('CW memories: the Transmit panel in CW (or the CW window) sends them');
          else k.send(i);
        },
      } as H,
    ]),
  ),
  'cw.stop': { run: () => txctl.get()?.cwStop() },
  ...Object.fromEntries(Array.from({ length: Cat.VOICE_SLOTS }, (_, i) => [`vk.play.${i + 1}`, offered(`vk.play.${i + 1}`)])),
  'vk.stop': offered('vk.stop'),
  // Display
  'view.zoom': {
    get: () => focused()?.span,
    set: (v) => {
      const f = focused();
      if (f) setGeom(f.center, clamp(v, 1e3, T.F_MAX));
    },
  },
  'view.pan': {
    get: () => focused()?.center,
    set: (v) => {
      const f = focused();
      if (f) setGeom(clamp(v, 0, T.F_MAX), f.span);
    },
    turn: (d, step) => {
      const f = focused();
      if (f) setGeom(clamp(f.center + d * (step > 0 ? step : f.span / 20), 0, T.F_MAX), f.span);
    },
  },
  'view.centre': {
    run: (c) => {
      const f = focused();
      if (f && c.rx !== null) setGeom(tune.dialOf(c.rx), f.span);
    },
  },
  'view.show': { choice: () => panes.cleanDisplay(focused()?.display ?? {}).show, choose: (v) => setDisplay({ show: v as panes.Show }) },
  'view.wf': { choice: () => panes.cleanDisplay(focused()?.display ?? {}).wfView, choose: (v) => setDisplay({ wfView: v as panes.Display['wfView'] }) },
  'view.peak': { choice: () => panes.cleanDisplay(focused()?.display ?? {}).peak, choose: (v) => setDisplay({ peak: v as panes.Display['peak'] }) },
  'view.times': { on: () => panes.cleanDisplay(focused()?.display ?? {}).times, setOn: (on) => setDisplay({ times: on }) },
  'view.smooth': { on: () => panes.cleanDisplay(focused()?.display ?? {}).smooth, setOn: (on) => setDisplay({ smooth: on }) },
  'meter.style': { on: () => st().meterStyle === 'analog', setOn: (on) => st().set({ meterStyle: on ? 'analog' : 'bar' }) },
  'view.wheel': { on: () => st().wheel === 'tune', setOn: (on) => st().set({ wheel: on ? 'tune' : 'zoom' }) },
  // Digital
  ...Object.fromEntries(
    Cat.DECODERS.map((d) => [
      `dec.${d.v}`,
      {
        run: (c: Ctx) => {
          if (c.rx === null) return;
          const now = st().decoders[c.rx];
          const mode = decoderMode[d.v] as never;
          if (now && (now.kind === 'ft' ? now.opts.mode : now.kind) === mode) decwin.show(c.rx);
          else decwin.attach(c.rx, mode);
        },
      } as H,
    ]),
  ),
  'dec.show': { run: (c) => c.rx !== null && (st().decoders[c.rx] ? decwin.show(c.rx) : notify('No decoder on that receiver: Decode ▾ starts one')) },
  'dec.stop': { run: (c) => c.rx !== null && st().decoders[c.rx] && decwin.detach(c.rx) },
  'ft.enable': { on: (c) => !!ftOf(c)?.seq.auto, setOn: (on, c) => ftNeed(c)?.enableTx(on) },
  'ft.run': { run: (c) => ftNeed(c)?.startRun() },
  'ft.stop': { run: (c) => ftOf(c)?.stopRun(false) },
  'ft.halt': { run: (c) => ftOf(c)?.stopRun(true) },
  // Logging & spots
  'log.open': { run: () => LB.openHook?.() },
  'spot.next': { run: (c) => spotTo(c, 1) },
  'spot.prev': { run: (c) => spotTo(c, -1) },
  // Station
  'amp.operate': offered('amp.operate'),
  'amp.antenna': offered('amp.antenna'),
  'cat.on': { on: () => st().catOn, setOn: (on) => st().set({ catOn: on }) },
  // Memories & band stacks
  'mem.recall': {
    list: () => memories().map((m) => ({ v: m.name, label: m.name })),
    choice: (c) => (c.rx !== null ? memories().find((m) => Math.abs(Number(BigInt(m.freq)) / 1000 - tune.dialOf(c.rx!)) < 1)?.name : undefined),
    choose: (v, c) => {
      const m = memories().find((x) => x.name === v);
      if (m) recall(m, c.rx);
      else notify(`No memory “${v}”`);
    },
  },
  'mem.next': { run: (c) => memTo(c, 1) },
  'mem.prev': { run: (c) => memTo(c, -1) },
  // Windows & panels
  help: action('help'),
  'side.left': Side('left'),
  'side.right': Side('right'),
  'win.controllers': W('ctlOpen'),
  'win.spots': W('spotsOpen'),
  'win.prop': W('propOpen'),
  'win.openings': {
    on: () => st().openingsOpen || (useDock.getState().docked && D.up(useDock.getState().layout, 'openings')),
    setOn: (on) => (on ? openOpenings() : closeOpenings()),
  },
  'win.rec': W('recOpen'),
  'win.station': W('stationOpen'),
  'win.bandplan': W('bandPlanOpen'),
  'win.radios': W('pickerOpen'),
  'win.transcripts': W('transcriptsOpen'),
  // Controllers
  'ctl.layer': {
    choice: (c) => String(layerOf(c.device)),
    choose: (v, c) => {
      layers.set(c.device, clamp(Number(v) || 0, 0, Cat.LAYERS - 1));
      devChanged();
    },
  },
  'ctl.fine': {
    on: (c) => fineOf(c.device),
    setOn: (on, c) => {
      fines.set(c.device, on);
      devChanged();
    },
  },
};

function isStereo(): boolean {
  const o = V.order(ids());
  return o.length >= 2 && V.isStereo(st().mix, o[0]!, o[1]!);
}

function spotTo(c: Ctx, dir: number): void {
  const s = nextBy(spotsctl.shown(), (x) => xvtrctl.toIf(x.hz), c.rx, dir);
  if (s) spotsctl.tuneTo(s);
  else notify(`No spot ${dir > 0 ? 'above' : 'below'}`);
}
function memTo(c: Ctx, dir: number): void {
  const m = nextBy(memories(), (x) => Number(BigInt(x.freq)) / 1000, c.rx, dir);
  if (m) recall(m, c.rx);
  else notify(`No memory ${dir > 0 ? 'above' : 'below'}`);
}

/** Entries a panel offers (ui/fnreg.ts), by the file that offers them: the test looks for each id there. */
export const OFFERED_BY: Record<string, string[]> = {
  'Transmit.tsx': ['xit.toggle', 'tx.splitup', 'tx.atu', 'tx.tone', 'tx.vox', 'tx.voxthr', 'tx.mic', 'tx.lock', 'tx.tunelevel', 'tx.micgain', 'tx.comp', 'tx.compthr', 'tx.monitor', 'tx.monlevel', 'tx.ps', 'tx.rehearse', 'tx.sidetone', 'amp.operate', 'amp.antenna'],
  'VoiceKeyer.tsx': [...Array.from({ length: Cat.VOICE_SLOTS }, (_, i) => `vk.play.${i + 1}`), 'vk.stop'],
};

// ---------------------------------------------------------------------------------------------------------------
// Applying a mapping

const signedIn = () => st().access === 'full';
/** May this start transmitting (a signed-in page), said if not. */
function mayTx(f: Fn | undefined): boolean {
  if (!f?.tx || signedIn()) return true;
  notify('Sign in to transmit');
  return false;
}

/** A binding as kept before the catalogue ({ t: 'ptt' }), or today's. */
export function asBound(t: unknown, kind: Kind): Bound | null {
  if (t && typeof t === 'object' && typeof (t as Bound).fn === 'string' && (t as Bound).map) return t as Bound;
  return Cat.migrate(t, kind);
}

const defCtx = (c: Partial<Ctx> | undefined): Ctx => ({ rx: c && 'rx' in c ? (c.rx ?? null) : st().selectedRx, device: c?.device ?? '', key: c?.key ?? '', fine: !!c?.fine, velocity: c?.velocity, quiet: c?.quiet });

/** The choices an entry offers now (a list of its own, or the page's: bands, receivers, memories). */
export function choicesOf(fn: string, c?: Partial<Ctx>): Choice[] {
  const f = Cat.fnOf(fn);
  if (!f?.choices) return [];
  return f.choices === 'dynamic' ? (HANDLERS[fn]?.list?.(defCtx(c)) ?? []) : f.choices;
}

function paramOf(f: Fn, h: H, c: Ctx): Cat.Param | undefined {
  if (!f.param) return undefined;
  const v = h.values?.(c);
  return v?.length ? { ...f.param, list: v } : f.param;
}

function say(f: Fn, h: H, c: Ctx, what?: string): void {
  if (c.quiet) return;
  const name = f.label.replace(/ \(.*\)$/, '').replace(/ on\/off$/, '');
  if (what !== undefined) return readout.show(`${name}: ${what}`);
  if (f.param && f.id !== 'tune.vfo') {
    const v = h.get?.(c);
    if (v !== undefined) readout.show(`${name} ${Cat.fmtValue(paramOf(f, h, c)!, v)}`);
  } else if (f.choices) {
    const v = h.choice?.(c);
    const label = choicesOf(f.id, c).find((x) => x.v === v)?.label;
    if (label) readout.show(`${name}: ${label}`);
  } else if (f.toggle) readout.show(`${name}: ${h.on?.(c) ? 'on' : 'off'}`);
}

/** The value after a change, read back for the readout (the store's is the latest sent; a receiver's comes back from
 * the server, so its readout says what was asked for). */
function setParam(f: Fn, h: H, c: Ctx, v: number, outright = false): void {
  const p = paramOf(f, h, c)!;
  const x = p.list ? p.list[Cat.nearestIndex(p.list, v)]! : clamp(v, p.min, p.max);
  if (outright && h.to) h.to(x, c);
  else h.set?.(x, c);
  if (!c.quiet && f.id !== 'tune.vfo') readout.show(`${f.label.replace(/ \(.*\)$/, '')} ${Cat.fmtValue(p, x)}`);
}

const rates = new Map<string, Cat.Rate>();
const takeovers = new Map<string, Cat.Takeover>();

/** A knob turned `d` detents (+ clockwise; already inverted if its binding says). */
export function knob(t: unknown, d: number, cIn?: Partial<Ctx>): void {
  const b = asBound(t, 'knob');
  if (!b || !d) return;
  const f = Cat.fnOf(b.fn);
  const h = HANDLERS[b.fn];
  if (!f || !h || !mayTx(f)) return;
  const c = defCtx(cIn);
  const m = b.map.m === 'adjust' ? b.map : { m: 'adjust' as const };
  let r = rates.get(c.key);
  if (!r) rates.set(c.key, (r = new Cat.Rate()));
  const fast = Cat.accelFactor(r.feed(d, performance.now()), m.accel);
  const dd = d * fast;
  if (f.param) {
    const p = paramOf(f, h, c)!;
    const step = c.fine ? (m.fine ?? p.fine ?? (p.step > 0 ? p.step / 5 : 0)) : (m.step ?? p.step);
    if (h.turn && (step === 0 || f.id === 'tune.vfo' || f.id === 'view.pan')) {
      h.turn(dd, step, c);
      return;
    }
    const v = h.get?.(c);
    if (v === undefined || !h.set) return;
    setParam(f, h, c, Cat.adjusted(p, v, p.list ? Math.sign(d) * Math.max(1, Math.round(Math.abs(dd))) : dd, step));
    return;
  }
  if (f.choices) {
    if (h.turn) {
      h.turn(d, 0, c);
      return;
    }
    const v = Cat.stepped(choicesOf(f.id, c), h.choice?.(c), d);
    if (v !== undefined && v !== h.choice?.(c)) {
      h.choose?.(v, c);
      say(f, h, c);
    }
  }
}

// The shuttle: tunes on while it's turned.
let shuttle = { rate: 0, timer: 0 };
export function setShuttle(rate: number): void {
  shuttle.rate = rate;
  if (rate && !shuttle.timer)
    shuttle.timer = window.setInterval(() => {
      const sel = st().selectedRx;
      if (!shuttle.rate) {
        window.clearInterval(shuttle.timer);
        shuttle = { rate: 0, timer: 0 };
      } else if (sel !== null) tune.tuneSteps(sel, shuttle.rate);
    }, 100);
}

/** A fader's place, 0..1 (already inverted). With soft takeover it sets nothing until it reaches the value. */
export function fader(t: unknown, x: number, cIn?: Partial<Ctx>): void {
  const b = asBound(t, 'fader');
  if (!b) return;
  const f = Cat.fnOf(b.fn);
  const h = HANDLERS[b.fn];
  if (!f || !h || !mayTx(f)) return;
  const c = defCtx(cIn);
  if (f.faderOnly) {
    setShuttle(shuttleRate(x));
    return;
  }
  const m = b.map.m === 'set' ? b.map : { m: 'set' as const };
  if (f.param) {
    const p = paramOf(f, h, c)!;
    const v = Cat.faderValue(p, m, x);
    if (m.takeover) {
      const now = h.get?.(c);
      let tk = takeovers.get(c.key);
      if (!tk) takeovers.set(c.key, (tk = new Cat.Takeover()));
      if (now !== undefined && !tk.offer(x, Cat.faderPlace(p, m, now))) return;
      tk.set(Cat.faderPlace(p, m, v));
    }
    if (v !== h.get?.(c)) setParam(f, h, c, v);
    return;
  }
  if (f.choices) {
    const all = choicesOf(f.id, c);
    const v = all[Math.round(clamp(x, 0, 1) * (all.length - 1))]?.v;
    if (v !== undefined && v !== h.choice?.(c)) {
      h.choose?.(v, c);
      say(f, h, c);
    }
  }
}

// PTT from controls: the space bar's (the same rules, CW's key included), held while any control holds it. A
// toggle holds it until pressed again. Every one is let go when a device goes, the page hides or its link drops.
const pttDown = new Set<string>();
const space = (down: boolean) => window.dispatchEvent(new KeyboardEvent(down ? 'keydown' : 'keyup', { code: 'Space', key: ' ' }));

export function pttUp(id: string): void {
  if (!pttDown.delete(id)) return;
  if (pttDown.size === 0) space(false);
}

function pttHold(id: string): void {
  if (pttDown.has(id)) return;
  pttDown.add(id);
  if (pttDown.size === 1) space(true);
}

/** Whether a control holds PTT now. */
export const pttHeld = () => pttDown.size > 0;

/** What a control's down holds until it's let go (a value held, a switch held on), by the control. */
const holds = new Map<string, () => void>();

/** Let go of everything controls hold (a device went, the page hid, the link dropped): PTT, held values, the shuttle. */
export function releaseAll(): void {
  const hs = [...holds.values()];
  holds.clear();
  for (const f of hs) f();
  setShuttle(0);
  if (pttDown.size === 0) return;
  pttDown.clear();
  space(false);
}

/** What one control (`key`) holds let go. */
export function release(key: string): void {
  pttUp(key);
  pttUp(`toggle:${key}`);
  const f = holds.get(key);
  holds.delete(key);
  f?.();
}

/** A button down or up, `key` the control's (whose PTT or held value it is). Releases always go through. */
export function button(t: unknown, down: boolean, key: string, cIn?: Partial<Ctx>): void {
  const b = asBound(t, 'button');
  if (!b) return;
  const f = Cat.fnOf(b.fn);
  const h = HANDLERS[b.fn];
  if (!f || !h) return;
  const c = defCtx({ ...cIn, key });
  const m = b.map;
  if (b.fn === 'tx.ptt') {
    if (m.m === 'toggle') {
      if (!down) return;
      const k = `toggle:${key}`;
      if (pttDown.has(k)) pttUp(k);
      else if (!mayTx(f)) return;
      else if (txctl.get()?.cwOn() !== null && txctl.get()?.cwOn() !== undefined) notify('PTT on/off is not for CW: the key is held only while pressed');
      else pttHold(k);
      return;
    }
    if (!down) pttUp(key);
    else if (mayTx(f)) pttHold(key);
    return;
  }
  if (!down) {
    const r = holds.get(key);
    holds.delete(key);
    r?.();
    return;
  }
  if (!mayTx(f)) return;
  switch (m.m) {
    case 'press':
      if (h.run) h.run(c);
      else if (h.setOn) {
        h.setOn(!h.on?.(c), c);
        say(f, h, c);
      }
      return;
    case 'toggle':
      if (h.setOn) {
        const on = !h.on?.(c);
        h.setOn(on, c);
        say(f, h, c, on ? 'on' : 'off');
      } else h.run?.(c);
      return;
    case 'hold': {
      if (!h.setOn) return h.run?.(c);
      const was = !!h.on?.(c);
      h.setOn(true, c);
      holds.set(key, () => h.setOn!(was, c));
      say(f, h, c, 'on (while held)');
      return;
    }
    case 'step': {
      const by = m.velocity && c.velocity ? Cat.velocityScaled(m.by, c.velocity) : m.by;
      if (f.param) {
        const p = paramOf(f, h, c)!;
        const v = h.get?.(c);
        if (v === undefined) return;
        setParam(f, h, c, p.list ? Cat.adjusted(p, v, Math.sign(by) * Math.max(1, Math.round(Math.abs(by))), 1) : v + by);
      } else if (f.choices) {
        const v = Cat.cycled(choicesOf(f.id, c), undefined, h.choice?.(c), Math.sign(by) * Math.max(1, Math.round(Math.abs(by))));
        if (v !== undefined) {
          h.choose?.(v, c);
          say(f, h, c);
        }
      }
      return;
    }
    case 'setTo': {
      const hold = m.hold;
      if (f.param) {
        const was = h.get?.(c);
        setParam(f, h, c, Number(m.v), true);
        if (hold && was !== undefined) holds.set(key, () => h.set?.(was, c));
      } else if (f.choices) {
        const was = h.choice?.(c);
        h.choose?.(String(m.v), c);
        say(f, h, c, choicesOf(f.id, c).find((x) => x.v === String(m.v))?.label ?? String(m.v));
        if (hold && was !== undefined) holds.set(key, () => h.choose?.(was, c));
      } else if (h.setOn) {
        const was = !!h.on?.(c);
        const on = m.v === 'on' || m.v === 1;
        h.setOn(on, c);
        say(f, h, c, on ? 'on' : 'off');
        if (hold) holds.set(key, () => h.setOn!(was, c));
      }
      return;
    }
    case 'cycle': {
      const v = Cat.cycled(choicesOf(f.id, c), m.list, h.choice?.(c));
      if (v !== undefined) {
        h.choose?.(v, c);
        say(f, h, c);
      }
      return;
    }
  }
}

// ---------------------------------------------------------------------------------------------------------------
// For a control's LED and ring

/** Whether a binding's entry is "on" now: a switch on, its value chosen, held down; a value at its set-to value. */
export function litFor(b: Bound, cIn?: Partial<Ctx>): boolean {
  const f = Cat.fnOf(b.fn);
  const h = HANDLERS[b.fn];
  if (!f || !h) return false;
  const c = defCtx(cIn);
  if (b.fn === 'tx.ptt') return pttHeld() || !!st().tx?.keyed;
  const m = b.map;
  if (m.m === 'setTo') {
    if (f.choices) return h.choice?.(c) === String(m.v);
    if (f.param) {
      const v = h.get?.(c);
      return v !== undefined && Math.abs(v - Number(m.v)) < 1e-6 + Math.abs(f.param.step) / 2;
    }
    if (h.on) return !!h.on(c) === (m.v === 'on' || m.v === 1);
  }
  return !!h.on?.(c);
}

/** A binding's value as a place 0..1 (a knob's LED ring, a motor fader); null: it has none. */
export function placeFor(b: Bound, cIn?: Partial<Ctx>): number | null {
  const f = Cat.fnOf(b.fn);
  const h = HANDLERS[b.fn];
  if (!f || !h) return null;
  const c = defCtx(cIn);
  if (f.param) {
    const v = h.get?.(c);
    if (v === undefined) return null;
    return Cat.faderPlace(paramOf(f, h, c)!, b.map.m === 'set' ? b.map : {}, v);
  }
  if (f.choices) {
    const all = choicesOf(f.id, c);
    const i = all.findIndex((x) => x.v === h.choice?.(c));
    return i < 0 || all.length < 2 ? null : i / (all.length - 1);
  }
  if (f.toggle) return h.on?.(c) ? 1 : 0;
  return null;
}

/** What a binding does now, said the way a display would (a TM-2 popup, the drawing): "VOL 45", "MODE USB". */
export function valueText(b: Bound, cIn?: Partial<Ctx>): string {
  const f = Cat.fnOf(b.fn);
  const h = HANDLERS[b.fn];
  if (!f || !h) return '';
  const c = defCtx(cIn);
  if (f.param) {
    const v = h.get?.(c);
    return v === undefined ? '' : Cat.fmtValue(paramOf(f, h, c)!, v);
  }
  if (f.choices) return choicesOf(f.id, c).find((x) => x.v === h.choice?.(c))?.label ?? '';
  if (f.toggle) return h.on?.(c) ? 'ON' : 'OFF';
  return '';
}
