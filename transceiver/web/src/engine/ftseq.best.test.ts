import { describe, expect, it } from 'vitest';
import { FtSeq, type Respond } from './ftseq';

// Calling CQ from London (IO91wm), Enable Tx and Auto Seq on, then a period with three callers.
function calling(respondCQ: Respond, gridOf: (c: string) => string = () => '') {
  const w = new FtSeq({ respondCQ, autoSeq: true }, { myCall: 'G4ABC', myGrid: 'IO91', txFreq: 1500, rxFreq: 1500 });
  w.myLocator = 'IO91wm';
  w.gridOf = gridOf;
  w.genStdMsgs('-10');
  w.setTxMsg(6);
  w.autoTxMode(true);
  return w;
}
const callers = [
  { message: 'G4ABC F5XYZ JN18', snr: -3, freq: 800 }, // Paris, ~340 km
  { message: 'G4ABC W1AW FN31', snr: -18, freq: 1200 }, // Connecticut, ~5,500 km
  { message: 'G4ABC DL1ABC -07', snr: 4, freq: 2100 }, // no locator in the answer
];
function hear(w: FtSeq, list = callers) {
  const out: string[][] = [];
  for (const c of list) out.push(w.onDecode({ utc: '120000', dt: 0.1, isStandard: true, ...c }));
  return out;
}

describe('answering a CQ: the best of the period’s callers', () => {
  it('CQ: Max Dist takes the farthest', () => {
    const w = calling('CQ: Max Dist');
    hear(w);
    expect(w.dxCall).toBe('W1AW');
    expect(w.rxFreq).toBe(1200);
    expect(w.tx[w.ntx]).toMatch(/^W1AW G4ABC/);
  });

  it('CQ: Max Dist uses a locator heard earlier when the answer has none', () => {
    const w = calling('CQ: Max Dist', (c) => (c === 'DL1ABC' ? 'PM95' : ''));
    hear(w);
    expect(w.dxCall).toBe('DL1ABC'); // (PM95 is Japan: farther than Connecticut)
  });

  it('CQ: Max dB takes the strongest, CQ: Min dB the weakest', () => {
    const a = calling('CQ: Max dB');
    hear(a);
    expect(a.dxCall).toBe('DL1ABC');
    const b = calling('CQ: Min dB');
    hear(b);
    expect(b.dxCall).toBe('W1AW');
    expect(b.rxFreq).toBe(1200);
  });

  it('takes nobody without Enable Tx, and starts over when Enable Tx goes off', () => {
    const w = calling('CQ: Max dB');
    w.autoTxMode(false);
    hear(w);
    expect(w.dxCall).toBe('');
    w.autoTxMode(true);
    hear(w, [callers[1]!]);
    expect(w.dxCall).toBe('W1AW');
    // a weaker caller doesn't replace the strongest so far
    hear(w, [{ message: 'G4ABC K1JT FN20', snr: -20, freq: 600 }]);
    expect(w.dxCall).toBe('W1AW');
  });

  it('CQ: First still takes the first', () => {
    const w = calling('CQ: First');
    hear(w);
    expect(w.dxCall).toBe('F5XYZ');
  });
});

describe('the Rx Frequency pane', () => {
  it('takes what’s on my Rx frequency, to me, or between me and the DX', () => {
    const w = new FtSeq({}, { myCall: 'G4ABC', myGrid: 'IO91', txFreq: 1500, rxFreq: 1500 });
    const at = (message: string, freq: number) => w.rxPane({ utc: '120000', snr: 0, dt: 0, freq, message, isStandard: true });
    expect(at('CQ K1ABC FN42', 1508)).toBe(true); // within 10 Hz
    expect(at('CQ K1ABC FN42', 1512)).toBe(false);
    expect(at('G4ABC K1ABC FN42', 700)).toBe(true); // to me, anywhere
    expect(at('<G4ABC> K1ABC -12', 700)).toBe(true);
    expect(at('G4ABCD K1ABC FN42', 700)).toBe(false); // (exactly my call)
    expect(at('K1ABC G4ABC IO91', 700)).toBe(false); // me to someone, no DX set
    w.setDxCall('K1ABC');
    expect(at('G4ABC K1ABC RR73', 700)).toBe(true); // the DX to me
    expect(at('K1ABC G4ABC R-05', 700)).toBe(false); // (the order WSJT-X looks for: my call, then the DX's)
  });
});
