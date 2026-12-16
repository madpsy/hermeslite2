// What a control's binding does: the catalogue's targets (engine/controllers.ts targetsFor) carried out, the same for
// MIDI, the HID knobs and the E-Coder, wherever the device is plugged in. knob(): a turn of detents; fader(): a
// place (0..1); button(): down or up. A new catalogue entry gets its case here.

import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as C from '../engine/controllers';
import { GainMode, ReceiverParamsSchema, RxGainSetSchema, type ReceiverParams } from '../wire/gen/control_pb';
import { run, type ActionContext } from './actions';
import * as tune from './tunectl';
import * as txctl from './txctl';

let ctx: ActionContext | null = null;
/** The keyboard's action context (the band buttons' stacking). */
export function setContext(c: ActionContext): void {
  ctx = c;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

function update(id: number, p: Partial<ReceiverParams>): void {
  useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, p) } } as never);
}

/** A knob turned `d` detents (+ clockwise; already inverted if its binding says). */
export function knob(t: C.Target, d: number): void {
  const st = useStore.getState();
  const sel = st.selectedRx;
  const p = sel !== null ? st.receivers[sel]?.params : undefined;
  const times = (n: number) => Math.min(5, Math.abs(n));
  if (!d) return;
  switch (t.t) {
    case 'vfo':
      if (sel !== null) tune.tuneSteps(sel, d);
      return;
    case 'volume':
      st.set({ volume: clamp(st.volume + d * 0.02, 0, 1) });
      return;
    case 'filter':
      if (ctx) for (let i = 0; i < times(d); i++) run(d > 0 ? 'filter.wider' : 'filter.narrower', ctx);
      return;
    case 'band':
      ctx?.band(Math.sign(d));
      return;
    case 'knob':
      break;
    default:
      return;
  }
  const t2 = txctl.get();
  switch (t.id) {
    case 'step':
      if (ctx) for (let i = 0; i < Math.min(3, Math.abs(d)); i++) run(d > 0 ? 'step.up' : 'step.down', ctx);
      return;
    case 'cwspeed':
      if (t2) t2.setCwWpm(clamp(Math.round(t2.cwWpm() + d), 5, 60));
      return;
    case 'drive': {
      const now = t2?.drive();
      if (t2 && now) t2.setDriveDb(clamp(Math.round((now.driveDb + d * 0.5) * 2) / 2, -40, 0));
      return;
    }
    case 'rfgain': {
      const g = st.rxGain;
      if (g) st.send({ case: 'rxGainSet', value: create(RxGainSetSchema, { mode: GainMode.MANUAL, gainDb: clamp(Math.round((g.gainDb ?? 0) + d), -12, 48) }) } as never);
      return;
    }
  }
  if (sel === null || !p) return;
  switch (t.id) {
    case 'rit':
      update(sel, { rit: { on: true, hz: clamp((p.rit?.hz ?? 0) + d * 10, -9990, 9990) } as never });
      return;
    case 'afgain': {
      const m = st.mix[sel] ?? { level: 1, pan: 0, mute: false, solo: false };
      st.set({ mix: { ...st.mix, [sel]: { ...m, level: clamp(Math.round((m.level + d * 0.05) * 100) / 100, 0, 1.5) } } });
      return;
    }
    case 'squelch': {
      const q = p.squelch;
      update(sel, { squelch: { on: !!q?.on, snrDb: clamp(Math.round((q?.snrDb ?? 10) + d), -10, 60), hangMs: q?.hangMs ?? 500 } as never });
      return;
    }
    case 'nr': {
      const n = p.nr;
      update(sel, { nr: { enabled: !!n?.enabled, strength: clamp(Math.round(((n?.strength ?? 1) + d * 0.05) * 100) / 100, 0, 1), model: n?.model ?? 0 } as never });
      return;
    }
  }
}

// The shuttle: tunes on while it's turned.
let shuttle = { rate: 0, timer: 0 };
export function setShuttle(rate: number): void {
  shuttle.rate = rate;
  if (rate && !shuttle.timer)
    shuttle.timer = window.setInterval(() => {
      const sel = useStore.getState().selectedRx;
      if (!shuttle.rate) {
        window.clearInterval(shuttle.timer);
        shuttle = { rate: 0, timer: 0 };
      } else if (sel !== null) tune.tuneSteps(sel, shuttle.rate);
    }, 100);
}

/** A fader's place, 0..1. */
export function fader(t: C.Target, v: number): void {
  if (t.t === 'volume') useStore.getState().set({ volume: v });
  else if (t.t === 'shuttle') setShuttle(C.shuttleRate(v));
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

/** Let go of every PTT a control holds (a device went, the page hid, the link dropped). */
export function releaseAll(): void {
  if (pttDown.size === 0) return;
  pttDown.clear();
  space(false);
}

/** A button down or up, `id` the control's (whose PTT it holds). Releases always go through. */
export function button(t: C.Target, down: boolean, id: string): void {
  if (t.t === 'ptt') {
    if (down) pttHold(id);
    else pttUp(id);
    return;
  }
  if (!down) return;
  const st = useStore.getState();
  const tx = txctl.get();
  switch (t.t) {
    case 'pttToggle': {
      const key = `toggle:${id}`;
      if (pttDown.has(key)) pttUp(key);
      else if (tx?.cwOn() !== null && tx?.cwOn() !== undefined) notify('PTT on/off is not for CW: the key is held only while pressed');
      else pttHold(key);
      return;
    }
    case 'tune': {
      if (!tx) return;
      const why = tx.catTune(!tx.tune());
      if (why) notify(`Tune: ${why}`);
      return;
    }
    case 'lock': {
      const sel = st.selectedRx;
      if (sel === null) return;
      const next = { ...st.locked };
      if (next[sel]) delete next[sel];
      else next[sel] = true;
      st.set({ locked: next });
      return;
    }
    case 'action':
      if (ctx) run(t.id, ctx);
      return;
  }
}

/** Whether each catalogue entry is carried out here (for the test: knob(), fader() or button() has its case). */
export const HANDLED: Record<C.Kind, string[]> = {
  knob: ['vfo', 'volume', 'filter', 'band', 'knob:step', 'knob:cwspeed', 'knob:drive', 'knob:rfgain', 'knob:rit', 'knob:afgain', 'knob:squelch', 'knob:nr'],
  fader: ['volume', 'shuttle'],
  button: ['ptt', 'pttToggle', 'tune', 'lock', 'action:*'],
};
