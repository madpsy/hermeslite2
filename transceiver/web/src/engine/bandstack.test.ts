import { describe, expect, it } from 'vitest';
import * as B from './bandstack';
import { defaultPlan } from './bandplan';
import { Mode } from '../wire/gen/control_pb';

// (No DOM here: a minimal localStorage.)
const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage ??= {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
};

const plan = defaultPlan(1);
const band = (n: string) => plan.bands.find((b) => b.name === n)!;

describe('band stacking', () => {
  it('starts each band on CW, data and phone where the plan has them', () => {
    const r20 = B.defaults(band('20'));
    expect(r20.map((r) => [r.hz, r.mode])).toEqual([
      [14_025_000, Mode.CWU],
      [14_074_000, Mode.USB],
      [14_230_000, Mode.USB],
    ]);
    const r40 = B.defaults(band('40'));
    expect(r40[2]!.mode).toBe(Mode.LSB);
    expect(r40[2]!.lowHz).toBeLessThan(0);
    // 30 m: no phone; 60 m (region 1): CW and phone, no FT8 inside the plan's band... (5357 is inside here)
    expect(B.defaults(band('30')).map((r) => r.mode)).toEqual([Mode.CWU, Mode.USB]);
    for (const b of plan.bands) for (const r of B.defaults(b)) expect(r.hz >= b.lo && r.hz <= b.hi).toBe(true);
  });

  it('remembers where a band was left, and cycles its registers on a second press', () => {
    let st: B.Stacks = {};
    // On 20 m, tuned away from the registers; go to 40 m.
    const here: B.Reg = { hz: 14_195_500, mode: Mode.USB, lowHz: 100, highHz: 2400 };
    let p = B.press(st, plan, band('40'), here);
    expect(p.reg.mode).toBe(Mode.CWU);
    st = p.stacks;
    // Back to 20 m: where it was left.
    p = B.press(st, plan, band('20'), { ...p.reg, hz: 7_012_000 });
    expect(p.reg).toEqual(here);
    st = p.stacks;
    // 20 m again: the next register (FT8), the current one kept as it is.
    p = B.press(st, plan, band('20'), { ...here, hz: 14_196_000 });
    expect(p.reg.hz).toBe(14_074_000);
    st = p.stacks;
    p = B.press(st, plan, band('20'), p.reg);
    expect(p.reg.hz).toBe(14_230_000);
    p = B.press(p.stacks, plan, band('20'), p.reg);
    expect(p.reg.hz).toBe(14_196_000); // round to the first, as it was left
    // And 40 m kept its CW register's tuning.
    p = B.press(p.stacks, plan, band('40'), p.reg);
    expect(p.reg.hz).toBe(7_012_000);
  });

  it('goes to a band from outside any band, and reads back only sane registers', () => {
    const p = B.press({}, plan, band('15'), { hz: 9_500_000, mode: Mode.AM, lowHz: -4000, highHz: 4000 });
    expect(p.reg.hz).toBe(21_025_000);
    expect(Object.keys(p.stacks)).toEqual(['15']);
    localStorage.setItem('hl2trx.bandstack', JSON.stringify({ '20': { regs: [{ hz: 1, mode: 1, lowHz: 0, highHz: 1 }, { hz: 'x' }], i: 7 }, bad: 3 }));
    expect(B.load()).toEqual({ '20': { regs: [{ hz: 1, mode: 1, lowHz: 0, highHz: 1 }], i: 0 } });
  });
});
