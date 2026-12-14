import { describe, expect, it } from 'vitest';
import { apply, KEEP, request } from './reset';
import { PREFS } from './prefs';

function mem(): Storage {
  const m = new Map<string, string>();
  return {
    getItem: (k) => m.get(k) ?? null,
    setItem: (k, v) => void m.set(k, String(v)),
    removeItem: (k) => void m.delete(k),
    clear: () => m.clear(),
    key: (i) => [...m.keys()][i] ?? null,
    get length() {
      return m.size;
    },
  };
}

/** Every storage key the source names (a key added later is in here without a change). */
function sourceKeys(): Set<string> {
  const out = new Set<string>();
  const files = import.meta.glob<string>(['../**/*.ts', '../**/*.tsx', '!../**/*.test.ts', '!../**/*.test.tsx'], { query: '?raw', import: 'default', eager: true });
  for (const text of Object.values(files)) {
    for (const m of text.matchAll(/['`]hl2trx\.([A-Za-z.]+?)(\$\{)?['`.]/g)) out.add(`hl2trx.${m[1]}${m[2] ? '00:1c:c0:a2:3f:15' : ''}`);
  }
  return out;
}

describe('reset to defaults', () => {
  it('removes every setting, and keeps only what was made', () => {
    const st = mem();
    const keys = new Set([...sourceKeys(), ...Object.values(PREFS).map((p) => p.key)]);
    expect(keys.size).toBeGreaterThan(30);
    for (const k of keys) st.setItem(k, '"x"');
    request(st);
    apply(st);
    const left = Array.from({ length: st.length }, (_, i) => st.key(i)!).sort();
    expect(left).toEqual(Object.keys(KEEP).filter((k) => keys.has(k)).sort());
  });

  it('what it keeps are real keys', () => {
    const keys = sourceKeys();
    for (const k of Object.keys(KEEP)) expect(keys.has(k), k).toBe(true);
  });

  it('does nothing unless asked, and only once', () => {
    const st = mem();
    st.setItem('hl2trx.volume', '0.1');
    st.setItem('other.app', '1');
    expect(apply(st)).toEqual([]);
    request(st);
    expect(apply(st).sort()).toEqual(['hl2trx.resetPending', 'hl2trx.volume']);
    expect(st.getItem('other.app')).toBe('1');
    st.setItem('hl2trx.volume', '0.2');
    expect(apply(st)).toEqual([]);
  });
});
