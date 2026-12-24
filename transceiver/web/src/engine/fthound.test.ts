// Hound's rules against WSJT-X's: its own unit tests' cases (test_hound_transmission_policy, test_qso_reaction).

import { describe, expect, it } from 'vitest';
import * as H from './fthound';
import { baseCallsign, FtSeq, type Decode } from './ftseq';

describe('the Tx frequency as an over starts', () => {
  const start = (s: H.State, o: Partial<Parameters<typeof H.txStart>[1]>) => H.txStart(s, { edge: true, auto: true, ntx: 1, txHz: 1500, ...o });
  it.each([
    ['at 998 Hz', { txHz: 998 }, 'random'],
    ['Enable Tx off', { txHz: 998, auto: false }, null],
    ['Tx3', { txHz: 998, ntx: 3 }, null],
    ['at 999 Hz', { txHz: 999 }, null],
  ] as const)('calling: %s', (_n, o, hz) => expect(start(H.NEW, o).hz).toBe(hz));

  it.each([
    ['the first reply', 'pending', 600, 3, null, 'sent'],
    ['a repeat, the Fox at 600 Hz', 'sent', 600, 3, 900, 'sent'],
    ['a repeat, the Fox at 601 Hz', 'sent', 601, 3, 301, 'sent'],
    ['not Tx3', 'sent', 600, 2, null, 'sent'],
    ['not Tx3, a reply pending', 'pending', 600, 2, null, 'sent'],
  ] as const)('%s', (_n, reply, foxHz, ntx, hz, next) => expect(start({ reply, foxHz }, { ntx })).toEqual({ hz, next: { reply: next, foxHz } }));

  it('an over already asked for that becomes the reply is the first; changed again, it stays where it is', () => {
    const p = start({ reply: 'pending', foxHz: 500 }, { edge: false, ntx: 3 });
    expect(p).toEqual({ hz: null, next: { reply: 'sent', foxHz: 500 } });
    expect(start(p.next, { edge: false, ntx: 3 }).hz).toBeNull();
    expect(start(p.next, { ntx: 3 }).hz).toBe(800);
  });

  it('calls from 1000 to 2998 Hz', () => {
    for (let i = 0; i < 5000; i++) {
      const f = H.callingHz();
      expect(Number.isInteger(f) && f >= 1000 && f <= 2998).toBe(true);
    }
  });
});

describe('a message from the Fox', () => {
  const react = (m: string, hasTx3 = true) => H.react(m, { myCall: 'K1ABC', fox: 'W1AW', hasTx3 }, baseCallsign);
  it.each([
    ['K1ABC RR73; W2XX <W1AW> -10', { done: true, report: null, other: false }],
    ['W2XX RR73; K1ABC <W1AW> -10', { done: false, report: '-10', other: false }],
    ['K1ABC RR73; <...> <W1AW> -10', { done: true, report: null, other: false }],
    ['K1ABC W1AW -10', { done: false, report: '-10', other: false }],
    ['K1ABC W1AW +05', { done: false, report: '+05', other: false }],
    ['K1ABC RR73; K1ABC <W1AW> -10', { done: true, report: '-10', other: false }],
    ['K1ABC W1AW RR73', { done: true, report: null, other: false }],
    ['K1ABC <KH1/W1AW> RR73', { done: true, report: null, other: false }],
    ['K1ABC W1AW', { done: false, report: null, other: true }],
  ])('%s', (m, want) => expect(react(m)).toEqual(want));

  it.each([
    'K1ABC W1AWX -10',
    'K1ABC <...> -10',
    'K1ABC <W1AW -10',
    'K1ABC W1AW -10X',
    'K1ABCX W1AW -10',
    'K1ABC RR73; W2XX <W1AW> -10 JUNK',
    'K1ABC RR73; W2XX <W1AW> -10X',
    'K1ABC RR73; W2XX <W1AW>',
    'K1ABC RR73; <...> <W1AW> -10X',
    'K1ABC RR73; <<...>> <W1AW> -10',
    'K1ABC RR73; <...> <...> -10',
    'K1ABC RR73; <...> <K1ABD> -10',
    '<...> RR73; <...> <W1AW> -10',
    'K1ABC W1AW 73',
    'K1ABC W1AW R-10',
    'CQ W1AW FN31',
    'W2XX RR73; G4ABC <W1AW> -10',
  ])('nothing in "%s"', (m) => {
    const r = react(m);
    expect(r === null || (!r.done && r.report === null)).toBe(true);
  });

  it('with no answer to send, only its acknowledgement in a double message counts', () => {
    expect(react('K1ABC W1AW -10', false)).toBeNull();
    expect(react('K1ABC W1AW RR73', false)).toBeNull();
    expect(react('K1ABC RR73; W2XX <W1AW> -10', false)?.done).toBe(true);
  });
});

