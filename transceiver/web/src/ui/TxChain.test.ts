import { describe, expect, it } from 'vitest';
import { create } from '@bufbuild/protobuf';
import { TxAudioSchema, TxStatusSchema } from '../wire/gen/control_pb';
import { barOf, STAGES } from './TxChain';

describe('the transmit chain strip', () => {
  it('every stage reads a status field and switches a real setting', () => {
    const st = create(TxStatusSchema);
    const a = create(TxAudioSchema);
    for (const d of STAGES) {
      expect(typeof d.value(st), d.id).toBe('number');
      if (d.toggle) {
        const on = d.toggle(a, true);
        const k = Object.keys(on)[0]!;
        expect(TxAudioSchema.fields.some((f) => f.localName === k), `${d.id}: ${k}`).toBe(true);
        expect(d.on({ ...a, ...on } as never), d.id).toBe(true);
      }
    }
  });

  it('bars: a level from its floor, a cut or a lift by its size', () => {
    const by = (id: string) => STAGES.find((d) => d.id === id)!;
    expect(barOf(by('out'), -20)).toEqual({ pos: 0.5, text: '-20' });
    expect(barOf(by('compressor'), -10)).toEqual({ pos: 0.5, text: '−10' });
    expect(barOf(by('bass'), 3)).toEqual({ pos: 0.25, text: '+3.0' });
    expect(barOf(by('leveller'), -4.2)).toEqual({ pos: 0, text: '−4.2' });
    expect(barOf(by('alc'), 0)).toEqual({ pos: 0, text: '0' });
    expect(barOf(by('compressor'), -99).pos).toBe(1);
    expect(barOf(by('mic'), Number.NaN).text).toBe('—');
  });
});
