import { describe, expect, it } from 'vitest';
import { changed, follow, isShipped, problem, read, stageText, suggest, type MacJob } from './radiomac';

const bytes = (tail: [number, number]) => new Uint8Array([0, 0x1c, 0xc0, 0xa2, ...tail]);
const radios = [
  { radioId: 1, name: 'Bench', mac: bytes([0x13, 0xdd]) },
  { radioId: 2, name: 'Garden', mac: bytes([0x3f, 0x14]) },
];

describe('a radio’s MAC address', () => {
  it('is read from its last two bytes, or all six', () => {
    for (const s of ['3f:16', '3F-16', ' 3f16 ', '00:1c:c0:a2:3f:16', '00-1C-C0-A2-3F-16']) expect(read(s), s).toBe('00:1c:c0:a2:3f:16');
    expect(read('1:2')).toBe('00:1c:c0:a2:01:02');
    for (const s of ['', '3f', '3f:1g', '3f:116', '3f:16:17', '00:1c:c0:a3:3f:16']) expect(read(s), s).toBeNull();
  });

  it('can’t be one that clashes', () => {
    expect(problem('', 1, radios)).toBe('');
    expect(problem('3f:16', 1, radios)).toBe('');
    expect(problem('zz', 1, radios)).toMatch(/hexadecimal/);
    expect(problem('13:dd', 2, radios)).toMatch(/ship with/);
    expect(problem('13:df', 2, radios)).toMatch(/ship with/);
    expect(problem('3f:14', 1, radios)).toMatch(/Garden’s address/);
    expect(problem('3f:14', 2, radios)).toMatch(/already/);
  });

  it('suggested is one nobody has', () => {
    // (13:dd as shipped, then 3f:14 the garden's, then a free one)
    const seq = [0x13, 0xdd, 0x3f, 0x14, 0x3f, 0x16].map((b) => (b - 1) / 254 + 1e-6);
    expect(suggest(radios, () => seq.shift()!)).toBe('3f:16');
    for (let i = 0; i < 200; i++) expect(problem(suggest(radios), 1, radios)).toBe('');
    expect(isShipped('00:1c:c0:a2:13:dd')).toBe(true);
  });

  it('changing is told in words', () => {
    const j: MacJob = { radio: 1, radio_name: 'Bench', from: '00:1c:c0:a2:13:dd', to: '00:1c:c0:a2:3f:16', moves: true, stage: 'done', error: null, stored: true, address: '192.168.1.9', was_at: '192.168.1.8', warnings: [], started_ms: 1, ended_ms: 2 };
    expect(stageText(j)).toBe('Done: Bench is now 00:1c:c0:a2:3f:16, at 192.168.1.9 (it was at 192.168.1.8).');
    expect(stageText({ ...j, moves: false, was_at: null })).toBe('Done: the radio is now 00:1c:c0:a2:3f:16, at 192.168.1.9.');
    expect(stageText({ ...j, stage: 'failed', error: 'why' })).toBe('why');
  });

  it('changed on a radio takes what the session keeps for it along', () => {
    const seen = new Map<number, string>();
    expect(changed(seen, radios)).toEqual([]);
    expect(changed(seen, radios)).toEqual([]);
    const now = [{ ...radios[0]!, mac: bytes([0x3f, 0x16]) }, radios[1]!];
    expect(changed(seen, now)).toEqual([['00:1c:c0:a2:13:dd', '00:1c:c0:a2:3f:16']]);
    expect(changed(seen, now)).toEqual([]);

    const m = new Map([
      ['hl2trx.rxs.00:1c:c0:a2:13:dd', 'mine'],
      ['hl2trx.rxs.00:1c:c0:a2:3f:14', 'theirs'],
      ['hl2trx.lastRadio', '00:1c:c0:a2:13:dd'],
      ['hl2trx.x', 'left'],
    ]);
    const writes: string[] = [];
    const store = { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => (writes.push(k), void m.set(k, v)), removeItem: (k: string) => void m.delete(k) };
    follow(store, Object.fromEntries(m), '00:1c:c0:a2:13:dd', '00:1c:c0:a2:3f:16');
    expect(Object.fromEntries(m)).toEqual({ 'hl2trx.rxs.00:1c:c0:a2:3f:16': 'mine', 'hl2trx.rxs.00:1c:c0:a2:3f:14': 'theirs', 'hl2trx.lastRadio': '00:1c:c0:a2:3f:16', 'hl2trx.x': 'left' });
    expect(writes).toHaveLength(2);
  });
});
