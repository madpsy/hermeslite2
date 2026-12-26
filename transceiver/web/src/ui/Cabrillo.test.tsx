// PSK's code in a Cabrillo log: as chosen, else as the contest's sponsor asks.

import { expect, it } from 'vitest';
import { pskOf } from './Cabrillo';

it('PSK’s code: DG as Cabrillo 3.0 has it, PS for the RSGB’s contests, or as chosen', () => {
  expect(pskOf({}, 'CQ-WPX-RTTY')).toBe('DG');
  expect(pskOf({}, 'RSGB-80M-CC')).toBe('PS');
  expect(pskOf({}, 'rsgb-afs-data')).toBe('PS');
  expect(pskOf({ psk: 'PM' }, 'RSGB-80M-CC')).toBe('PM');
  expect(pskOf({ psk: 'DG' }, 'RSGB-80M-CC')).toBe('DG');
});
