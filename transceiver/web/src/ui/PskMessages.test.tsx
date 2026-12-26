// The PSK window's messages, the whole window drawn: a contest's logbook brings the contest's set, sending its exchange
// with the logbook's serial; an everyday one the chat's.

import { afterAll, beforeEach, expect, it, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
// (drawn on a server, a store followed without a server's state gives its own)
vi.mock('react', async (real) => {
  const r = await real<typeof import('react')>();
  return { ...r, useSyncExternalStore: ((s, g, h) => r.useSyncExternalStore(s, g, h ?? g)) as typeof r.useSyncExternalStore };
});
vi.mock('./Dock', () => ({}));
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
import * as D from '../engine/decoders/spec';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as M from '../engine/cwmem';
import { saveStation } from '../engine/station';
import { useStore } from '../store';
import { Mode } from '../wire/gen/control_pb';
import { PskWindow } from './PskWindow';

const n = 2; // (QSOs in the contest's logbook already)
const idx = { version: 1, id: [1, 2], book: Array(n).fill(2), call: ['G4AAA', 'G4BBB'], at: [1, 2], band: ['80m', '80m'], mode: ['RTTY', 'PSK63'], grid: ['', ''] } as LF.Index;
const book = (id: number, contest: string, exch?: string) => ({ id, name: 'x', station_call: 'M0XYZ', operator: '', my_grid: 'IO91', contest, settings: exch ? { exch } : {}, count: 0, created_ms: 0, last_ms: 0 }) as LB.Book;
const draw = (b: LB.Book) => {
  Object.assign(LB.useLog.getInitialState(), { books: [b], active: b.id, call: 'M0XYZ', lookup: LF.lookupOf(idx) });
  LB.useLog.setState(LB.useLog.getInitialState());
  return renderToStaticMarkup(<PskWindow rx={1} />);
};
beforeEach(() => {
  saveStation({ call: 'M0XYZ', locator: 'IO91' });
  M.setCall('G4ABC', M.PSK_BOOK);
  Object.assign(useStore.getInitialState(), {
    receivers: { 1: { params: { mode: Mode.USB, freqHz: 3_580_000, lowHz: 100, highHz: 3100 } } },
    decoders: { 1: { kind: 'psk', lossless: false, shown: true, opts: D.cleanPsk({ mode: 'psk63' }) } },
  });
});
afterAll(() => M.setCall('', M.PSK_BOOK));

it('a contest’s logbook: the exchange with its next serial, TU; the switch at Contest', () => {
  const h = draw(book(2, 'RSGB-AFS-DATA', '#'));
  expect(h).toMatch(/aria-checked="true"[^>]*>Contest</);
  expect(h).toContain('G4ABC 599 003 003 G4ABC');
  expect(h).toContain('CQ TEST M0XYZ M0XYZ CQ');
  expect(h).not.toContain('pse k');
});
it('an everyday one: the chat’s', () => {
  const h = draw(book(1, ''));
  expect(h).toMatch(/aria-checked="true"[^>]*>Chat</);
  expect(h).toContain('pse k');
  expect(h).not.toContain('CQ TEST M0XYZ');
});
