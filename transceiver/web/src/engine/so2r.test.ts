import { describe, expect, it } from 'vitest';
import { create } from '@bufbuild/protobuf';
import { So2rStateSchema, type So2rState } from '../wire/gen/control_pb';
import * as S from './so2r';

const st = (o: Partial<Omit<So2rState, '$typeName' | '$unknown'>> = {}) =>
  create(So2rStateSchema, { enabled: true, me: 1, radio1: 'HL2 A', radio2: 'HL2 B', txFocus: 1, rx: 'RX1', ...o });

describe('SO2R in the page', () => {
  it('places this window\'s radio over the mix: muted, one ear, or as mixed', () => {
    const g = { gain: 0.8, pan: 0.3 };
    expect(S.place(g, st({ mute: true }))).toEqual({ gain: 0, pan: 0.3 });
    expect(S.place(g, st({ pan: -1 }))).toEqual({ gain: 0.8, pan: -1 });
    expect(S.place(g, st({ pan: 1 }))).toEqual({ gain: 0.8, pan: 1 });
    expect(S.place(g, st({ pan: 0 }))).toBe(g);
    // off, or this window not one of the pair: the mix untouched
    expect(S.place(g, st({ enabled: false, mute: true }))).toBe(g);
    expect(S.place(g, st({ me: 0, mute: true }))).toBe(g);
    expect(S.place(g, null)).toBe(g);
  });

  it('the chip says the focus and when the other radio is on the air', () => {
    expect(S.chip(st({ enabled: false }))).toBeNull();
    const a = S.chip(st({ txFocus: 2, rx: 'RX1S', pan: -1, transmitting: 2 }))!;
    expect(a.text).toBe('TX2 RX1S');
    expect(a).toMatchObject({ otherTx: true, meTx: false, hasTx: false });
    expect(a.title).toContain('this one may not transmit');
    expect(a.title).toContain('left ear');
    const b = S.chip(st({ me: 2, txFocus: 2, transmitting: 2, mute: false, otrsp: true, otrspPort: 60000, otrspClients: 1 }))!;
    expect(b).toMatchObject({ otherTx: false, meTx: true, hasTx: true });
    expect(b.title).toContain('OTRSP on port 60000, 1 connected');
    const c = S.chip(st({ me: 0, transmitting: 1 }))!;
    expect(c).toMatchObject({ otherTx: false, meTx: false, hasTx: false });
    expect(c.title).toContain('not one of the pair');
    expect(S.chip(st({ me: 2, mute: true }))!.title).toContain('muted here');
  });

  it('every RX focus explained, the other radio', () => {
    expect(S.RX_MODES.every((m) => S.RX_TEXT[m].length > 0)).toBe(true);
    expect([S.other(1), S.other(2)]).toEqual([2, 1]);
    expect(S.mine(st())).not.toBeNull();
    expect(S.mine(st({ me: 3 }))).toBeNull();
  });
});
