import { describe, expect, it } from 'vitest';
import { create } from '@bufbuild/protobuf';
import * as P from './txprofiles';
import { TxAudioSchema, TxProfile, TxSettingsSchema } from '../wire/gen/control_pb';

const settings = (gain: number) =>
  create(TxSettingsSchema, {
    lowHz: 200,
    highHz: 2800,
    audio: create(TxAudioSchema, { micGainDb: gain, compressorOn: true, compressorRatio: 3, eqOn: true, eq: [{ freqHz: 300, gainDb: -3, q: 1 }] as never, fmCtcssHz: 88.5, voiceEqOn: true, voiceEq: [0, 0, 1, 2, 3, 4, 5, 6, 7, 0] }),
  });

describe('tx profiles', () => {
  it('captures and recalls the chain, without the CTCSS tone or the microphone’s correction', () => {
    const n = P.capture('  Rag   chew ', settings(6))!;
    expect(n.name).toBe('Rag chew');
    expect(n.audio.fmCtcssHz).toBeUndefined();
    expect([n.audio.voiceEqOn, n.audio.voiceEq]).toEqual([undefined, undefined]);
    const s = P.recall(n);
    expect(s.profile).toBe(TxProfile.PROFILE_CUSTOM);
    expect([s.lowHz, s.highHz]).toEqual([200, 2800]);
    expect(s.audio?.micGainDb).toBe(6);
    expect(s.audio?.compressorRatio).toBe(3);
    expect(s.audio?.eq.length).toBe(1);
    expect(s.audio?.fmCtcssHz).toBeUndefined();
    // (recalled: the correction in force left as it is)
    expect([s.audio?.voiceEqOn, s.audio?.voiceEq]).toEqual([undefined, []]);
    // A profile saved with one (from before it was left out): still not recalled.
    const old = P.recall({ ...n, audio: { ...n.audio, voiceEqOn: true, voiceEq: [1, 1, 1, 1, 1, 1, 1, 1, 1, 1] } });
    expect([old.audio?.voiceEqOn, old.audio?.voiceEq]).toEqual([undefined, []]);
    expect(P.capture('', settings(1))).toBeNull();
  });
  it('keeps one per name, and the families’ choices follow deletes', () => {
    let p = P.empty();
    p = P.put(p, P.capture('b', settings(1))!);
    p = P.put(p, P.capture('a', settings(2))!);
    p = P.put(p, P.capture('b', settings(3))!);
    expect(p.list.map((x) => x.name)).toEqual(['a', 'b']);
    expect(P.find(p, 'b')!.audio.micGainDb).toBe(3);
    p = P.setDefault(p, 'ssb', 'b');
    expect(P.forFamily(p, 'ssb')?.name).toBe('b');
    expect([P.familiesOf(p, 'b'), P.familiesOf(p, 'a')]).toEqual([['ssb'], []]);
    p = P.remove(p, 'b');
    expect(P.forFamily(p, 'ssb')).toBeUndefined();
  });
  it('exports and imports, refusing what isn’t a profiles file', () => {
    let p = P.put(P.empty(), P.capture('DX pileup', settings(4))!);
    p = P.setDefault(p, 'ssb', 'DX pileup');
    const text = P.exportText(p);
    const r = P.importText(P.empty(), text);
    expect(r.added).toEqual(['DX pileup']);
    expect(P.forFamily(r.profiles, 'ssb')?.audio.micGainDb).toBe(4);
    // Into a browser with its own SSB choice: the profile comes in, the choice stays.
    const mine = P.setDefault(P.put(P.empty(), P.capture('Mine', settings(0))!), 'ssb', 'Mine');
    expect(P.forFamily(P.importText(mine, text).profiles, 'ssb')?.name).toBe('Mine');
    // Bad entries are skipped; bad files refused.
    const bad = JSON.stringify({ format: 'hl2trx-tx-profiles', version: 1, profiles: [{ name: 'x' }, { name: 'ok', lowHz: 1, highHz: 2, audio: { micGainDb: 'loud' } }] });
    expect(P.importText(P.empty(), bad).skipped).toBe(2);
    expect(() => P.importText(P.empty(), '{}')).toThrow('not a TX profiles file');
    expect(() => P.importText(P.empty(), 'nope')).toThrow('not a JSON file');
  });
  it('loads what it saved', () => {
    const store: Record<string, string> = {};
    (globalThis as { localStorage?: unknown }).localStorage = { getItem: (k: string) => store[k] ?? null, setItem: (k: string, v: string) => (store[k] = v) };
    expect(P.load()).toEqual(P.empty());
    const p = P.setDefault(P.put(P.empty(), P.capture('AM', settings(2))!), 'am', 'AM');
    P.save(p);
    expect(P.load()).toEqual(p);
  });
});
