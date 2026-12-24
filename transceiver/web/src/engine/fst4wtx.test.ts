import { beforeEach, describe, expect, it, vi } from 'vitest';

const mem = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
});
vi.stubGlobal('window', { setInterval: () => 0, clearInterval: () => {} });

const { Fst4wTx, fst4wMessage, TxChoice } = await import('./fst4wtx');
const datatx = await import('./datatx');
const { saveStation } = await import('./station');
const { DataTxState_State: St } = await import('../wire/gen/control_pb');

describe('the message (WSPR_message, in FST4W)', () => {
  it('is WSPR’s, but no power with the hashed call', () => {
    expect(fst4wMessage('K1ABC', 'FN42AB', 37, true, 0)).toBe('K1ABC FN42 37');
    expect(fst4wMessage('K1ABC', 'FN42AB', 37, false, 1)).toBe('K1ABC FN42 37');
    expect(fst4wMessage('K1ABC', 'FN42AB', 37, false, 0)).toBe('<K1ABC> FN42AB');
    expect(fst4wMessage('PJ4/K1ABC', 'FK52UD', 23, true, 1)).toBe('PJ4/K1ABC 23');
    expect(fst4wMessage('PJ4/K1ABC', 'FK52UD', 23, true, 0)).toBe('<PJ4/K1ABC> FK52UD');
  });
});

describe('which periods (next_tx_state)', () => {
  it('never two in a row under 40%, and the second only put off: the share is kept near', () => {
    let x = 7;
    const c = new TxChoice(() => (x = (x * 16807) % 2147483647) / 2147483647);
    const got = Array.from({ length: 20000 }, () => c.next(30));
    expect(got.some((t, i) => t && got[i - 1])).toBe(false);
    expect(got.filter(Boolean).length / got.length).toBeGreaterThan(0.24);
    expect(got.filter(Boolean).length / got.length).toBeLessThan(0.31);
  });
  it('one put off goes in the period after, whatever the draw', () => {
    const draws = [0.1, 0.1, 0.99, 0.99];
    const c = new TxChoice(() => draws.shift()!);
    expect([c.next(30), c.next(30), c.next(30), c.next(30)]).toEqual([true, false, true, false]);
  });
  it('0% never, 100% always', () => {
    const c = new TxChoice(() => 0);
    expect([c.next(0), c.next(0), c.next(100), c.next(100)]).toEqual([false, false, true, true]);
  });
});

