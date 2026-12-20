// The RF gain control: this session's own radio's, or another HL2's held beside it (the selected receiver's radio, in
// the bar; A's and B's in the Diversity window), each set on its own radio.

import { beforeEach, describe, expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { create, type MessageInitShape } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { GainMode, ReceiverStateSchema, RadioRxStateSchema, RxGainStateSchema } from '../wire/gen/control_pb';
import { GainControl, gainName, gainOf, gainRadioOf, gainSet } from './Gain';

const gain = (o: MessageInitShape<typeof RxGainStateSchema>) => create(RxGainStateSchema, o);
const text = (el: React.ReactElement) =>
  renderToStaticMarkup(el)
    .replace(/<[^>]+>/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();

beforeEach(() => {
  useStore.setState({
    bound: 1,
    selectedRx: 5,
    receivers: {
      5: create(ReceiverStateSchema, { receiverId: 5 }),
      6: create(ReceiverStateSchema, { receiverId: 6, radioRx: create(RadioRxStateSchema, { radioId: 2, name: 'HL2 .70' }) }),
    },
    rxGain: gain({ mode: GainMode.AGC, gainDb: 30, own: true, radioId: 1 }),
    rxGains: { 2: gain({ mode: GainMode.MANUAL, gainDb: 18, radioId: 2, radioName: 'HL2 .70' }) },
  });
});

describe('which radio', () => {
  it("is this session's own unless the selected receiver runs on another HL2 whose gain has come", () => {
    expect(gainRadioOf(useStore.getState())).toBe(0);
    useStore.setState({ selectedRx: 6 });
    expect(gainRadioOf(useStore.getState())).toBe(2);
    // (no gain from it yet: still its own)
    useStore.setState({ rxGains: {} });
    expect(gainRadioOf(useStore.getState())).toBe(0);
  });

  it('reads each radio as last sent; its own by 0 or its id', () => {
    const s = useStore.getState();
    expect(gainOf(s, 0)?.gainDb).toBe(30);
    expect(gainOf(s, 1)?.gainDb).toBe(30);
    expect(gainOf(s, 2)?.gainDb).toBe(18);
    expect(gainOf(s, 3)).toBeNull();
  });
});

describe('the control', () => {
  it("says the radio when it isn't this session's own", () => {
    const s = useStore.getState();
    expect(gainName(true, gainOf(s, 0), 0)).toBe('RF gain');
    expect(gainName(false, gainOf(s, 2), 2)).toBe('RF gain · HL2 .70');
    expect(gainName(false, null, 3)).toBe('RF gain · radio 3');
    // (the Diversity window names A and B its own way)
    expect(text(<GainControl radioId={2} label="B HL2 .70" />)).toContain('B HL2 .70');
  });

  it('sets its own radio: 0 for this session’s, else the radio held beside it', () => {
    const a = gainSet(2, 1, GainMode.AGC);
    expect([a.case, a.value.radioId, a.value.mode, a.value.gainDb]).toEqual(['rxGainSet', 2, GainMode.AGC, undefined]);
    const m = gainSet(1, 1, GainMode.MANUAL, 20);
    expect([m.value.radioId, m.value.gainDb]).toEqual([0, 20]);
    expect(gainSet(0, 1, GainMode.MANUAL, 7).value.radioId).toBe(0);
  });
});
