// The badge of an UberSDR receiver that wants a human check: a link to do it, and nothing to resume.
import { create } from '@bufbuild/protobuf';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { ReceiverStateSchema, UbersdrRxState_Phase as Phase } from '../wire/gen/control_pb';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {}, key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { baseURI: 'https://hl2trx.local:8443/' };
});
const { UbersdrBadge } = await import('./Ubersdr');

const badge = (o: object) =>
  renderToStaticMarkup(<UbersdrBadge r={create(ReceiverStateSchema, { receiverId: 1, ubersdr: { label: 'M0ABC', url: 'https://sdr.example', ...o } } as never)} update={() => {}} />);

it('links to the receiver’s check, in a new tab', () => {
  const h = badge({ phase: Phase.CHECK, message: 'wants a quick human check first', checkUrl: 'https://sdr.example/human?c=abc' });
  expect(h).toContain('href="https://sdr.example/human?c=abc" target="_blank" rel="noopener noreferrer"');
  expect(h).toContain('wants a quick human check first');
  expect(h).not.toContain('Resume');
  expect(badge({ phase: Phase.LIVE })).not.toContain('Do the check');
});
