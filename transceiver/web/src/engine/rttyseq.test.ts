import { describe, expect, it } from 'vitest';
import { MAX_CALLS, MAX_CQS, RttySeq, near, readOver, wordsOf, type Act } from './rttyseq';
import { unshifted } from './rttywords';

const ME = 'M0ABC';
const read = (text: string, sure?: string) => readOver(text, sure ?? '9'.repeat(text.length), ME);
/** An over in short: from>to rst exch flags. */
const s = (text: string, sure?: string) => {
  const o = read(text, sure);
  return `${o.from?.w ?? ''}>${o.to?.w ?? ''} ${o.rst} ${o.exch}${o.cq ? ' CQ' : ''}${o.again ? ' AGN' : ''}${o.ok ? ' OK' : ''}`.replace(/ +/g, ' ').trim();
};
const acts = (a: Act[]) => a.map((x) => (x.do === 'say' ? x.kind : x.do === 'log' ? `log ${x.call} ${x.got.rst} ${x.got.exch}`.trim() : `stop: ${x.why}`));

describe('reading an RTTY over', () => {
  it('who, for whom', () => {
    expect(s('CQ TEST K1ABC K1ABC CQ')).toBe('K1ABC> CQ');
    expect(s('CQ CQ CQ DE K1ABC K1ABC K1ABC PSE K')).toBe('K1ABC> CQ');
    expect(s('TU K1ABC TEST')).toBe('>K1ABC OK');
    expect(s('K1ABC K1ABC')).toBe('K1ABC>');
    expect(s('M0ABC DE K1ABC K1ABC K')).toBe('K1ABC>M0ABC');
    expect(s('N1XX DE K1ABC K')).toBe('K1ABC>N1XX');
    expect(s('N1XX 599 014 014 N1XX')).toBe('>N1XX 599 014');
    expect(s('')).toBe('>');
  });
  it('the exchange: each part once, the surer copy, its figures shift lost', () => {
    expect(s('M0ABC 599 123 123 M0ABC')).toBe('>M0ABC 599 123');
    expect(s('M0ABC TU 599 001 001 K1ABC')).toBe('K1ABC>M0ABC 599 001 OK');
    expect(s('M0ABC 5NN 14 MA 14 MA')).toBe('>M0ABC 599 14 MA');
    expect(s('M0ABC TOO QWE QWE')).toBe('>M0ABC 599 123');
    expect(s('M0ABC 599 NR 7 7')).toBe('>M0ABC 599 7');
    // (a serial with a report's figures; the report sent again)
    expect(s('M0ABC 599 449 449')).toBe('>M0ABC 599 449');
    expect(s('M0ABC 599 589')).toBe('>M0ABC 599 589');
    expect(s('M0ABC 599 599 599')).toBe('>M0ABC 599 599');
    expect(s('M0ABC 599 599')).toBe('>M0ABC 599');
    expect(s('M0ABC 599 599 012 012')).toBe('>M0ABC 599 012');
    expect(s('M0ABC 599 449 599 449')).toBe('>M0ABC 599 449');
    expect(s('M0ABC 599 K1ABC')).toBe('K1ABC>M0ABC 599');
    // (its first characters missed)
    expect(s('LAOO 1091')).toBe('> 599 1091');
    expect(s('OO 231 231')).toBe('> 599 231');
    expect(s('59 009')).toBe('> 599 009');
    expect(s('M0ABC UR 589 589 K')).toBe('>M0ABC 589');
    //                 123 doubtful, 128 sure
    expect(s('599 123 128', '9999992999999'.slice(0, 11))).toBe('> 599 128');
    // (a name isn't figures with the shift lost)
    expect(s('M0ABC 599 PETE PETE')).toBe('>M0ABC 599 PETE');
  });
  it('a ragchew’s name and place', () => {
    const o = read('M0ABC DE K1ABC UR RST 599 599 NAME IS BOB BOB QTH OHIO OHIO HW CPY K');
    expect([o.rst, o.exch, o.name, o.qth]).toEqual(['599', '', 'BOB', 'OHIO']);
    expect(read('NAME QTH').name).toBe('');
  });
  it('asked again', () => {
    for (const t of ['AGN AGN', 'M0ABC AGN?', 'NR?', '?', 'M0A?', 'PSE RPT']) expect(read(t).again, t).toBe(true);
    expect(read('M0ABC DE K1ABC HW CPY? K').again).toBe(false);
  });
  it('words and calls', () => {
    expect(wordsOf('  k1abc, 5', '999999129')).toEqual([
      { w: 'K1ABC', sure: '1' },
      { w: '5', sure: '9' },
    ]);
    expect([near('K1ABC', 'K1ABD'), near('K1ABC', 'K1AB'), near('K1ABC', 'K1ABC'), near('K1ABC', 'K1XYC')]).toEqual([true, true, false, false]);
    expect([unshifted('TOO'), unshifted('PPQ'), unshifted('BOB'), unshifted('')]).toEqual(['599', '001', null, null]);
  });
});

