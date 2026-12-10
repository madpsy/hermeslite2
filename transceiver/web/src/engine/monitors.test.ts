import { describe, expect, it } from 'vitest';
import * as mon from './monitors';

const mem = () => {
  const m = new Map<string, string>();
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
};
const layout = { panes: [{ key: 1, center: 7.1e6, span: 200e3 }, { key: 2, center: 14.175e6, span: 350e3 }], focus: 2 };
const rx = { freq: 7.074e6, mode: 1, lowHz: -2800, highHz: -100, strip: { level: 0.7, pan: -1, mute: false, solo: false } };

describe('monitoring layouts', () => {
  it('save, replace by name, list sorted, remove', () => {
    const s = mem();
    mon.save(s, { name: 'Weekend', layout, receivers: [rx] });
    mon.save(s, { name: 'DX', layout, receivers: [] });
    let l = mon.save(s, { name: 'Weekend', layout, receivers: [rx, { ...rx, freq: 14.2e6 }] });
    expect(l.map((m) => m.name)).toEqual(['DX', 'Weekend']);
    expect(l[1]!.receivers).toHaveLength(2);
    l = mon.remove(s, 'DX');
    expect(mon.load(s)).toEqual(l);
    expect(l.map((m) => m.name)).toEqual(['Weekend']);
  });
  it('drops what is not a layout, and clamps the mix', () => {
    expect(mon.cleanMonitor({ name: 'x', layout: { panes: [] }, receivers: [] })).toBeNull();
    expect(mon.cleanMonitor({ name: ' ', layout, receivers: [] })).toBeNull();
    const m = mon.cleanMonitor({ name: 'a', layout, receivers: [{ ...rx, strip: { level: 9, pan: -3, mute: 'yes' } }, { freq: 'x' }] })!;
    expect(m.receivers).toEqual([{ ...rx, strip: { level: 1.5, pan: -1, mute: false, solo: false } }]);
  });
  it('survives a damaged store', () => {
    const s = mem();
    s.setItem('hl2trx.monitors', '{not json');
    expect(mon.load(s)).toEqual([]);
  });
});
