import { describe, expect, it } from 'vitest';
import { create } from '@bufbuild/protobuf';
import { Availability, HolderSchema, RadioInfoSchema, UnbindReason } from '../wire/gen/control_pb';
import { autoTake, canSteal, lastAfter, takenBy } from './steal';

const MAC = new Uint8Array([0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15]);
const LAST = '00:1c:c0:a2:3f:15';
const radio = (availability: Availability, extra = {}) => create(RadioInfoSchema, { radioId: 7, name: 'HL2 3f:15', mac: MAC, availability, ...extra });

describe('a stolen radio', () => {
  it('names who took it; any other loss names no one', () => {
    expect(takenBy({ reason: UnbindReason.STOLEN, by: 'contest' })).toBe('contest');
    expect(takenBy({ reason: UnbindReason.STOLEN, by: '' })).toBe('another session');
    for (const reason of [UnbindReason.RELEASED, UnbindReason.SWITCHED, UnbindReason.RADIO_LOST, UnbindReason.SERVER_STOPPING]) expect(takenBy({ reason, by: '' })).toBeNull();
  });

  it('is not taken back by itself, even once it is free again', () => {
    // Lost any other way, the page takes it back when it's free (a reconnect, a reload).
    const kept = lastAfter({ reason: UnbindReason.RADIO_LOST, by: '' }, LAST);
    expect(kept).toBe(LAST);
    expect(autoTake([radio(Availability.AVAILABLE)], kept)?.radioId).toBe(7);
    expect(autoTake([radio(Availability.IN_USE)], kept)).toBeUndefined();
    // (still this session's, held a while after its pages went: given straight back; another session's: not)
    expect(autoTake([radio(Availability.IN_USE, { holder: create(HolderSchema, { user: 'TXer', you: true }) })], kept)?.radioId).toBe(7);
    expect(autoTake([radio(Availability.IN_USE, { holder: create(HolderSchema, { user: 'contest' }) })], kept)).toBeUndefined();
    // Stolen: forgotten, so not even when the thief lets it go.
    const after = lastAfter({ reason: UnbindReason.STOLEN, by: 'contest' }, LAST);
    expect(after).toBe('');
    expect(autoTake([radio(Availability.AVAILABLE)], after)).toBeUndefined();
  });

  it('is offered for stealing only when another session holds it, to a page that may', () => {
    const theirs = radio(Availability.IN_USE, { holder: create(HolderSchema, { user: 'contest' }) });
    expect(canSteal(theirs, 'full')).toBe(true);
    expect(canSteal(theirs, 'listen')).toBe(false);
    expect(canSteal(radio(Availability.IN_USE, { holder: create(HolderSchema, { user: 'me', you: true }) }), 'full')).toBe(false);
    expect(canSteal(radio(Availability.IN_USE, { engineReason: 'starting' }), 'full')).toBe(false);
    expect(canSteal(radio(Availability.AVAILABLE), 'full')).toBe(false);
  });
});
