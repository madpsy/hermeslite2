import { create, type MessageInitShape } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { Availability, Mode, RadioInfoSchema, RadioRxState_Phase as Phase, RadioRxStateSchema, ReceiverParamsSchema } from '../wire/gen/control_pb';
import * as H from './hl2rx';
import * as S from './kept';

const mac = (last: number) => new Uint8Array([0x00, 0x1c, 0xc0, 0xa2, 0x3f, last]);
const radio = (id: number, o: MessageInitShape<typeof RadioInfoSchema> = {}) =>
  create(RadioInfoSchema, { radioId: id, name: `R${id}`, mac: mac(id), address: `192.168.1.${60 + id}`, availability: Availability.AVAILABLE, capabilities: 3, ...o });
const rxState = (o: MessageInitShape<typeof RadioRxStateSchema> = {}) => create(RadioRxStateSchema, { radioId: 2, name: 'Garden', beside: 'Shack', phase: Phase.LIVE, ...o });

describe('the radios to choose for a receiver on another HL2', () => {
  it('every one known but the session’s own and those removed, with its address and availability', () => {
    const radios = [
      radio(1, { name: 'Shack', holder: { user: 'me', you: true } as never, availability: Availability.IN_USE }),
      radio(2, { name: 'Garden' }),
      radio(3, { name: 'Loft', availability: Availability.IN_USE, holder: { user: 'alice' } as never }),
      radio(4, { name: 'Barn', availability: Availability.OFFLINE }),
      radio(5, { name: 'Gone', removed: true }),
      radio(6, { name: '', availability: Availability.BUSY_ELSEWHERE }),
      radio(7, { name: 'Odd', availability: Availability.UNSUITABLE, engineReason: 'gateware too old' }),
    ];
    const c = H.choices(radios, 1);
    expect(c.map((x) => [x.radioId, x.name, x.address, x.state, x.ok])).toEqual([
      [2, 'Garden', '192.168.1.62', 'available', true],
      [3, 'Loft', '192.168.1.63', 'in use by alice', false],
      [4, 'Barn', '192.168.1.64', 'offline', false],
      [6, 'HL2 a2:3f:06', '192.168.1.66', 'streaming to another program', false],
      [7, 'Odd', '192.168.1.67', 'gateware too old', false],
    ]);
  });
  it('one of the user’s own (another session) may be chosen; the server decides', () => {
    const c = H.choices([radio(1), radio(2, { availability: Availability.IN_USE, holder: { user: 'me', you: true } as never })], 1);
    expect(c[0]).toMatchObject({ state: 'in use by you', ok: true });
  });
  it('the session radio’s diversity partner is offered (the hold is shared), marked so', () => {
    const c = H.choices([radio(1), radio(2, { availability: Availability.IN_USE, holder: { user: 'me', you: true } as never, diversityWith: 1 })], 1);
    expect(c[0]).toMatchObject({ state: 'held beside your radio', ok: true, marks: ['diversity partner'] });
    // (another radio's partner isn't this session's)
    expect(H.choices([radio(1), radio(2, { diversityWith: 9 })], 1)[0]!.marks).toEqual([]);
  });
  it('receive-only radios marked (set so, or gateware that doesn’t transmit)', () => {
    const c = H.choices([radio(1), radio(2, { receiveOnly: true, capabilities: 2 }), radio(3, { capabilities: 0 }), radio(4)], 1);
    expect(c.map((x) => x.marks)).toEqual([['receive only'], ['receive only'], []]);
  });
  it('needs a radio taken; says when there’s no other', () => {
    expect(H.noneNote([radio(1), radio(2)], null)).toBe('Take a radio first: a receiver on another HL2 runs beside your radio.');
    expect(H.noneNote([radio(1)], 1)).toMatch(/^No other HL2 known/);
    expect(H.noneNote([radio(1), radio(2, { removed: true })], 1)).toMatch(/^No other HL2 known/);
    expect(H.noneNote([radio(1), radio(2)], 1)).toBe('');
  });
});

describe('where a new one starts', () => {
  it('the selected receiver’s tuning within an HL2’s range, else 20 m FT8', () => {
    expect(H.startAt({ hz: 7.074e6, mode: Mode.LSB })).toEqual({ hz: 7.074e6, mode: Mode.LSB, same: true });
    expect(H.startAt({ hz: 50.313e6, mode: Mode.USB })).toEqual({ hz: 14.074e6, mode: Mode.USB, same: false });
    expect(H.startAt(null)).toEqual({ hz: 14.074e6, mode: Mode.USB, same: false });
  });
});

