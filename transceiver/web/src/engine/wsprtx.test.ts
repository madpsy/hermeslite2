import { beforeEach, describe, expect, it, vi } from 'vitest';

const mem = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
});
vi.stubGlobal('window', { setInterval: () => 0, clearInterval: () => {} });

const { WsprTx, wsprMessage, POWERS, DECIDE_AT_MS, TUNE_MS, RETUNE_MS, nearestLevel } = await import('./wsprtx');
const { emptyTable, TUNE } = await import('./wsprhop');
const datatx = await import('./datatx');
const { saveStation } = await import('./station');
const { DataTxState_State: St } = await import('../wire/gen/control_pb');

/** A seeded C-like rand(). */
function lcg(seed: number) {
  let x = seed >>> 0;
  return () => {
    x = (Math.imul(x, 1103515245) + 12345) >>> 0;
    return (x >>> 1) & 0x7fffffff;
  };
}

describe('the message (WSPR_message)', () => {
  it('type 1, or types 2/1 and 3 in turn', () => {
    expect(wsprMessage('K1ABC', 'FN42', 37, true, 1)).toBe('K1ABC FN42 37');
    expect(wsprMessage('K1ABC', 'FN42AB', 37, true, 0)).toBe('K1ABC FN42 37');
    expect(wsprMessage('K1ABC', 'FN42AB', 37, false, 1)).toBe('K1ABC FN42 37');
    expect(wsprMessage('K1ABC', 'FN42AB', 37, false, 0)).toBe('<K1ABC> FN42AB 37');
    expect(wsprMessage('PJ4/K1ABC', 'FK52UD', 23, true, 1)).toBe('PJ4/K1ABC 23');
    expect(wsprMessage('PJ4/K1ABC', 'FK52UD', 23, true, 0)).toBe('<PJ4/K1ABC> FK52UD 23');
  });

  it("offers WSJT-X's power list", () => {
    expect(POWERS.map(([d]) => d)).toEqual([0, 3, 7, 10, 13, 17, 20, 23, 27, 30, 33, 37, 40, 43, 47, 50, 53, 57, 60]);
    expect(POWERS[11]).toEqual([37, '5 W']);
  });
});