describe('the sequencer as a hound', () => {
  const d = (message: string, freq = 500, utc = '120000', snr = -9): Decode => ({ utc, snr, dt: 0.1, freq, message, isStandard: true });
  const hound = (myCall = 'W9XYZ') => new FtSeq({ specOp: 'HOUND', respondCQ: 'CQ: Max dB', afterQso: 'cq', contestingOnly: false }, { myCall, myGrid: 'EN37' });

  it('a Fox with a compound call: its whole call, hashed, in both messages', () => {
    const s = hound();
    expect(s.doubleClick(d('K1ABC RR73; G4ABC <KH1/KH7Z> -08'))).toBeNull();
    expect([s.ntx, s.auto, s.txFirst, s.dxCall]).toEqual([1, true, false, 'KH1/KH7Z']);
    expect(s.txStart()).toBe('<KH1/KH7Z> W9XYZ EN37');
    expect(s.onDecode(d('K1ABC RR73; W9XYZ <KH1/KH7Z> -08', 420))).toEqual(['houndReply']);
    expect([s.txStart(false), s.txFreq, s.rptRcvd, s.rptSent]).toEqual(['<KH1/KH7Z> W9XYZ R-09', 420, '-08', '-09']);
  });

  it('a compound call of my own: Tx1 is DE and it', () => {
    const s = hound('W9XYZ/7');
    s.doubleClick(d('CQ KH7Z'));
    expect(s.txStart()).toBe('DE W9XYZ/7');
  });

  it('the Fox working others, or another station calling me, changes nothing', () => {
    const s = hound();
    s.doubleClick(d('CQ KH7Z'));
    s.txStart();
    const f = s.txFreq;
    for (const m of ['G4ABC KH7Z -10', 'G4ABC RR73; K1ABC <KH7Z> -10', 'W9XYZ G4ABC IO91', 'W9XYZ G4ABC -10', 'W9XYZ RR73; K1ABC <G4ABC> -10']) expect(s.onDecode(d(m, f))).toEqual(['ignored']);
    expect([s.auto, s.ntx, s.txFreq, s.dxCall, s.logCount]).toEqual([true, 1, f, 'KH7Z', 0]);
  });

  it('only Tx1 and Tx3 are ever sent', () => {
    const s = hound();
    s.doubleClick(d('CQ KH7Z'));
    for (const n of [2, 4, 5, 6]) {
      s.setTxMsg(n);
      expect(s.txStart()).toBe('KH7Z W9XYZ EN37');
    }
  });

  it('its RR73 ends it: stopped, logged, not back to CQ', () => {
    const s = hound();
    s.doubleClick(d('CQ KH7Z'));
    s.txStart();
    s.onDecode(d('W9XYZ KH7Z -12'));
    s.txStart();
    expect(s.onDecode(d('W9XYZ KH7Z RR73'))).toEqual(['houndDone']);
    expect([s.auto, s.halted, s.logCount]).toEqual([false, true, 1]);
  });

  it('Hold Tx Freq and the odd periods set on the way in, Hold put back on the way out', () => {
    const s = new FtSeq({ holdTxFreq: false }, { txFirst: true, txEnabled: true });
    s.setSpecOp('HOUND');
    expect([s.s.holdTxFreq, s.txFirst, s.auto, s.ntx]).toEqual([true, false, false, 1]);
    s.setSpecOp('NONE');
    expect([s.s.holdTxFreq, s.ntx]).toEqual([false, 6]);
  });
});
