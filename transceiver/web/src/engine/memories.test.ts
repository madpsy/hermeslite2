import { describe, expect, it } from 'vitest';
import { defaultName, full, load, MAX_MEMORIES, remove, save, type Memory, type Store } from './memories';

function store(init: Record<string, string> = {}): Store & { data: Record<string, string> } {
  const data = { ...init };
  return { data, getItem: (k) => data[k] ?? null, setItem: (k, v) => void (data[k] = v) };
}

const m = (name: string, khz: number): Memory => ({ name, freq: String(BigInt(Math.round(khz * 1e6))), mode: 1, lowHz: 100, highHz: 2900 });

describe('memories', () => {
  it('saves, sorts by frequency and replaces by name', () => {
    const s = store();
    save(s, m('net', 14_205));
    save(s, m('40 m', 7_100));
    let l = save(s, m('net', 14_210));
    expect(l.map((x) => x.name)).toEqual(['40 m', 'net']);
    expect(l[1]!.freq).toBe(String(14_210_000_000n));
    l = remove(s, '40 m');
    expect(load(s).map((x) => x.name)).toEqual(['net']);
    expect(l).toHaveLength(1);
  });

  it('names an unnamed memory by its frequency', () => {
    const s = store();
    const l = save(s, m('  ', 14_074));
    expect(l[0]!.name).toBe('14.074.000');
    expect(defaultName(7_030_500_000n)).toBe('7.030.500');
  });

  it('ignores damaged storage', () => {
    expect(load(store({ 'hl2trx.memories': 'not json' }))).toEqual([]);
    expect(load(store({ 'hl2trx.memories': JSON.stringify([{ name: 'x', freq: 'abc' }, m('ok', 3_700)]) })).map((x) => x.name)).toEqual(['ok']);
  });

  it('keeps at most MAX_MEMORIES', () => {
    const s = store();
    for (let i = 0; i < MAX_MEMORIES + 5; i++) save(s, m(`m${i}`, 1_000 + i));
    expect(load(s)).toHaveLength(MAX_MEMORIES);
    // Full: a new one is refused (the list unchanged, nothing else dropped); one of a name kept still replaces.
    expect(full(s, m('new', 1))).toBe(true);
    expect(load(s).some((x) => x.name === `m${MAX_MEMORIES - 1}`)).toBe(true);
    expect(full(s, m('m3', 5))).toBe(false);
  });
});