describe('running', () => {
  const start = (needExch = true, keepOn = true) => {
    const q = new RttySeq(ME, needExch, keepOn);
    expect(acts(q.run())).toEqual(['cq']);
    return { q, hear: (t: string, sure?: string) => acts(q.heard(read(t, sure))), quiet: () => acts(q.silence()) };
  };

  it('a QSO, then the next CQ is its TU', () => {
    const { q, hear } = start();
    expect(hear('K1ABC K1ABC')).toEqual(['exch']);
    expect(q.their).toBe('K1ABC');
    expect(hear('M0ABC 599 042 042 M0ABC')).toEqual(['log K1ABC 599 042', 'tu']);
    expect(q.phase).toBe('cq');
    expect(hear('DE N1XX N1XX K')).toEqual(['exch']);
    expect(q.done).toBe(1);
  });
  it('one only, when asked to stop after it', () => {
    const { q, hear } = start(true, false);
    hear('K1ABC');
    expect(hear('599 7 7')).toEqual(['log K1ABC 599 7', 'tu', 'stop: K1ABC worked']);
    expect(q.phase).toBe('idle');
    expect(hear('N1XX')).toEqual([]);
  });
  it('no answer: CQ again, and a stop in the end', () => {
    const { quiet } = start();
    for (let i = 1; i < MAX_CQS; i++) expect(quiet()).toEqual(['cq']);
    expect(quiet()).toEqual([`stop: no answer to ${MAX_CQS} CQs`]);
    expect(quiet()).toEqual([]);
  });
  it('the exchange not read: asked again, then on with the CQ, nothing logged', () => {
    const { q, hear, quiet } = start();
    hear('K1ABC');
    expect(hear('M0ABC 599')).toEqual(['agn']);
    expect(quiet()).toEqual(['agn']);
    expect(quiet()).toEqual(['cq']);
    expect(q.done).toBe(0);
    // (only a report asked for: that's enough)
    const r = start(false);
    r.hear('K1ABC');
    expect(r.hear('M0ABC DE K1ABC UR 599 K')).toEqual(['log K1ABC 599', 'tu']);
  });
  it('asked to repeat: sent again, as often as asked; silence after ours: sent again', () => {
    const { hear, quiet } = start();
    hear('K1ABC');
    for (let i = 0; i < 6; i++) expect(hear('AGN AGN')).toEqual(['repeat']);
    expect(quiet()).toEqual(['exch']);
    expect(hear('599 001')).toEqual(['log K1ABC 599 001', 'tu']);
  });
  it('their call read better later: logged as corrected', () => {
    const { hear } = start();
    hear('K1ABD', '99992');
    expect(hear('M0ABC DE K1ABC 599 042 042')).toEqual(['log K1ABC 599 042', 'tu']);
  });
  it('others on the frequency aren’t answered', () => {
    const { q, hear } = start();
    for (const t of ['N1XX DE K1ABC 599 K', 'CQ TEST W9XYZ W9XYZ', 'N1XX 599 014 014', 'E T', 'DE M0ABC M0ABC']) expect(hear(t), t).toEqual([]);
    hear('K1ABC');
    expect(hear('N1XX DE W9XYZ 599 003')).toEqual([]);
    expect(hear('W9XYZ W9XYZ')).toEqual([]);
    expect(q.their).toBe('K1ABC');
  });
  it('someone, not read: asked once', () => {
    const { hear } = start();
    expect(hear('XKQJF LLP')).toEqual(['agn']);
    expect(hear('XKQJF LLP')).toEqual([]);
    expect(hear('K1ABC')).toEqual(['exch']);
  });
});