describe('the driver', () => {
  let sent: { case: string; value: Record<string, unknown> }[];
  beforeEach(() => {
    mem.clear();
    sent = [];
    datatx.attach((m) => {
      sent.push(m as never);
      return 0;
    });
    datatx.setEncoders([{ id: 'wspr' } as never]);
    saveStation({ call: 'K1ABC', locator: 'FN42', name: '', qth: '' } as never);
  });

  const env = { dialHz: () => 14_095_600, source: () => 'WSPR on A' };
  const at = (min: number, s: number) => Date.UTC(2026, 11, 10, 12, min, s);

  it('chooses the next period at the end of a receive period; transmits only with Enable Tx; then receives', () => {
    let now = at(0, 10);
    const t = new WsprTx(1, env, { rand: lcg(1), now: () => now, noTimer: true });
    t.set({ txPct: 100 });
    t.tick();
    expect(t.decision).toBeNull();
    now = at(0, 0) + DECIDE_AT_MS + 100;
    t.tick();
    expect(t.decision).toEqual({ slotMs: at(2, 0), tx: true, dialHz: 14_095_600 });
    // (Enable Tx off: chosen, but nothing asked for)
    expect(sent.filter((m) => m.case === 'dataTx')).toHaveLength(0);
    t.enableTx(true);
    const tx = sent.filter((m) => m.case === 'dataTx');
    expect(tx).toHaveLength(1);
    expect(tx[0]!.value).toMatchObject({ encoder: 'wspr', text: 'K1ABC FN42 37', audioHz: 1500, source: 'WSPR on A' });
    expect((tx[0]!.value.when as { value: bigint }).value).toBe(BigInt(at(2, 0)) * 1_000_000n);
    // (on the air, done: a Tx line)
    const id = tx[0]!.value.id as number;
    datatx.received({ id, state: St.ON_AIR, sent: 'K1ABC FN42 37' } as never);
    expect(t.lines).toEqual([{ periodMs: at(2, 0), freqMhz: 14.0971, message: 'K1ABC FN42 37' }]);
    datatx.received({ id, state: St.DONE } as never);
    // After a transmission the scheduler chooses again (WSJT-X: WSPR_scheduling when one ends): at 100%, transmit.
    now = at(2, 0) + DECIDE_AT_MS + 100;
    t.tick();
    expect(t.decision).toEqual({ slotMs: at(4, 0), tx: true, dialHz: 14_095_600 });
    expect(sent.filter((m) => m.case === 'dataTx')).toHaveLength(2);
    t.dispose();
  });

  it('Tx Next overrides the scheduler (at 0%), and turns Enable Tx on; Halt Tx stops it all', () => {
    let now = at(10, 30);
    const t = new WsprTx(1, env, { rand: lcg(1), now: () => now, noTimer: true });
    t.set({ txPct: 0 });
    t.setTxNext(true);
    expect(t.auto).toBe(true);
    now = at(10, 0) + DECIDE_AT_MS + 100;
    t.tick();
    expect(t.decision?.tx).toBe(true);
    expect(t.txNext).toBe(false);
    expect(sent.filter((m) => m.case === 'dataTx')).toHaveLength(1);
    t.halt();
    expect(t.auto).toBe(false);
    expect(sent.at(-1)).toMatchObject({ case: 'dataTxCancel', value: { now: true } });
    t.dispose();
  });

  it('a 6-character locator not preferring type 1: type 1 first, then type 3', () => {
    saveStation({ call: 'K1ABC', locator: 'FN42AB', name: '', qth: '' } as never);
    let now = at(20, 0) + DECIDE_AT_MS + 100;
    const t = new WsprTx(1, env, { rand: lcg(1), now: () => now, noTimer: true });
    t.set({ txPct: 100, preferType1: false });
    t.enableTx(true);
    const texts = () => sent.filter((m) => m.case === 'dataTx').map((m) => m.value.text);
    expect(texts()).toEqual(['K1ABC FN42 37']);
    datatx.received({ id: sent.at(-1)!.value.id as number, state: St.DONE } as never);
    now = at(24, 0) + DECIDE_AT_MS + 100;
    t.tick();
    expect(texts()).toEqual(['K1ABC FN42 37', '<K1ABC> FN42AB 37']);
    t.dispose();
  });

  it('measures the power through a transmission and, with Auto, reports it on that band from then on', () => {
    let now = at(30, 0) + DECIDE_AT_MS + 100;
    let w = 0.99;
    let drive = 0;
    let dial = 14_095_600;
    const t = new WsprTx(1, { ...env, dialHz: () => dial, powerW: () => w, driveDb: () => drive }, { rand: lcg(1), now: () => now, noTimer: true });
    t.set({ txPct: 100 });
    t.enableTx(true);
    const texts = () => sent.filter((m) => m.case === 'dataTx').map((m) => m.value.text);
    // (nothing measured yet: the rated 5 W at full drive, 37 dBm)
    expect(texts()).toEqual(['K1ABC FN42 37']);
    const id = sent.at(-1)!.value.id as number;
    now = at(32, 1);
    datatx.received({ id, state: St.ON_AIR, sent: 'K1ABC FN42 37' } as never);
    for (let k = 0; k < 400; k++) {
      now += 250;
      t.tick();
    }
    datatx.received({ id, state: St.DONE } as never);
    expect(t.lines[0]!.measuredW).toBeCloseTo(0.99, 3);
    expect(t.s.measured['20 m']!.w).toBeCloseTo(0.99, 3);
    expect(t.s.measured['20 m']!.db).toBe(0);
    expect(t.note).toBe('Sent 37 dBm, measured 0.99 W (30 dBm): 20 m reports 30 dBm from now on');
    expect(t.nextMessage()).toBe('K1ABC FN42 30');
    now = at(32, 0) + DECIDE_AT_MS + 100;
    t.tick();
    expect(texts()).toEqual(['K1ABC FN42 37', 'K1ABC FN42 30']);
    // The drive down 6 dB: the estimate follows it (0.99 W / 4 ≈ 0.25 W: 23.9 dBm, 23)
    drive = -6;
    expect(t.estimate('20 m')!.w).toBeCloseTo(0.2487, 3);
    expect(t.nextMessage()).toBe('K1ABC FN42 23');
    // Another band, unmeasured: the nearest measured band's, the same way
    drive = 0;
    dial = 10_138_700;
    expect(t.reportDbm('30 m')).toMatchObject({ dbm: 30, from: '20 m' });
    expect(t.nextMessage()).toBe('K1ABC FN42 30');
    // Nothing measured anywhere: the rated 5 W at the drive (-6 dB: 1.26 W, 31 dBm: 30)
    drive = -6;
    t.set({ measured: {} });
    expect(t.reportDbm('20 m')).toMatchObject({ dbm: 30, from: 'drive' });
    expect(t.reportDbm('20 m').w).toBeCloseTo(1.256, 3);
    // (Auto off: the choice again)
    t.set({ autoPower: false });
    expect(t.nextMessage()).toBe('K1ABC FN42 37');
    w = 4.25;
    expect(nearestLevel(w)).toBe(37);
    expect(nearestLevel(0.2)).toBe(23);
    expect(nearestLevel(0.001)).toBe(0);
    t.dispose();
  });

  it('band hopping: the coordinated band at the end of each period, a tune-up first where asked, then the transmission', () => {
    saveStation({ call: 'K1ABC', locator: 'FN42', name: '', qth: '' } as never);
    const dials: number[] = [];
    const tunes: boolean[] = [];
    // 16:00 UTC in December at FN42: day. The 16:10 period is 20 m's, 16:12 17 m's, 16:14 15 m's.
    const day = (min: number, sec: number) => Date.UTC(2026, 11, 10, 16, min, sec);
    let now = day(8, 0) + DECIDE_AT_MS + 100;
    let dial = 14_095_600;
    const t = new WsprTx(1, { ...env, dialHz: () => dial, setDial: (hz) => (dials.push(hz), (dial = hz)), tune: (on) => (tunes.push(on), null) }, { rand: lcg(1), random: () => 0, now: () => now, noTimer: true });
    const table = emptyTable();
    table[1] = table[1]!.map((_, i) => i === 5 || i === 7); // 20 and 15 m in the day
    table[TUNE]![7] = true; // 15 m wants a tune-up
    t.set({ hopping: true, hopTable: table, txPct: 100 });
    t.enableTx(true);
    // 16:10: 20 m (already there: no retune), transmit
    expect(t.hop).toEqual({ period: 'Day', band: '20 m' });
    expect(dials).toEqual([]);
    expect(sent.filter((m) => m.case === 'dataTx').map((m) => m.value.dialMhz)).toEqual([14_095_600_000n]);
    datatx.received({ id: sent.at(-1)!.value.id as number, state: St.DONE } as never);
    // 16:12: 17 m isn't ticked: one of the period's bands in a random order (15 m first here), tuned up first
    now = day(10, 0) + DECIDE_AT_MS + 100;
    t.tick();
    expect(t.hop).toEqual({ period: 'Day', band: '15 m' });
    expect(dials).toEqual([21_094_600]);
    // (the carrier once the retune has reached the transmitter)
    expect(tunes).toEqual([]);
    expect(t.tuning).toBe(true);
    now += RETUNE_MS;
    t.tick();
    expect(tunes).toEqual([true]);
    expect(sent.filter((m) => m.case === 'dataTx')).toHaveLength(1);
    now += TUNE_MS;
    t.tick();
    expect(tunes).toEqual([true, false]);
    const last = sent.filter((m) => m.case === 'dataTx').at(-1)!.value;
    expect(last).toMatchObject({ dialMhz: 21_094_600_000n, text: 'K1ABC FN42 37' });
    expect((last.when as { value: bigint }).value).toBe(BigInt(day(12, 0)) * 1_000_000n);
    t.halt();
    t.dispose();
  });
});
