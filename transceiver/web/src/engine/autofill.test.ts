import { beforeEach, describe, expect, it, vi } from 'vitest';
vi.mock('./ticker', () => ({ every: () => () => {} }));
import { AutoFill, esmSlot, rttySure, type Env, type Field, type Side } from './autofill';
import { CwOver } from './cwturn';
import { DEFAULT_MEMORIES, PSK_MEMORIES, RTTY_MEMORIES } from './cwmem';

let now: number, call: string, side: Side, on: boolean, contest: boolean, dial: number;
let f: Record<Field, string>;
let lines: { atMs: number; text: string; sure: string; tx?: { sent: number } }[];
let a: AutoFill;
const env: Env = {
  now: () => now,
  on: () => on,
  side: () => side,
  me: () => 'M0XYZ',
  hz: () => dial,
  sameHz: 30,
  keyed: () => false,
  known: { listed: (c) => c === 'GM5WXA', country: () => true },
  getCall: () => call,
  setCall: (c) => void (call = c),
  fill: (k, v, was) => void ((f[k] === '' || f[k] === was) && (f[k] = v)),
  contest: () => contest,
};
const wait = (ms: number) => {
  for (let t = 0; t < ms; t += 200) {
    now += 200;
    a.look();
  }
};
/** Read as a decoder gives it: a character at a time, 165 ms each; then a pause. */
const hear = (s: string, pause = 1600, sure = '9') => {
  if (lines.at(-1)?.tx) lines = [...lines, { atMs: now, text: '', sure: '' }];
  for (const c of s) {
    const l = lines.at(-1)!;
    lines = [...lines.slice(0, -1), { ...l, text: l.text + c, sure: l.sure + sure }];
    now += 165;
    a.look();
  }
  wait(pause);
};
const send = (s: string) => {
  lines = [...lines, { atMs: now, text: s, sure: '', tx: { sent: s.length } }];
  wait(2000);
};
const log = () => {
  f = { RST_RCVD: '', SRX_STRING: '', NAME: '', QTH: '' };
  call = '';
  a.look();
};
beforeEach(() => {
  [now, call, side, on, contest, dial] = [1e6, '', 'run', true, true, 3_580_000];
  f = { RST_RCVD: '', SRX_STRING: '', NAME: '', QTH: '' };
  lines = [{ atMs: 1, text: '', sure: '' }];
  a = new AutoFill({ get: () => ({ lines }) }, env);
});

describe('CW: its text in lumps, some of it not settled', () => {
  let over: CwOver;
  const lump = (settled: string, pending = '') => {
    now += 2000;
    over.take(settled, '9'.repeat(settled.length), pending, '9'.repeat(pending.length));
    a.look();
  };
  const say = (s: string, ms = 3000) => {
    over.sent(s, now + ms);
    send(s);
    now += ms - 2000;
    a.look();
  };
  beforeEach(() => {
    a.close();
    over = new CwOver(() => now);
    a = new AutoFill({ get: () => ({ lines }), cw: over }, env);
  });
  it('QSOs, a word in two lumps', () => {
    say('CQ TEST M0XYZ');
    lump('', 'G4A');
    lump('G4ABC ');
    wait(3200);
    expect(call).toBe('G4ABC');
    say('G4ABC 5NN TT1');
    lump('5N', 'N 4');
    lump('N 44N');
    wait(3200);
    expect([f.RST_RCVD, f.SRX_STRING]).toEqual(['599', '449']);
    log();
    say('TU M0XYZ TEST');
    lump('DL1XYZ ');
    wait(3200);
    expect([call, f.SRX_STRING]).toEqual(['DL1XYZ', '']);
  });
  it('the side changed with noise being read that then goes: the next call whole', () => {
    side = 'answer';
    lump('', 'EE T');
    a.sideChanged();
    lump('CQ TEST G4ABC ');
    wait(3200);
    expect(call).toBe('G4ABC');
  });
  it('wiped with a call being read: not read again', () => {
    side = 'answer';
    lump('CQ TEST ', 'G4ABC');
    wait(3200);
    expect(call).toBe('G4ABC');
    log();
    lump('G4ABC ');
    lump('CQ TEST DL1XYZ ');
    wait(3200);
    expect(call).toBe('DL1XYZ');
  });
});

