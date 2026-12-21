import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});
import { apply, pusher } from './catctl';
import * as txctl from './txctl';
import { create } from '@bufbuild/protobuf';
import { CatStateSchema, type CatCommand, type CatState } from '../wire/gen/control_pb';

describe('CAT: CW text (MQTT)', () => {
  it('goes to the transmitter as the page’s own CW text does, its refusals said', async () => {
    const sent: [string, number][] = [];
    let stopped = 0;
    let why: string | null = null;
    txctl.register({ cwSend: (t: string, w: number) => (why === null && sent.push([t, w]), why), cwStop: () => void stopped++ } as unknown as txctl.TxCtl);
    const cmd = (value: object) => ({ id: 1, op: { case: 'cw', value } }) as unknown as CatCommand;
    expect(await apply(cmd({ text: 'CQ', wpm: 25, stop: false }))).toEqual([0, '']);
    expect(sent).toEqual([['CQ', 25]]);
    why = 'the transmitter isn’t in CW';
    const r = await apply(cmd({ text: 'CQ', wpm: 0, stop: false }));
    expect(r[1]).toBe('the transmitter isn’t in CW');
    expect(r[0]).toBeLessThan(0);
    expect(await apply(cmd({ text: '', wpm: 0, stop: true }))).toEqual([0, '']);
    expect(stopped).toBe(1);
    txctl.register(null);
    expect((await apply(cmd({ text: 'CQ', wpm: 0, stop: false })))[1]).toBe('no transmitter');
  });
});

describe('CAT: the state told the server', () => {
  const st = (o: Partial<Omit<CatState, '$typeName' | '$unknown'>>) => create(CatStateSchema, { on: true, rxHz: 14_074_000n, rxMode: 'PKTUSB', strengthDb: -3, ...o });
  const setup = () => {
    let cur: CatState | null = st({});
    let t = 0;
    const sent: CatState[] = [];
    const p = pusher(() => cur, (s) => sent.push(s), 100, () => t);
    return { p, sent, set: (s: CatState | null) => (cur = s), at: (ms: number) => (t = ms) };
  };

  it('tells a frequency, mode or PTT change at once, however soon after the last', () => {
    const { p, sent, set, at } = setup();
    p.look();
    at(1);
    set(st({ rxHz: 14_075_000n }));
    p.look();
    at(2);
    set(st({ rxHz: 14_075_000n, rxMode: 'USB' }));
    p.look();
    at(3);
    set(st({ rxHz: 14_075_000n, rxMode: 'USB', ptt: true }));
    p.look();
    expect(sent.map((s) => [s.rxHz, s.rxMode, s.ptt])).toEqual([
      [14_074_000n, 'PKTUSB', false],
      [14_075_000n, 'PKTUSB', false],
      [14_075_000n, 'USB', false],
      [14_075_000n, 'USB', true],
    ]);
  });

  it('tells the meters alone at most every 100 ms, and the latest once due', () => {
    const { p, sent, set, at } = setup();
    p.look();
    at(40);
    set(st({ strengthDb: 2 }));
    p.look();
    expect(sent.length).toBe(1);
    at(99);
    set(st({ strengthDb: 5 }));
    p.look();
    expect(sent.length).toBe(1);
    at(100);
    p.look();
    expect(sent.map((s) => s.strengthDb)).toEqual([-3, 5]);
  });

  it('tells nothing unchanged, nothing while there is nothing to tell, and once a turn when asked soon', async () => {
    const { p, sent, set, at } = setup();
    p.look();
    at(500);
    p.look();
    expect(sent.length).toBe(1);
    set(null);
    p.look();
    expect(sent.length).toBe(1);
    set(st({ rxHz: 7_074_000n }));
    p.soon();
    p.soon();
    p.soon();
    expect(sent.length).toBe(1);
    await Promise.resolve();
    expect(sent.map((s) => s.rxHz)).toEqual([14_074_000n, 7_074_000n]);
  });
});
