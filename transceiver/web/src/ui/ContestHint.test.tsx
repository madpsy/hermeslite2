// What the logbook's form says of a contest by its name: the RSGB's rules for dupes and the Cabrillo log go by it.

import { expect, it, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
vi.mock('./Dock', () => ({}));
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
import type * as LB from '../engine/logbook';
import { ContestHint } from './Logbook';

const says = (contest: string) =>
  renderToStaticMarkup(<ContestHint b={{ name: 'x', station_call: 'M0XYZ', operator: '', my_grid: 'IO91', contest, settings: {} } as LB.BookIn} use={() => {}} />);

it('an RSGB contest: what its name sets; another not known: how to name one; one known: neither', () => {
  expect(says('RSGB-80M-CC')).toContain('PSK63 and RTTY each once');
  expect(says('RSGB-80M-CC')).toContain('PSK as PS');
  expect(says('RSGB-AFS-DATA')).toContain('RSGB AFS, datamodes: scored as you log');
  expect(says('AFS-DATA')).toContain('start its name with RSGB');
  expect(says('CQ-WPX-RTTY')).not.toContain('RSGB');
  expect(says('')).toBe('');
});