describe('calling CQ', () => {
  it('a contest’s QSOs, one after another, with nothing typed', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    expect(call).toBe('G4ABC');
    send('G4ABC 599 001 001 G4ABC');
    hear('TU 599 012 012 M0XYZ ');
    expect([f.RST_RCVD, f.SRX_STRING]).toEqual(['599', '012']);
    log();
    send('TU M0XYZ TEST');
    expect(call).toBe('');
    hear('DE GM5WXA GM5WXA ');
    expect(call).toBe('GM5WXA');
    expect(f.SRX_STRING).toBe('');
  });
  it('two answer: the first is worked, the other a click away; logged, it’s off the list', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    hear('DL1XYZ DL1XYZ ');
    expect(call).toBe('G4ABC');
    expect(a.get().map((s) => s.call)).toEqual(['DL1XYZ', 'G4ABC']);
    log();
    expect(a.get().map((s) => s.call)).toEqual(['DL1XYZ']);
    a.pick('DL1XYZ');
    send('DL1XYZ 599 002 002 DL1XYZ');
    hear('599 044 044 ');
    expect(f.SRX_STRING).toBe('044');
  });
  it('a call heard is offered for three minutes, then not', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    wait(170_000);
    expect(a.get()).toHaveLength(1);
    wait(20_000);
    expect(a.get()).toHaveLength(0);
  });
  it('what the operator deletes or changes isn’t put back; the call deleted, neither', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    send('G4ABC 599 001 001 G4ABC');
    hear('599 012 012 ');
    f.SRX_STRING = '';
    wait(2000);
    expect(f.SRX_STRING).toBe('');
    call = '';
    wait(2000);
    expect(call).toBe('');
  });
  it('before we’ve called CQ here, a call by itself isn’t an answer to us: listed only', () => {
    hear('G4ABC G4ABC ');
    expect([call, a.get().length]).toEqual(['', 1]);
  });
  it('their call put right by hand after we’ve called: their exchange still goes in', () => {
    side = 'answer';
    hear('CQ TEST G3ABC G3ABC CQ ');
    send('M0XYZ M0XYZ');
    call = 'G3ABD';
    wait(400);
    hear('M0XYZ 599 044 044 ');
    expect([call, f.SRX_STRING]).toEqual(['G3ABD', '044']);
  });
  it('two callers a letter apart, both read well: both offered', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    hear('G4ABD G4ABD ');
    expect([call, a.get().map((s) => s.call)]).toEqual(['G4ABC', ['G4ABD', 'G4ABC']]);
  });
  it('RTTY’s figures for how sure, as the others’', () => {
    a.close();
    a = new AutoFill({ get: () => ({ lines }), sure: rttySure }, env);
    side = 'answer';
    hear('TU G3ABC TEST ', 1600, '1');
    expect(call).toBe('');
    hear('TU G3ABC TEST ', 1600, '3');
    expect(call).toBe('G3ABC');
  });
  it('a contest’s number by itself, the report before it missed: the number, not a report', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    send('G4ABC 599 001 001 G4ABC');
    hear('449 ');
    expect([f.RST_RCVD, f.SRX_STRING]).toEqual(['', '449']);
  });
  it('an over refused, or not out yet, isn’t one sent', () => {
    side = 'answer';
    hear('CQ TEST G3ABC G3ABC CQ ');
    lines = [...lines, { atMs: now, text: 'M0XYZ M0XYZ', sure: '', tx: { sent: 0 } }];
    wait(1000);
    lines = lines.slice(0, -1);
    hear('GM5WXA 599 011 011 ');
    hear('CQ TEST DL1XYZ DL1XYZ CQ ');
    expect([call, f.SRX_STRING]).toEqual(['DL1XYZ', '']);
  });
  it('after their exchange, another’s that doesn’t say whose: theirs stays', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    send('G4ABC 599 001 001 G4ABC');
    hear('M0XYZ 599 012 012 ');
    hear('599 777 777 ');
    expect(f.SRX_STRING).toBe('012');
  });
  it('a line so long that its start is cut off goes on being read', () => {
    side = 'answer';
    lines = [{ atMs: 1, text: 'RYRY '.repeat(1200), sure: '9'.repeat(6000) }];
    a.close();
    a = new AutoFill({ get: () => ({ lines }) }, env);
    for (const c of ' CQ TEST G3ABC G3ABC CQ ') {
      const l = lines.at(-1)!;
      lines = [{ ...l, text: (l.text + c).slice(-6000), sure: (l.sure + '9').slice(-6000) }];
      wait(200);
    }
    wait(1000);
    expect(call).toBe('G3ABC');
  });
  it('what the operator typed stays, call and exchange', () => {
    call = 'F5AAA';
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    expect(call).toBe('F5AAA');
    log();
    hear('G4ABC G4ABC ');
    send('G4ABC 599 001 001 G4ABC');
    f.SRX_STRING = '999';
    hear('599 012 012 ');
    expect(f.SRX_STRING).toBe('999');
  });
  it('a call half read is never filled in, nor one read badly', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    const seen = new Set<string>();
    const set = vi.spyOn(env, 'setCall').mockImplementation((c) => void (seen.add(c), (call = c)));
    hear('G4ABC G4ABC');
    expect([...seen]).toEqual(['G4ABC']);
    set.mockRestore();
    log();
    hear('DL1XYZ ', 1600, '3');
    expect(call).toBe('');
    expect(a.get()[0]).toMatchObject({ call: 'DL1XYZ', solid: false });
  });
  it('asked again, the exchange read then', () => {
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    send('G4ABC 599 001 001 G4ABC');
    hear('XQ VKW PL ');
    expect(f.SRX_STRING).toBe('');
    send('AGN AGN');
    hear('599 012 012 599 012 012 ');
    expect(f.SRX_STRING).toBe('012');
  });
  it('off: the calls are listed, nothing filled in', () => {
    on = false;
    send('CQ TEST M0XYZ M0XYZ CQ');
    hear('G4ABC G4ABC ');
    expect(call).toBe('');
    expect(a.get()).toHaveLength(1);
  });
  it('a chat: name and QTH, no exchange', () => {
    contest = false;
    send('CQ CQ de M0XYZ M0XYZ pse k');
    hear('M0XYZ de G4ABC G4ABC pse k\n');
    send('G4ABC de M0XYZ\nUr RST 599');
    hear('M0XYZ de G4ABC\nUr RST 579 579. My name is Ann Ann, QTH Leeds.\nM0XYZ de G4ABC k\n');
    expect(f).toEqual({ RST_RCVD: '579', SRX_STRING: '', NAME: 'Ann', QTH: 'Leeds' });
  });
});

