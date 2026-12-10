// A new receiver's mode and filter, from where it's made: the band plan's use there.

import * as bandplan from './bandplan';
import { useStore } from '../store';
import { Mode } from '../wire/gen/control_pb';

/** The mode for a receiver made at `hz`: the band plan's use there (CW and beacons: CW; digital: USB); phone or
 * off the plan, the usual sideband (LSB below 10 MHz, but 60 m's USB). */
export function defaultMode(hz: number, plan: bandplan.BandPlan = useStore.getState().bandPlan): Mode {
  const seg = bandplan.at(plan, hz).segment?.kind;
  if (seg === 'cw' || seg === 'beacon') return Mode.CWU;
  if (seg === 'digi') return Mode.USB;
  return hz < 10e6 && !(hz >= 5.25e6 && hz <= 5.45e6) ? Mode.LSB : Mode.USB;
}

/** A new receiver's filter width for its mode, Hz. */
export function defaultWidth(mode: Mode): number {
  return mode === Mode.CWU || mode === Mode.CWL ? 500 : 2700;
}
