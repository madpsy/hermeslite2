import { describe, expect, it } from 'vitest';
import { DEFAULT_SETTINGS, FtSeq, type SeqSettings } from './ftseq';

const seq = (s: Partial<SeqSettings>) =>
  new FtSeq({ ...DEFAULT_SETTINGS, ...s }, { myCall: 'K1ABC', myGrid: 'FN42', txFreq: 1000, rxFreq: 1000, txFirst: false });
const cq = (utc: string) => ({ utc, snr: -5, dt: 0.1, freq: 1500, message: 'CQ W9XYZ EN37', isStandard: true });

describe('what differs between the modes', () => {
  it('RRR can be chosen in FT8 and FST4, never in FT4 and FT2', () => {
    for (const [mode, trS, fixed] of [['FT8', undefined, false], ['FST4', 60, false], ['FT4', undefined, true], ['FT2', undefined, true]] as const) {
      const s = seq({ mode, ...(trS ? { trS } : {}), sendRR73: false });
      expect([mode, s.sendRR73]).toEqual([mode, fixed]);
      s.toggleTx4();
      expect([mode, s.sendRR73]).toEqual([mode, true]);
      s.toggleTx4();
      expect([mode, s.sendRR73]).toEqual([mode, fixed]);
    }
  });

  it('a station is answered in the other period, whatever its length', () => {
    const cases: [SeqSettings['mode'], number | undefined, string[], string[]][] = [
      ['FT8', undefined, ['120000', '120030'], ['120015', '120045']],
      ['FT4', undefined, ['120000', '120015', '120030'], ['120007', '120022']],
      // (their times cut to whole seconds)
      ['FT2', undefined, ['120000', '120007', '120015', '120052'], ['120003', '120011', '120056']],
      ['FST4', 15, ['120000', '120030'], ['120015', '120045']],
      ['FST4', 30, ['120000', '120100'], ['120030', '120130']],
      ['FST4', 60, ['120000', '120200'], ['120100', '120300']],
      ['FST4', 120, ['120000', '120400'], ['120200', '120600']],
      ['FST4', 300, ['120000', '121000'], ['120500', '121500']],
    ];
    for (const [mode, trS, even, odd] of cases)
      for (const [times, first] of [[even, false], [odd, true]] as const)
        for (const utc of times) {
          const s = seq({ mode, ...(trS ? { trS } : {}) });
          s.txFirst = !first;
          s.doubleClick(cq(utc));
          expect([mode, trS, utc, s.txFirst]).toEqual([mode, trS, utc, first]);
        }
  });
});
