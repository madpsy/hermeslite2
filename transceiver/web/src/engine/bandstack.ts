// Band stacking registers: three settings a band (frequency, mode, filter), as a radio keeps them. A band's button
// takes the receiver to the band's current register, saving where it was into the register of the band it left;
// pressed again on its own band, it saves and moves on to the band's next register.

import { Mode } from '../wire/gen/control_pb';
import type { Band, BandPlan } from './bandplan';

export interface Reg {
  hz: number;
  mode: number;
  lowHz: number;
  highHz: number;
}

export interface Stack {
  regs: Reg[];
  i: number;
}

export type Stacks = Record<string, Stack>;

export const REGS = 3;

/** The usual FT8 dial frequencies: a band's data register when one is inside it. */
const FT8 = [1840e3, 3573e3, 5357e3, 7074e3, 10136e3, 14074e3, 18100e3, 21074e3, 24915e3, 28074e3, 50313e3];

function reg(hz: number, mode: Mode): Reg {
  const [lowHz, highHz] = mode === Mode.CWU || mode === Mode.CWL ? [-250, 250] : mode === Mode.LSB ? [-2800, -100] : [100, 2800];
  return { hz: Math.round(hz), mode, lowHz, highHz };
}

/** A band's first registers: CW low in the CW segment, data on its FT8 frequency, and phone in the middle of the
 * phone segment (LSB below 10 MHz); whatever the plan has (a band without segments: its middle). */
export function defaults(b: Band): Reg[] {
  const out: Reg[] = [];
  const seg = (k: string) => b.segments.find((s) => s.kind === k);
  const cw = seg('cw');
  if (cw) out.push(reg(Math.min(cw.lo + 25e3, (cw.lo + cw.hi) / 2), Mode.CWU));
  const ft8 = FT8.find((f) => f >= b.lo && f < b.hi);
  if (ft8 !== undefined) out.push(reg(ft8, Mode.USB));
  const ph = seg('phone');
  const ssb = (f: number) => (f < 10e6 ? Mode.LSB : Mode.USB);
  if (ph) {
    const f = Math.round((ph.lo + ph.hi) / 2 / 5e3) * 5e3;
    out.push(reg(f, ssb(f)));
  }
  if (!out.length) out.push(reg(Math.round((b.lo + b.hi) / 2 / 1e3) * 1e3, ssb(b.lo)));
  return out.slice(0, REGS);
}

export function bandOf(plan: BandPlan, hz: number): Band | undefined {
  return plan.bands.find((b) => hz >= b.lo && hz <= b.hi);
}

function stackOf(stacks: Stacks, b: Band): Stack {
  const s = stacks[b.name];
  if (s && s.regs.length) return { regs: s.regs.map((r) => ({ ...r })), i: Math.min(s.i, s.regs.length - 1) };
  return { regs: defaults(b), i: 0 };
}

/** A band's button pressed with the receiver at `cur`: where to go, and the registers after. */
export function press(stacks: Stacks, plan: BandPlan, band: Band, cur: Reg | null): { reg: Reg; stacks: Stacks } {
  const out: Stacks = { ...stacks };
  const here = cur ? bandOf(plan, cur.hz) : undefined;
  const s = stackOf(stacks, band);
  if (here && cur) {
    if (here.name === band.name) {
      // Again on its own band: keep where it is, on to the next register.
      s.regs[s.i] = { ...cur };
      s.i = (s.i + 1) % s.regs.length;
    } else {
      const h = stackOf(stacks, here);
      h.regs[h.i] = { ...cur };
      out[here.name] = h;
    }
  }
  out[band.name] = s;
  return { reg: { ...s.regs[s.i]! }, stacks: out };
}

export function load(): Stacks {
  try {
    const v = JSON.parse(localStorage.getItem('hl2trx.bandstack') ?? '{}');
    if (!v || typeof v !== 'object') return {};
    const out: Stacks = {};
    for (const [k, s] of Object.entries(v as Record<string, Stack>)) {
      const regs = Array.isArray(s?.regs)
        ? s.regs.filter((r) => [r?.hz, r?.mode, r?.lowHz, r?.highHz].every((x) => typeof x === 'number' && Number.isFinite(x))).slice(0, REGS)
        : [];
      if (regs.length) out[k] = { regs, i: Math.max(0, Math.min(regs.length - 1, Math.trunc(Number(s.i) || 0))) };
    }
    return out;
  } catch {
    return {};
  }
}

export function save(s: Stacks): void {
  localStorage.setItem('hl2trx.bandstack', JSON.stringify(s));
}
