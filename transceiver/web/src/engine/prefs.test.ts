import { describe, expect, it } from 'vitest';
import * as P from './prefs';
import { VOX_DEFAULTS, voxKept } from './vox';

const mem = () => {
  const m = new Map<string, string>();
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), m };
};

// Every entry of PREFS, without naming any: one added later is covered here as it is.
const names = Object.keys(P.PREFS) as P.PrefName[];

describe('every page setting is remembered', () => {
  it.each(names)('%s: a value other than the default comes back', (n) => {
    const st = mem();
    const pref = P.PREFS[n];
    expect(pref.sample, `${n}: its sample must differ from the default`).not.toEqual(pref.def);
    expect(P.get(n, st)).toEqual(pref.def);
    P.put(n, pref.sample as never, st);
    expect(P.get(n, st), `${n} wasn't remembered`).toEqual(pref.sample);
  });

  it.each(names)('%s: a damaged value gives the default', (n) => {
    const st = mem();
    st.setItem(P.PREFS[n].key, '{"broken": ');
    const v = P.get(n, st);
    expect(v === P.PREFS[n].def || typeof v === typeof P.PREFS[n].def).toBe(true);
    st.setItem(P.PREFS[n].key, JSON.stringify({ not: 'a setting' }));
    expect(P.get(n, st)).toEqual(P.PREFS[n].def);
  });

  it.each(names)('%s: every field of a structure is tested (its sample differs from the default in each)', (n) => {
    const { def, sample } = P.PREFS[n] as { def: unknown; sample: unknown };
    if (!def || typeof def !== 'object') return;
    for (const k of Object.keys(def)) expect((sample as Record<string, unknown>)[k], `${n}.${k}`).not.toEqual((def as Record<string, unknown>)[k]);
  });

  it('no two settings share a key', () => {
    const keys = names.map((n) => P.PREFS[n].key);
    expect(new Set(keys).size).toBe(keys.length);
  });

  it('VOX is never kept on: not as it’s stored, nor from a page of before that kept it', () => {
    const st = mem();
    st.setItem('hl2trx.vox', JSON.stringify({ on: true, thresholdDb: -40, hangMs: 1200 }));
    const v = P.get('vox', st);
    expect('on' in v).toBe(false);
    expect([v.thresholdDb, v.hangMs]).toEqual([-40, 1200]);
    P.put('vox', voxKept({ ...VOX_DEFAULTS, on: true }), st);
    expect(st.getItem('hl2trx.vox')).not.toContain('"on"');
  });

  it('reads what was kept before this module (plain strings, "1"/"0")', () => {
    const st = mem();
    st.setItem('hl2trx.lineRate', '20');
    st.setItem('hl2trx.pttLock', '1');
    st.setItem('hl2trx.psAuto', '0');
    st.setItem('hl2trx.codec', 'pcm48');
    st.setItem('hl2trx.xvtr', '2m');
    expect([P.get('lineRate', st), P.get('pttLock', st), P.get('psAuto', st), P.get('codec', st), P.get('xvtr', st)]).toEqual([20, true, false, 'pcm48', '2m']);
  });
});
