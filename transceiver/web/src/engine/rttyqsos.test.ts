import { describe, expect, it } from 'vitest';
import { asFt, rttyShape } from './rttyqsos';
import { track } from './ftqsos';
import { modeIn } from './hearing';
import { modesText, workedOn } from './worked';
import { EMPTY_INDEX, type Index } from './logfields';
import type { RttyLine } from './decoders/rtty';

const shape = (t: string, complete = true) => rttyShape(t, complete)?.shape ?? null;
const line = (text: string, atMs: number, o: Partial<RttyLine> = {}): RttyLine => ({ freqHz: 14_080_000, atMs, text, sure: '9'.repeat(text.length), gen: 0, snr: 12, hz: 2125, ...o });

describe('RTTY overs in FT shape', () => {
  it('reads CQs: their CQs, TEST, DX and DE, then the caller; a word sent twice running once', () => {
    expect(shape('CQ CQ DE M9PSY M9PSY K')).toBe('CQ M9PSY');
    expect(shape('CQ CQ CQ DE M9PSY M9PSY M9PSY PSE K')).toBe('CQ M9PSY');
    expect(shape('CQ TEST M9PSY M9PSY')).toBe('CQ M9PSY');
    expect(shape('cq dx de m9psy m9psy io86 k')).toBe('CQ M9PSY IO86');
    expect(shape('RYRYRY CQ CQ DE M9PSY M9PSY K')).toBe('CQ M9PSY');
  });

  it('reads "TO DE FROM", its stage from what follows in the over, a grid after the call or LOC', () => {
    expect(shape('K1ABC K1ABC DE M9PSY M9PSY KN')).toBe('K1ABC M9PSY');
    expect(shape('K1ABC DE M9PSY GM OM UR RST 599 599 NAME NATHAN K1ABC DE M9PSY KN')).toBe('K1ABC M9PSY -10');
    expect(shape('K1ABC DE M9PSY TNX QSO 73 73 SK')).toBe('K1ABC M9PSY 73');
    expect(shape('K1ABC DE M9PSY QTH BRISTOL LOC IO81 HW?')).toBe('K1ABC M9PSY IO81');
    expect(shape('K1ABC DE M9PSY, 5NN 001.')).toBe('K1ABC M9PSY -10');
    expect(shape('BTU ALL K1ABC DE M9PSY')).toBe('K1ABC M9PSY');
  });

  it('leaves out free text, one call only, a call to itself, and a grid not marked as one', () => {
    expect(shape('HELLO HOW ARE YOU')).toBeNull();
    expect(shape('K1ABC 599 001 001 K1ABC')).toBeNull();
    expect(shape('M9PSY M9PSY')).toBeNull();
    expect(shape('K1ABC DE K1ABC')).toBeNull();
    expect(shape('K1ABC DE M9PSY QTH IS AB12 OK')).toBe('K1ABC M9PSY');
  });

  it('counts the over coming in only by its finished words: a half call is never taken for another', () => {
    expect(shape('CQ CQ DE M9P', false)).toBeNull();
    expect(shape('CQ CQ DE M9PSY', false)).toBeNull();
    expect(shape('CQ CQ DE M9PSY ', false)).toBe('CQ M9PSY');
  });

  it('as decodes: ours and free text out, the last read over still coming, the text shown from its calls', () => {
    const d = asFt([
      line('RYRY CQ CQ DE M9PSY M9PSY K', 1000),
      line('HELLO', 2000),
      line('M9PSY DE K1ABC K', 3000, { snr: 8, hz: 1500, freqHz: 7_045_000 }),
      line('K1ABC DE M9PSY 599', 4000, { tx: { sent: 18, done: true } }),
      line('M9PSY DE K1AB', 5000),
    ]);
    expect(d.map((x) => [x.message, x.shown, x.rtty, x.snr, x.freq, x.dialHz, x.periodMs])).toEqual([
      ['CQ M9PSY', 'CQ CQ DE M9PSY M9PSY K', true, 12, 2125, 14_080_000, 1000],
      ['M9PSY K1ABC', 'M9PSY DE K1ABC K', true, 8, 1500, 7_045_000, 3000],
    ]);
    // (a long over is shown cut short)
    const [long] = asFt([line(`K1ABC DE M9PSY ${'TEXT '.repeat(40)}`, 1000), line('', 2000)]);
    expect(long!.shown!.length).toBe(80);
    expect(long!.shown!.startsWith('K1ABC DE M9PSY TEXT')).toBe(true);
  });

  it("make the window's stations and QSOs", () => {
    const d = asFt([
      line('CQ CQ DE M9PSY M9PSY IO86 K', 1000),
      line('M9PSY DE K1ABC K1ABC FN42 K', 10_000),
      line('K1ABC DE M9PSY UR 599 599 BK', 20_000),
      line('M9PSY DE K1ABC TNX 599 73 SK', 30_000),
      line('', 40_000),
    ]);
    const { qsos, heard } = track(d, 41_000, 120_000);
    expect(heard.map((h) => [h.call, h.grid]).sort()).toEqual([
      ['K1ABC', 'FN42'],
      ['M9PSY', 'IO86'],
    ]);
    expect(qsos).toHaveLength(1);
    expect(qsos[0]).toMatchObject({ stage: 'done', last: 'M9PSY DE K1ABC TNX 599 73 SK', heardA: true, heardB: true });
  });
});

describe('RTTY as a mode counted', () => {
  it("Hearing: PSK Reporter's RTTY spots, apart from FT's and JTTY's", () => {
    expect(modeIn('RTTY', 'rtty')).toBe(true);
    expect(modeIn('JTTY', 'rtty')).toBe(false);
    expect(modeIn('FT8', 'rtty')).toBe(false);
    expect(modeIn('RTTY', 'ft')).toBe(false);
    expect(modeIn('RTTY', 'any')).toBe(true);
    expect(modesText('rtty')).toBe('RTTY');
  });

  it("Worked: the logbook's RTTY QSOs only", () => {
    const idx: Index = { ...EMPTY_INDEX, id: [1, 2, 3], book: [1, 1, 1], call: ['DL1ABC', 'JA1XYZ', 'K1ABC'], at: [0, 0, 0], band: ['20m', '20m', '20m'], mode: ['RTTY', 'FT8', 'JTTY'], grid: ['JO62', 'PM95', 'FN42'] };
    const placeOf = (c: string) => (c.startsWith('DL') ? { name: 'Germany', continent: 'EU', iso2: 'de' } : c.startsWith('JA') ? { name: 'Japan', continent: 'AS', iso2: 'jp' } : { name: 'United States', continent: 'NA', iso2: 'us' });
    expect([...workedOn(idx, 1, '20m', 'rtty', placeOf, () => '').countries.keys()]).toEqual(['Germany']);
    expect([...workedOn(idx, 1, '20m', 'jtty', placeOf, () => '').countries.keys()]).toEqual(['United States']);
  });
});