describe('its badge', () => {
  it('the phase in words and its colour', () => {
    expect([H.phaseText(rxState({ phase: Phase.STARTING })), H.phaseClass(rxState({ phase: Phase.STARTING }))]).toEqual(['starting…', 'wait']);
    expect([H.phaseText(rxState()), H.phaseClass(rxState())]).toEqual(['live', 'ok']);
    expect([H.phaseText(rxState({ phase: Phase.ENDED, message: 'offline' })), H.phaseClass(rxState({ phase: Phase.ENDED }))]).toEqual(['ended: offline', 'bad']);
    expect(H.phaseText(rxState({ phase: Phase.ENDED }))).toBe('ended');
  });
  it('the details: beside, its clock, the diversity hold, muted while transmitting', () => {
    expect(H.details(rxState())).toEqual([{ text: 'Beside Shack' }]);
    expect(H.details(rxState({ onClock: true, diversityPartner: true, nearbyTxMuted: true }))).toEqual([
      { text: 'Beside Shack' },
      { text: 'On Shack’s clock (tuned with its frequency calibration)' },
      { text: 'Also Shack’s diversity partner: its receive filters follow Shack’s; on another band this receiver hears through them', warn: true },
      { text: 'Muted while Shack transmits' },
    ]);
    expect(H.details(rxState({ beside: '' }))[0]!.text).toBe('Beside your radio');
  });
  it('its tooltip', () => {
    expect(H.badgeTitle(rxState({ onClock: true }))).toBe('HL2: Garden\nlive\nBeside Shack\nOn Shack’s clock (tuned with its frequency calibration)\nHeld receive only: it never transmits\nClick for its details');
  });
});

describe('kept for when the session’s radio is taken again', () => {
  const params = create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800, binaural: true, keepDuringTx: true });
  const k = H.keptOf('00:1c:c0:a2:3f:01', '00:1c:c0:a2:3f:02', 'Garden', params);
  it('every setting, by the radios’ MACs', () => {
    expect([k.beside, k.mac, k.name]).toEqual(['00:1c:c0:a2:3f:01', '00:1c:c0:a2:3f:02', 'Garden']);
    expect(H.paramsOf(k)).toEqual(params);
    // (beyond an HL2's range, or garbage: none)
    expect(H.paramsOf(H.keptOf(k.beside, k.mac, '', create(ReceiverParamsSchema, { freqMhz: 50_313_000_000n, mode: Mode.USB })))).toBeNull();
    expect(H.paramsOf({ ...k, params: '!!' })).toBeNull();
  });
  it('a stored list checked', () => {
    expect(H.cleanKept('x')).toBeUndefined();
    expect(H.cleanKept([k, { ...k, mac: 'nope' }, { ...k, beside: 1 }, { ...k, params: '' }, null, { ...k, name: 'x'.repeat(99) }])).toEqual([k, { ...k, name: 'x'.repeat(60) }]);
  });
  it('the session radio’s replaced, the others’ kept', () => {
    const other = { ...k, beside: '00:1c:c0:a2:3f:09' };
    const now = { ...k, name: 'Garden 2' };
    expect(H.replaceFor([k, other], k.beside, [now])).toEqual([other, now]);
    expect(H.replaceFor([k, other], k.beside, [])).toEqual([other]);
  });
  it('brought back by the radio’s id now; one whose radio is gone (or removed) dropped; another radio’s left', () => {
    const lost = { ...k, mac: '00:1c:c0:a2:3f:07', name: 'Barn' };
    const elsewhere = { ...k, beside: '00:1c:c0:a2:3f:09' };
    const out = H.toRestore([k, lost, elsewhere], k.beside, [radio(1), radio(12, { mac: mac(2) })]);
    expect(out.back.map((b) => [b.radioId, b.k.name])).toEqual([[12, 'Garden']]);
    expect(out.back[0]!.params).toEqual(params);
    expect(out.gone).toEqual([lost]);
    expect(H.toRestore([k], k.beside, [radio(12, { mac: mac(2), removed: true })]).gone).toEqual([k]);
    expect(H.keptName({ ...lost, name: '' })).toBe('00:1c:c0:a2:3f:07');
  });
  it('the station kept for the radio leaves them out (kept here instead)', () => {
    const none: S.Now = { receivers: {}, mix: {}, locked: {}, selectedRx: null, txRx: null, track: null, rxGain: null };
    const snap = S.snapshot({ ...none, receivers: { 1: { params }, 2: { params, radioRx: rxState() } } }, 0);
    expect(snap.receivers).toHaveLength(1);
  });
});