describe('the driver', () => {
  let sent: { case: string; value: Record<string, unknown> }[];
  const T = Date.UTC(2026, 11, 10, 12);
  let now: number;
  let period: 120 | 300 | 900 | 1800;
  let dial: number;
  let over: number;
  beforeEach(() => {
    mem.clear();
    sent = [];
    now = T;
    period = 300;
    dial = 474_200;
    over = 600;
    datatx.attach((m) => {
      sent.push(m as never);
      return 0;
    });
    datatx.setEncoders([{ id: 'fst4w-300' } as never]);
    saveStation({ call: 'K1ABC', locator: 'FN42', name: '', qth: '' } as never);
  });
  const make = (env = {}) => new Fst4wTx(1, { dialHz: () => dial, period: () => period, source: () => 'FST4W on A', overS: () => over, ...env }, { random: () => 0, now: () => now, noTimer: true });
  const asked = () => sent.filter((m) => m.case === 'dataTx').map((m) => m.value);
  const to = (t: InstanceType<typeof Fst4wTx>, s: number) => ((now = T + s * 1000), t.tick());

  it('decides once its period has been decoded, asks for the slot, and only with Enable Tx', () => {
    const t = make();
    t.set({ txPct: 100 });
    to(t, 288);
    expect(t.decision).toBeNull();
    to(t, 289);
    expect(t.decision).toEqual({ slotMs: T + 300_000, periodMs: 300_000, tx: true });
    expect(asked()).toHaveLength(0);
    t.enableTx(true);
    expect(asked()).toHaveLength(1);
    expect(asked()[0]).toMatchObject({ encoder: 'fst4w-300', text: 'K1ABC FN42 37', audioHz: 1500, source: 'FST4W on A' });
    expect((asked()[0]!.when as { value: bigint }).value).toBe(BigInt(T + 300_000) * 1_000_000n);
    const id = asked()[0]!.id as number;
    datatx.received({ id, state: St.ON_AIR, sent: 'K1ABC FN42 37' } as never);
    expect(t.lines).toEqual([{ periodMs: T + 300_000, hz: 475_700, message: 'K1ABC FN42 37' }]);
    datatx.received({ id, state: St.DONE } as never);
    // (the same slot isn't asked for twice)
    to(t, 300.5);
    expect(asked()).toHaveLength(1);
    to(t, 589);
    expect(asked()).toHaveLength(2);
    t.dispose();
  });

  it('too late into its slot, nothing is asked for', () => {
    const t = make();
    t.set({ txPct: 100 });
    to(t, 289);
    to(t, 301.5);
    t.enableTx(true);
    expect(asked()).toHaveLength(0);
    t.dispose();
  });

  it('Tx Next at 0%; Halt stops it at once and turns both off', () => {
    const t = make();
    t.set({ txPct: 0 });
    t.setTxNext(true);
    expect(t.auto).toBe(true);
    to(t, 289);
    expect([asked().length, t.txNext]).toEqual([1, false]);
    t.halt();
    expect([t.auto, t.cur]).toEqual([false, null]);
    expect(sent.at(-1)).toMatchObject({ case: 'dataTxCancel', value: { now: true } });
    t.dispose();
  });

  it('Tx Next goes off with Enable Tx: turned on again later, the percentage decides', () => {
    const t = make();
    t.set({ txPct: 0 });
    t.setTxNext(true);
    t.enableTx(false);
    expect(t.txNext).toBe(false);
    t.enableTx(true);
    to(t, 289);
    expect(asked()).toHaveLength(0);
    t.dispose();
  });

  it('another period: what was asked for in the old one is off, and the new one’s own is chosen', () => {
    const t = make();
    t.set({ txPct: 100 });
    t.enableTx(true);
    to(t, 289);
    expect(t.cur?.slotMs).toBe(T + 300_000);
    period = 900;
    to(t, 290);
    expect([t.cur, t.decision]).toEqual([null, null]);
    expect(sent.at(-1)?.case).toBe('dataTxCancel');
    to(t, 895);
    expect(asked().at(-1)).toMatchObject({ encoder: 'fst4w-900' });
    t.dispose();
  });

  it('Enable Tx off drops one only asked for, not one on the air', () => {
    const t = make();
    t.set({ txPct: 100 });
    t.enableTx(true);
    to(t, 289);
    t.enableTx(false);
    expect(t.cur).toBeNull();
    t.enableTx(true);
    datatx.received({ id: asked().at(-1)!.id as number, state: St.ON_AIR, sent: '' } as never);
    t.enableTx(false);
    expect(t.cur?.state).toBe('onair');
    t.dispose();
  });

  it('says a period the transmitter’s time-out is too short for', () => {
    const t = make();
    expect(t.tooLong()).toBe('');
    period = 900;
    expect(t.tooLong()).toBe('Receiving only: 15 min periods key the radio for longer than its time-out (10 min; Radios → Transmit limits)');
    over = 245;
    period = 300;
    expect(t.tooLong()).toMatch(/5 min periods .* \(4.1 min/);
    over = NaN;
    expect(t.tooLong()).toBe('');
    t.dispose();
  });

  it('a refusal is said; no call or no transmitter: why, and nothing asked for', () => {
    const t = make();
    t.set({ txPct: 100 });
    t.enableTx(true);
    to(t, 289);
    datatx.received({ id: asked()[0]!.id as number, state: St.REFUSED, reason: 'out of band' } as never);
    expect([t.note, t.cur]).toEqual(['out of band', null]);
    to(t, 289.5);
    expect(asked()).toHaveLength(1);
    saveStation({ call: '', locator: '', name: '', qth: '' } as never);
    to(t, 589);
    expect(asked()).toHaveLength(1);
    expect(t.note).toMatch(/call and locator/);
    t.dispose();
  });

  it('measures its power, by band (630 m too), and reports it from then on', () => {
    const t = make({ powerW: () => 0.2, driveDb: () => 0 });
    t.set({ txPct: 100 });
    expect(t.nextMessage()).toBe('K1ABC FN42 37');
    t.enableTx(true);
    to(t, 289);
    const id = asked()[0]!.id as number;
    now = T + 301_000;
    datatx.received({ id, state: St.ON_AIR, sent: 'K1ABC FN42 37' } as never);
    for (let s = 302; s < 320; s++) to(t, s);
    datatx.received({ id, state: St.DONE } as never);
    expect(t.lines[0]!.measuredW).toBeCloseTo(0.2, 6);
    expect(t.reportDbm('630 m')).toMatchObject({ dbm: 23, from: '630 m' });
    // (another band: the nearest's; the drive since)
    expect(t.reportDbm('2200 m')).toMatchObject({ dbm: 23, from: '630 m' });
    expect(t.note).toMatch(/Sent 37 dBm, measured 0.20 W \(23 dBm\): 630 m reports 23 dBm/);
    t.dispose();
  });
});
