import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});
import { apply } from './catctl';
import * as txctl from './txctl';
import type { CatCommand } from '../wire/gen/control_pb';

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