describe('answering', () => {
  beforeEach(() => void (side = 'answer'));
  it('the runner’s call, not its caller’s; its exchange to us, not the one to another', () => {
    hear('TU G3ABC TEST ', 400);
    hear('GM5WXA GM5WXA ');
    expect(call).toBe('G3ABC');
    hear('GM5WXA 599 011 011 GM5WXA ');
    expect(f.SRX_STRING).toBe('');
    hear('TU G3ABC TEST ');
    send('M0XYZ M0XYZ');
    hear('DL1XYZ 599 012 012 DL1XYZ ');
    expect(f.SRX_STRING).toBe('');
    hear('TU G3ABC TEST ');
    send('M0XYZ M0XYZ');
    hear('M0XYZ 599 013 013 M0XYZ ');
    expect([call, f.SRX_STRING]).toEqual(['G3ABC', '013']);
  });
  it('another CQ heard before we’ve called: that one; after: ours stays', () => {
    hear('CQ TEST G3ABC G3ABC CQ ');
    hear('CQ TEST DL1XYZ DL1XYZ CQ ');
    expect(call).toBe('DL1XYZ');
    send('M0XYZ M0XYZ');
    hear('CQ TEST G3ABC G3ABC CQ ');
    expect(call).toBe('DL1XYZ');
  });
  it('just worked: its next CQ isn’t filled in again there, only offered; the next station’s is', () => {
    hear('CQ TEST G3ABC G3ABC CQ ');
    log();
    hear('TU G3ABC TEST ');
    expect([call, a.get().length]).toEqual(['', 1]);
    hear('CQ TEST DL1XYZ DL1XYZ CQ ');
    expect(call).toBe('DL1XYZ');
  });
  it('a QSO given up: tuned well away, its call goes; a nudge keeps it', () => {
    hear('CQ TEST G3ABC G3ABC CQ ');
    send('M0XYZ M0XYZ');
    dial += 100;
    a.look();
    expect(call).toBe('G3ABC');
    dial += 2000;
    a.look();
    expect(call).toBe('');
  });
  it('tuned away: the call it filled in goes, one typed doesn’t', () => {
    hear('CQ TEST G3ABC G3ABC CQ ');
    dial += 1000;
    a.look();
    expect([call, a.get().length]).toEqual(['', 0]);
    call = 'F5AAA';
    a.look();
    dial += 1000;
    a.look();
    expect(call).toBe('F5AAA');
  });
});

it('what Enter sends: each side’s messages, in every set', () => {
  const label = (l: typeof RTTY_MEMORIES, s: Side, step: 'cq' | 'call' | 'exch') => l[esmSlot(l, s, step)]?.label;
  for (const l of [RTTY_MEMORIES, DEFAULT_MEMORIES]) expect((['cq', 'call', 'exch'] as const).map((x) => label(l, 'run', x))).toEqual(['CQ', 'Exch', 'TU']);
  expect((['cq', 'call', 'exch'] as const).map((x) => label(RTTY_MEMORIES, 'answer', x))).toEqual([undefined, 'My call', 'S&P exch']);
  expect((['call', 'exch'] as const).map((x) => label(DEFAULT_MEMORIES, 'answer', x))).toEqual(['My call', 'Exch']);
  expect((['call', 'exch'] as const).map((x) => label(PSK_MEMORIES, 'answer', x))).toEqual(['Answer', 'Report']);
});
