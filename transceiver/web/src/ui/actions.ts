// What each keyboard shortcut does (engine/keys.ts lists them): the same changes the controls make.

import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import type { ActionId } from '../engine/keys';
import * as V from '../engine/vfos';
import * as T from '../engine/tuning';
import { fromWire as notchState } from '../engine/notches';
import * as C from '../engine/rxcaps';
import { Mode, NbFill, NbKind, ReceiverParamsSchema, type ReceiverParams } from '../wire/gen/control_pb';
import { AGCS, filterStep, MODES, modeParams } from './Receiver';
import * as tune from './tunectl';
import * as vfoctl from './vfoctl';
import * as notch from './notchctl';
import * as zb from './zbctl';
import * as bm from './bmctl';
import * as D from '../engine/dock';
import { edit, useDock } from './Dock';

export interface ActionContext {
  /** To the next band up (1) or down (-1), by its button's band stacking. */
  band: (dir: number) => void;
  /** To a band by its name, by its button (band stacking). */
  goBand?: (name: string) => void;
  /** The focused pane to a centre and span. */
  view?: (g: { center: number; span: number }) => void;
}

function update(id: number, p: Partial<ReceiverParams>): void {
  useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, p) } } as never);
}

/** Runs an action; false if it did nothing (no receiver, say). */
export function run(id: ActionId, ctx: ActionContext): boolean {
  const st = useStore.getState();
  if (id === 'help') {
    st.set({ keysOpen: !st.keysOpen });
    return true;
  }
  if (id === 'bm.open') {
    bm.useBm.setState({ managing: true });
    return true;
  }
  if (id === 'bm.next' || id === 'bm.prev') return bm.step(id === 'bm.next' ? 1 : -1);
  if (id === 'bm.add') {
    void bm.addHere();
    return true;
  }
  if (id === 'side.left' || id === 'side.right') {
    const side = id === 'side.left' ? 'left' : 'right';
    if (!useDock.getState().docked) return false;
    // (expanded: folds; folded, or closed in the Panels menu: expands. Widgets: the open ones closed, or opened again)
    edit((l) => D.putAway(l, side, l.sides[side].open && !D.sideAway(l, side)));
    return true;
  }
  const ids = Object.keys(st.receivers).map(Number);
  if (id.startsWith('rx.')) {
    const want = V.order(ids)[Number(id.slice(3)) - 1];
    if (want === undefined) return false;
    st.set({ selectedRx: want });
    return true;
  }
  if (id === 'vfo.new') return ids.length < 2 ? (vfoctl.makeB(), true) : false;
  if (id === 'vfo.swap') return vfoctl.swap();
  if (id === 'vfo.copy') return vfoctl.copy();
  if (id === 'stereo') return vfoctl.stereo();
  if (id === 'vfo.track') return vfoctl.track();
  if (id === 'split') {
    vfoctl.split(!vfoctl.splitOn());
    return true;
  }
  if (id === 'band.up' || id === 'band.down') {
    ctx.band(id === 'band.up' ? 1 : -1);
    return true;
  }
  const sel = st.selectedRx;
  const r = sel !== null ? st.receivers[sel] : undefined;
  if (sel === null || !r?.params) return false;
  const p = r.params;
  const width = (p.highHz ?? 0) - (p.lowHz ?? 0);
  // (what its demodulator has: a demodulator elsewhere's modes, widths, AGC speeds and blanker)
  const caps = C.capsOf(r);
  switch (id) {
    case 'cw.zero':
      return zb.zero(sel);
    case 'tune.up':
    case 'tune.down':
    case 'tune.up10':
    case 'tune.down10':
      tune.tuneSteps(sel, (id.startsWith('tune.up') ? 1 : -1) * (id.endsWith('10') ? 10 : 1));
      return true;
    case 'step.up':
    case 'step.down': {
      const step = T.nextStep(T.stepFor(st.steps, p.mode), id === 'step.up' ? 1 : -1);
      const steps = T.withStep(st.steps, p.mode, step);
      T.saveSteps(steps);
      st.set({ steps });
      notify(`Tuning step ${T.fmtStep(step)}`);
      return true;
    }
    case 'mode.next':
    case 'mode.prev': {
      const modes = MODES.filter(([m]) => C.hasMode(caps, m));
      const i = modes.findIndex(([m]) => m === p.mode);
      const n = modes.length;
      const m = modes[(((i < 0 ? 0 : i) + (id === 'mode.next' ? 1 : -1)) % n + n) % n]![0];
      update(sel, modeParams(m, width, caps.maxWidthHz));
      return true;
    }
    case 'filter.wider':
    case 'filter.narrower': {
      const pb = filterStep(p.mode ?? Mode.USB, width, id === 'filter.wider' ? 1 : -1, caps.maxWidthHz);
      if (pb) update(sel, { lowHz: pb[0], highHz: pb[1] });
      return !!pb;
    }
    case 'rit.toggle':
      update(sel, { rit: { on: !p.rit?.on, hz: p.rit?.hz ?? 0 } as never });
      return true;
    case 'rit.clear':
      update(sel, { rit: { on: !!p.rit?.on, hz: 0 } as never });
      return true;
    case 'mute': {
      const s = st.mix[sel] ?? { level: 1, pan: 0, mute: false, solo: false };
      st.set({ mix: { ...st.mix, [sel]: { ...s, mute: !s.mute } } });
      return true;
    }
    case 'agc.next': {
      const agcs = AGCS.filter(([a]) => C.hasAgc(caps, a));
      const i = agcs.findIndex(([a]) => a === p.agc?.speed);
      update(sel, { agc: { speed: agcs[((i < 0 ? 0 : i) + 1) % agcs.length]![0], gainDb: p.agc?.gainDb } as never });
      return true;
    }
    case 'nr':
      update(sel, { nr: { enabled: !p.nr?.enabled, strength: p.nr?.strength ?? 1, model: p.nr?.model ?? 0 } as never });
      return true;
    case 'nb': {
      if (!caps.blanker) return false;
      const k = p.nb?.kind ?? NbKind.NB_OFF;
      const next = k === NbKind.NB_OFF ? NbKind.NB_GATE : k === NbKind.NB_GATE && caps.nb2 ? NbKind.NB_FILL : NbKind.NB_OFF;
      update(sel, { nb: { kind: next, level: p.nb?.level ?? 50, fill: p.nb?.fill ?? NbFill.ZERO } as never });
      return true;
    }
    case 'anf': {
      const s = notchState(p.notches);
      notch.sendNotches(sel, { ...s, anf: !s.anf });
      return true;
    }
    case 'notch.carrier':
      return notch.addAtCarrier(sel);
    case 'sql': {
      const q = p.squelch;
      update(sel, { squelch: { on: !q?.on, snrDb: q?.snrDb ?? 10, hangMs: q?.hangMs ?? 500 } as never });
      return true;
    }
  }
  return false;
}
