import { describe, expect, it } from 'vitest';
import { asFt, ftShape } from './jttyqsos';
import { track } from './ftqsos';
import { modeIn } from './hearing';
import { workedOn } from './worked';
import { EMPTY_INDEX, type Index } from './logfields';
import type { JttyMsg } from './decoders/jtty';

const msg = (text: string, startMs: number, o: Partial<JttyMsg> = {}): JttyMsg => ({ key: `0:${startMs}`, dialHz: 7_078_000, startMs, freq: 1500, snr: -5, state: 'complete', text, qso: false, ...o });

describe('JTTY messages in FT shape', () => {
  it('reads what WSJT-X spots (CQ, DE or a call, then the sender, a grid) and "TO DE FROM"', () => {
    expect(ftShape('CQ M9PSY IO86', true)).toBe('CQ M9PSY IO86');
    expect(ftShape('CQ M9PSY CQ', true)).toBe('CQ M9PSY');
    expect(ftShape('DE M9PSY', true)).toBe('CQ M9PSY');
    expect(ftShape('K1ABC M9PSY', true)).toBe('K1ABC M9PSY');
    expect(ftShape('K1ABC DE M9PSY IO86', true)).toBe('K1ABC M9PSY IO86');
    expect(ftShape('k1abc de m9psy 599 001', true)).toBe('K1ABC M9PSY -10');
    expect(ftShape('K1ABC M9PSY TNX 73', true)).toBe('K1ABC M9PSY 73');
    expect(ftShape('K1ABC M9PSY 5NN SK', true)).toBe('K1ABC M9PSY 73');
  });

  it('leaves out free text, a call alone, and a call to itself', () => {
    expect(ftShape('HELLO HOW ARE YOU', true)).toBeNull();
    expect(ftShape('M9PSY: HELLO', true)).toBeNull();
    expect(ftShape('K1ABC', true)).toBeNull();
    expect(ftShape('K1ABC 001', true)).toBeNull();
    expect(ftShape('K1ABC TU CQ M9PSY CQ', true)).toBeNull();
    expect(ftShape('K1ABC K1ABC', true)).toBeNull();
  });

  it('counts a message still coming in only by its finished words: a half call is never taken for another', () => {
    expect(ftShape('K1ABC M9P', false)).toBeNull();
    expect(ftShape('K1ABC M9PSY', false)).toBeNull();
    expect(ftShape('K1ABC M9PSY ', false)).toBe('K1ABC M9PSY');
    expect(ftShape('K1ABC M9PSY IO8', false)).toBe('K1ABC M9PSY');
  });

  it('as decodes: ours and free text out, the shape parsed, the real text shown; a message not growing is finished', () => {
    const d = asFt([
      msg('CQ M9PSY IO86', 1000),
      msg('HELLO', 2000),
      msg('M9PSY K1ABC FN42', 3000),
      msg('K1ABC M9PSY 599', 4000, { tx: true }),
      msg('M9PSY K1ABC', 5000, { state: 'ended' }),
      msg('M9PSY K1AB', 6000, { state: 'growing' }),
    ]);
    expect(d.map((x) => [x.message, x.shown, x.jtty])).toEqual([
      ['CQ M9PSY IO86', 'CQ M9PSY IO86', true],
      ['M9PSY K1ABC FN42', 'M9PSY K1ABC FN42', true],
      ['M9PSY K1ABC', 'M9PSY K1ABC', true],
    ]);
  });

  it("make the window's stations and QSOs, each shown by its own text", () => {
    const d = asFt([msg('CQ M9PSY IO86', 1000), msg('M9PSY DE K1ABC FN42', 4000), msg('K1ABC M9PSY 599 001', 8000), msg('M9PSY K1ABC 599 005 TU 73', 12000)]);
    const { qsos, heard } = track(d, 13_000, 60_000);
    expect(heard.map((h) => [h.call, h.grid, h.last]).sort()).toEqual([
      ['K1ABC', 'FN42', 'M9PSY K1ABC 599 005 TU 73'],
      ['M9PSY', 'IO86', 'K1ABC M9PSY 599 001'],
    ]);
    expect(qsos).toHaveLength(1);
    expect(qsos[0]).toMatchObject({ stage: 'done', last: 'M9PSY K1ABC 599 005 TU 73', heardA: true, heardB: true });
  });
});

describe('JTTY as a mode counted', () => {
  it("Hearing: PSK Reporter's JTTY spots, apart from FT's", () => {
    expect(modeIn('JTTY', 'jtty')).toBe(true);
    expect(modeIn('FT8', 'jtty')).toBe(false);
    expect(modeIn('JTTY', 'ft')).toBe(false);
    expect(modeIn('JTTY', 'any')).toBe(true);
  });

  it("Worked: the logbook's JTTY QSOs only", () => {
    const idx: Index = { ...EMPTY_INDEX, id: [1, 2], book: [1, 1], call: ['DL1ABC', 'JA1XYZ'], at: [0, 0], band: ['40m', '40m'], mode: ['JTTY', 'FT8'], grid: ['JO62', 'PM95'] };
    const placeOf = (c: string) => (c.startsWith('DL') ? { name: 'Germany', continent: 'EU', iso2: 'de' } : { name: 'Japan', continent: 'AS', iso2: 'jp' });
    expect([...workedOn(idx, 1, '40m', 'jtty', placeOf, () => '').countries.keys()]).toEqual(['Germany']);
    expect([...workedOn(idx, 1, '40m', 'ft', placeOf, () => '').countries.keys()]).toEqual(['Japan']);
  });
});
