import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { at, filled, leaves } from '../test/fill';
import { TxSettingsSchema } from '../wire/gen/control_pb';
import * as K from './txkept';

const mem = () => {
  const m = new Map<string, string>();
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
};

describe('every transmit setting is remembered', () => {
  // Every field of TxSettings, nested ones too, set to something other than its default: what comes back after a
  // save and a load must be the same, field by field. A field added to the schema later is covered without any
  // change here; it fails until it's kept, or listed in NOT_KEPT with the reason.
  it('each field comes back as it was saved', () => {
    const st = mem();
    const all = filled(TxSettingsSchema);
    K.save(st, 'radio', all, 'voice', 3, 'Mine');
    const k = K.load(st, 'radio');
    const back = create(TxSettingsSchema, { ...k.common, ...k.fam.voice!.s });
    let checked = 0;
    for (const p of leaves(TxSettingsSchema)) {
      if (p.split('.')[0]! in K.NOT_KEPT) continue;
      if (p === 'test.on') {
        // (the test signal's settings are kept; that it was on is not: a reload never transmits)
        expect(at(back, p), p).toBe(false);
        continue;
      }
      expect(at(back, p), `${p} wasn't remembered`).toEqual(at(all, p));
      checked++;
    }
    expect(checked).toBeGreaterThan(40);
    expect(k.fam.voice!.profile).toBe(3);
    expect(k.fam.voice!.named).toBe('Mine');
  });

  it('every field it leaves out is a real field, with a reason', () => {
    const names = TxSettingsSchema.fields.map((f) => f.localName);
    for (const [n, why] of Object.entries(K.NOT_KEPT)) {
      expect(names, n).toContain(n);
      expect(why.length).toBeGreaterThan(5);
    }
    for (const n of K.PER_FAMILY) expect(names, n).toContain(n);
  });

  it('keeps an audio chain for each kind of mode, and the rest once', () => {
    const st = mem();
    const a = filled(TxSettingsSchema);
    K.save(st, 'radio', a, 'voice', 1, null);
    const b = filled(TxSettingsSchema);
    K.save(st, 'radio', b, 'fm', 2, null);
    const k = K.load(st, 'radio');
    expect(k.fam.voice!.s.audio).toEqual(a.audio);
    expect(k.fam.fm!.s.audio).toEqual(b.audio);
    expect(k.common!.driveDb).toBe(b.driveDb);
    // another radio has its own
    expect(K.load(st, 'other')).toEqual({ common: null, fam: {} });
  });

  it('a damaged store is ignored, not thrown on', () => {
    const st = mem();
    st.setItem('hl2trx.tx.radio', '{nope');
    expect(K.load(st, 'radio')).toEqual({ common: null, fam: {} });
    st.setItem('hl2trx.tx.radio', JSON.stringify({ common: '!!', fam: { voice: { s: 5 } } }));
    expect(K.load(st, 'radio')).toEqual({ common: null, fam: {} });
  });
});
