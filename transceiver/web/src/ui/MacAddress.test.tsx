// The MAC address section of a radio's row: why anyone would change it, two radios answering with one address, and
// which radio its settings are for.

import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.hoisted(() => {
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {}, clear: () => {}, key: () => null, length: 0 };
});

import { renderToStaticMarkup } from 'react-dom/server';
import { create, type MessageInitShape } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { Availability, RadioInfoSchema } from '../wire/gen/control_pb';
import { MacAddress } from './MacAddress';

const radio = (o: MessageInitShape<typeof RadioInfoSchema> = {}) =>
  create(RadioInfoSchema, { radioId: 1, name: 'Bench', mac: new Uint8Array([0, 0x1c, 0xc0, 0xa2, 0x13, 0xdd]), address: '192.168.1.8', availability: Availability.AVAILABLE, hasSettings: true, ...o });
const html = (o: MessageInitShape<typeof RadioInfoSchema> = {}) => renderToStaticMarkup(<MacAddress r={radio(o)} open={false} />);
const text = (o: MessageInitShape<typeof RadioInfoSchema> = {}) => html(o).replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');

beforeEach(() => {
  const o = { radios: [radio()], bound: null, access: 'full' };
  useStore.setState(o as never);
  Object.assign(useStore.getInitialState(), o);
});

describe('the MAC address section', () => {
  it('says why: they often ship with the same one', () => {
    expect(text()).toContain('often ship from the factory with the same MAC address, 00:1c:c0:a2:13:dd');
    expect(text()).toContain('switched on');
    expect(text()).not.toContain('Two radios are answering');
  });

  it('asks which radio it is when hl2trx knows one by that address', () => {
    expect(text()).toContain('This is Bench, the radio hl2trx knows');
    expect(text()).toContain('Bench ’s settings stay for Bench'.replace(' ’', '’'));
    expect(text({ receiveOnly: true })).toContain('mark it receive only');
    expect(text({ hasSettings: false })).not.toContain('the radio hl2trx knows');
  });

  it('won’t change one of two answering together', () => {
    expect(text({ macTwin: '192.168.1.9' })).toContain('Two radios are answering with this address (at 192.168.1.8 and 192.168.1.9)');
    expect(text({ macTwin: '192.168.1.8' })).toContain('Two radios are answering with this address. Switch off');
    expect(html({ macTwin: '192.168.1.9' })).toMatch(/<button class="btn primary" disabled="">Change/);
  });
});
