// The phone's tuning drum: the dial's scale (ui/Barrel.tsx), a notch a step, with the signal's strength glowing behind
// it, the spots on it (tap one to tune to it) and the next spot each way at its ends.

import { useMemo } from 'react';
import * as bandplan from '../engine/bandplan';
import * as cal from '../engine/calib';
import * as Pad from '../engine/pad';
import * as SG from '../engine/sigscan';
import * as SM from '../engine/smeter';
import type { Spot } from '../engine/spots';
import { fmtStep, stepTo } from '../engine/tuning';
import * as vfo from '../engine/vfo';
import { useStore } from '../store';
import { Barrel } from './Barrel';
import * as spotsctl from './spotsctl';
import * as tune from './tunectl';
import * as xvtrctl from './xvtrctl';

const NOTCH = 44;
const SIDE = 7;

/** How strong the signal is, as light from the left; the power going out, while transmitting. */
function Glow({ id }: { id: number }) {
  const db = useStore((s) => s.signal[id]);
  const hz = useStore((s) => vfo.rxHz(s.receivers[id]?.params));
  const tx = SM.useTxNow((x) => x.st);
  const f = tx?.keyed ? SM.txScale('pwr', tx, true).frac : db !== undefined && Number.isFinite(db) ? cal.meterFraction(db, hz) : 0;
  return <span className={`drum-glow ${tx?.keyed ? 'tx' : ''}`} style={{ transform: `scaleX(${Math.max(0, Math.min(1, f))})` }} aria-hidden="true" />;
}

/** The spots and the voices heard, as the panes show them. */
function useMarks(): Spot[] {
  const spots = useStore((s) => s.spots);
  const cfg = useStore((s) => s.spotCfg);
  const scan = useStore((s) => s.scan);
  const plan = useStore((s) => s.bandPlan);
  return useMemo(() => (cfg.labels ? [...spots, ...SG.toSpots(scan, cfg.voice, cfg.sig, plan, spots, Date.now()).filter((s) => s.source === 'voice')] : []), [spots, cfg, scan, plan]);
}

function go(s: Spot): void {
  if (s.source === 'voice') spotsctl.tuneSelected(SG.tuneHz(s.hz, useStore.getState().spotCfg.sig, spotsctl.stepNow()), s.mode);
  else spotsctl.tuneTo(s);
}

export function Drum({ id }: { id: number }) {
  // (redrawn as the dial moves, whoever moves it; and by its step and the transverter)
  useStore((s) => s.receivers[id]?.params?.freqMhz);
  useStore((s) => s.steps);
  useStore((s) => s.xvtr);
  const plan = useStore((s) => s.bandPlan);
  const sig = useStore((s) => s.spotCfg.sig);
  const all = useMarks();
  const step = tune.stepOf(id);
  const dial = tune.dialOf(id);
  const rf = xvtrctl.shown(dial);
  const at = (i: number) => (i ? stepTo(dial, Math.sign(i), step, Math.abs(i)) : dial);
  const places = step >= 1000 && step % 1000 === 0 ? 0 : step >= 100 ? 1 : step >= 10 ? 2 : 3;
  const khz = (hz: number) => (xvtrctl.shown(hz) / 1000).toFixed(places);
  const marks = Pad.marksBy(all, rf, step, NOTCH, SIDE * NOTCH, (s) => s.call.length * 6.5 + 8);
  const band = bandplan.at(plan, rf).band;
  const next = (dir: 1 | -1) => (band ? Pad.nextSpot(all, rf, dir, band.lo, band.hi, Math.max(step / 2, 100)) : null);
  const end = (dir: 1 | -1) => {
    const s = next(dir);
    return (
      <button
        type="button"
        className="drum-end"
        disabled={!s}
        aria-label={s ? `Tune ${dir > 0 ? 'up' : 'down'} to ${s.call}` : `No spot ${dir > 0 ? 'above' : 'below'} in this band`}
        onClick={() => s && go(s)}
      >
        <i aria-hidden="true">{dir > 0 ? '›' : '‹'}</i>
        <span>{s?.call ?? ''}</span>
      </button>
    );
  };
  return (
    <div className="drum-row">
      {end(-1)}
      <Barrel
        label={`Tuning, ${fmtStep(step)} a step`}
        now={dial}
        text={`${khz(dial)} kilohertz`}
        notch={NOTCH}
        side={SIDE}
        tick={(i) => {
          const hz = at(i);
          // (a figure on every other step of the scale, the same ones as it turns)
          const major = Math.round(hz / step) % 2 === 0;
          return { major, text: major ? khz(hz) : undefined };
        }}
        step={(n) => {
          const was = tune.dialOf(id);
          tune.tuneSteps(id, n);
          return tune.dialOf(id) !== was;
        }}
        free={() => tune.free(id)}
        onTap={(on) => {
          const k = on.closest('[data-mark]')?.getAttribute('data-mark');
          const m = k ? marks[Number(k)] : undefined;
          if (m) go(m.s);
        }}
        behind={<Glow id={id} />}
      >
        {marks.map((m, i) => (
          <em key={`${m.s.source}${m.s.call}${m.s.hz}`} data-mark={i} style={{ left: m.x, '--mark': SG.markColour(m.s, sig) ?? spotsctl.workedColour(m.s) ?? undefined } as React.CSSProperties}>
            {m.s.call}
          </em>
        ))}
      </Barrel>
      {end(1)}
    </div>
  );
}