describe('answering a CQ', () => {
  const start = (needExch = true) => {
    const q = new RttySeq(ME, needExch, true);
    expect(acts(q.answer('K1ABC'))).toEqual(['call']);
    return { q, hear: (t: string, sure?: string) => acts(q.heard(read(t, sure))), quiet: () => acts(q.silence()) };
  };
  it('a QSO: logged when they go on', () => {
    for (const end of ['TU K1ABC TEST', 'CQ TEST K1ABC K1ABC', 'N1XX 599 015 015', 'QSL TU 73']) {
      const { q, hear } = start();
      expect(hear('M0ABC 599 014 014 M0ABC')).toEqual(['spexch']);
      expect(hear(end), end).toEqual(['log K1ABC 599 014', 'stop: K1ABC worked']);
      expect(q.phase).toBe('idle');
    }
  });
  it('they work another first: waited for, then called again', () => {
    const { q, hear } = start();
    expect(hear('N1XX 599 014 014 N1XX')).toEqual([]);
    expect([q.phase, q.other]).toEqual(['busy', 'N1XX']);
    expect(hear('R 599 022 022')).toEqual([]);
    expect(hear('TU K1ABC TEST')).toEqual(['call']);
    expect(hear('M0ABC 599 015 015')).toEqual(['spexch']);
  });
  it('our call read with a letter wrong: ours only if that letter was doubtful', () => {
    expect(start().hear('M0ABD 599 014', '9999299999999')).toEqual(['spexch']);
    const { q, hear } = start();
    expect(hear('M0ABD 599 014')).toEqual([]);
    expect(q.phase).toBe('busy');
  });
  it('calls a few times, then stops', () => {
    const { quiet } = start();
    for (let i = 1; i < MAX_CALLS; i++) expect(quiet()).toEqual(['call']);
    expect(quiet()).toEqual([`stop: K1ABC didn’t answer ${MAX_CALLS} calls`]);
  });
  it('asked again', () => {
    const { hear } = start();
    expect(hear('M0A?')).toEqual(['call']);
    hear('M0ABC 599 014');
    expect(hear('AGN')).toEqual(['spexch']);
  });
  it('nothing back after ours: once more, then said to be unconfirmed and not logged', () => {
    const { q, hear } = start();
    hear('M0ABC 599 014');
    expect(acts(q.silence())).toEqual(['spexch']);
    const a = q.silence();
    expect(a).toEqual([{ do: 'stop', why: 'K1ABC didn’t confirm', unconfirmed: { call: 'K1ABC', got: { rst: '599', exch: '014', name: '', qth: '' } } }]);
    expect(q.done).toBe(0);
  });
  it('theirs only half read: asked for, logged when it comes; gone on without: nothing logged', () => {
    const a = start();
    expect(a.hear('M0ABC 599')).toEqual(['spexch']);
    expect(a.hear('M0ABC XQ')).toEqual(['agn']);
    expect(a.hear('599 014 014')).toEqual(['log K1ABC 599 014', 'tu', 'stop: K1ABC worked']);
    const b = start();
    b.hear('M0ABC 599');
    expect(b.hear('CQ TEST K1ABC')).toEqual(['stop: K1ABC went on without your exchange']);
    expect(b.q.done).toBe(0);
  });
  it('nothing is sent once stopped, whatever is heard', () => {
    const { q, hear, quiet } = start();
    expect(acts(q.stop('stopped'))).toEqual(['stop: stopped']);
    expect([hear('M0ABC 599 014'), quiet()]).toEqual([[], []]);
    expect(new RttySeq(ME, true, true).heard(read('M0ABC DE K1ABC K'))).toEqual([]);
  });
});
