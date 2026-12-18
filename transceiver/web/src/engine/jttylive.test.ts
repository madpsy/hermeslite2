// JTTY's Tx box and over against a fake server: Send message, F9's live typing (commits under a frame queued, the
// idle flush, the filler and its 32-frame limit, PTT off), the lock, Esc, the function keys and Enter's steps, the
// Chat prefix, logging, the next QSO, the history.

import { describe, expect, it } from 'vitest';
import * as J from './jtty';
import { JttyLive, onAirText, prepare, type OverState } from './jttylive';

interface Call {
  op: 'start' | 'append' | 'cancel' | 'frequency';
  text?: string;
  final?: boolean;
  end?: boolean;
  hz?: number;
}

function rig(setName = 'Run', opts: { prefix?: boolean; profile?: J.Profile; exchange?: string } = {}) {
  const calls: Call[] = [];
  const said: string[] = [];
  const logged: { call: string; sent: string; rcvd: string }[] = [];
  let serial = 1;
  let now = 1000;
  const timers: { fn: () => void; at: number; id: number }[] = [];
  let tid = 0;
  const sets = J.defaultMacroSets();
  const live = new JttyLive(
    {
      start: (text, final) => (calls.push({ op: 'start', text, final }), null),
      append: (text, final, end) => calls.push({ op: 'append', text, final, end }),
      cancel: () => calls.push({ op: 'cancel' }),
      frequency: (hz) => calls.push({ op: 'frequency', hz }),
    },
    {
      myCall: () => 'M9PSY',
      myGrid: () => 'IO86',
      profile: () => opts.profile ?? 'none',
      exchange: () => opts.exchange ?? '',
      serial: () => serial,
      setSerial: (n) => (serial = n),
      set: () => sets.find((s) => s.name === setName)!,
      prefixOn: () => opts.prefix ?? true,
      say: (t) => said.push(t),
      log: (q) => logged.push(q),
      now: () => now,
      setTimer: (fn, ms) => (timers.push({ fn, at: now + ms, id: ++tid }), tid),
      clearTimer: (t) => {
        const i = timers.findIndex((x) => x.id === t);
        if (i >= 0) timers.splice(i, 1);
      },
    },
  );
  // The server: what's appended, how much has gone.
  let sent = 0;
  let queued = 0;
  const appended = () => calls.filter((c) => c.op === 'start' || c.op === 'append').map((c) => c.text).join('');
  const server = (p: Partial<OverState> = {}) => {
    const all = appended();
    // (done, as the server says it: everything taken has gone)
    const s = p.finished && !p.error ? all.length : sent;
    live.over({ finished: false, onAir: true, error: '', sentChars: s, pending: all.length - s, queued, framesSent: 0, frames: 0, rejected: '', sent: all, ...p });
  };
  return {
    live,
    calls,
    said,
    logged,
    serial: () => serial,
    server,
    setQueued: (q: number) => (queued = q),
    air: (n: number) => (sent = n),
    airAll: () => (sent = appended().length),
    wait: (ms: number) => {
      now += ms;
      for (const t of timers.filter((x) => x.at <= now)) {
        timers.splice(timers.indexOf(t), 1);
        t.fn();
      }
    },
    texts: () => calls.filter((c) => c.op === 'start' || c.op === 'append').map((c) => [c.text, !!c.final, !!c.end]),
  };
}

describe('Send message (PTT off)', () => {
  it('sends the box as an over of its own, its message ended, then clears what was sent', () => {
    const r = rig('Chat', { prefix: false });
    r.live.edit('CQ CQ DE M9PSY');
    r.live.send();
    expect(r.texts()).toEqual([
      ['CQ CQ DE M9PSY', true, false],
      ['', false, true],
    ]);
    expect(r.live.get().committed).toBe(14);
    expect(r.live.get().phase).toBe('ending');
    // locked: no edit into it
    expect(r.live.edit('XQ CQ DE M9PSY')).toBe(false);
    r.live.backspace();
    expect(r.live.get().box).toBe('CQ CQ DE M9PSY');
    // more typed meanwhile stays when it ends
    r.live.edit('CQ CQ DE M9PSY NEXT');
    r.airAll();
    r.server();
    expect(r.live.get().sentTo).toBe(14);
    expect(r.live.get().echo).toBe('CQ CQ DE M9PSY');
    r.server({ finished: true, onAir: false });
    expect(r.live.get()).toMatchObject({ phase: 'idle', box: ' NEXT', committed: 0 });
    expect(r.live.history.overs).toEqual(['CQ CQ DE M9PSY']);
  });

  it('puts the Chat set’s prefix on an over’s first text, unless it names my call', () => {
    const r = rig('Chat');
    r.live.edit('HELLO JOE');
    r.live.send();
    expect(r.texts()[0]).toEqual(['M9PSY: HELLO JOE', true, false]);
    expect(r.live.get().box).toBe('M9PSY: HELLO JOE');
    const q = rig('Chat');
    q.live.edit('HELLO DE M9PSY');
    q.live.send();
    expect(q.texts()[0]![0]).toBe('HELLO DE M9PSY');
    const run = rig('Run');
    run.live.edit('HELLO');
    run.live.send();
    expect(run.texts()[0]![0]).toBe('HELLO');
  });
});

describe('F9: live typing', () => {
  it('keys with the filler, commits complete words under a frame queued, flushes a half word after a pause', () => {
    const r = rig('Run');
    r.live.setPtt(true);
    expect(r.texts()).toEqual([['<<<<<', false, false]]);
    r.setQueued(J.SAMPLES_PER_FRAME * 2);
    r.server();
    expect(r.live.get().phase).toBe('on');
    r.live.appendText('HELLO ');
    r.live.appendText('WOR');
    // (more than a frame queued: nothing yet)
    expect(r.texts().length).toBe(1);
    r.setQueued(J.SAMPLES_PER_FRAME - 1);
    r.server();
    expect(r.texts()[1]).toEqual(['HELLO ', false, false]);
    expect(r.live.get().committed).toBe(6);
    // (the server hasn't taken it yet: nothing more in flight)
    r.server();
    expect(r.texts().length).toBe(2);
    // the half word goes after 1.5 s without a key
    r.wait(1499);
    expect(r.texts().length).toBe(2);
    r.wait(1);
    expect(r.texts()[2]).toEqual(['WOR', false, false]);
    // F9 off: the rest as the message's end, then the end, once the server has counted "WOR" (one text request in
    // flight at a time, so a refusal is known to be that one's)
    r.live.appendText('LD');
    r.live.setPtt(false);
    expect(r.texts().length).toBe(3);
    expect(r.live.get().armed).toBe(false);
    r.server();
    expect(r.texts().slice(3)).toEqual([
      ['LD', true, false],
      ['', false, true],
    ]);
    expect(r.live.get().phase).toBe('ending');
  });

  it('tops the filler up when the queue runs low, and drops PTT after 32 frames of it', () => {
    const r = rig('Run');
    r.live.setPtt(true);
    for (let i = 0; i < 40; i++) {
      r.airAll();
      r.setQueued(0);
      r.server();
    }
    const fill = r.texts().filter((t) => t[0] === J.FILLER).length;
    expect(fill).toBe(32);
    expect(r.said.at(-1)).toMatch(/^PTT dropped/);
    // only filler left: stopped at once
    expect(r.calls.at(-1)!.op).toBe('cancel');
    expect(r.live.get().armed).toBe(false);
  });

  it('stops at once at PTT off when only filler is left', () => {
    const r = rig('Run');
    r.live.setPtt(true);
    r.server();
    r.live.setPtt(false);
    expect(r.calls.at(-1)!.op).toBe('cancel');
  });

  it('Esc stops the over and clears the box', () => {
    const r = rig('Run');
    r.live.edit('CQ CQ');
    r.live.setPtt(true);
    r.live.abort();
    expect(r.calls.at(-1)!.op).toBe('cancel');
    expect(r.live.get()).toMatchObject({ box: '', committed: 0, armed: false });
  });
});

describe('the function keys and Enter', () => {
  it('sends Run’s CQ as an over, expanded in the box', () => {
    const r = rig('Run');
    r.live.macro(1);
    expect(r.live.get().box).toBe('CQ M9PSY CQ ');
    expect(r.texts()).toEqual([
      ['CQ M9PSY CQ ', true, false],
      ['', false, true],
    ]);
  });

  it('wants a DX call for %H and %L, and Call next for %Q', () => {
    const r = rig('Run');
    r.live.macro(2);
    expect(r.said).toEqual(['Enter a DX Call before sending this macro.']);
    r.live.setHisCall('k1abc');
    r.live.macro(6);
    expect(r.said.at(-1)).toBe('Enter a Call next before sending this macro.');
    expect(r.calls.length).toBe(0);
  });

  it('steps Enter through a Run QSO: CQ, call and exchange, TU (logged, the serial up)', () => {
    const r = rig('Run');
    r.live.enter();
    expect(r.texts()[0]![0]).toBe('CQ M9PSY CQ ');
    r.server({ finished: true, onAir: false });
    r.live.setHisCall('K1ABC');
    r.live.addReceived('599');
    r.live.addReceived('005');
    r.live.enter();
    expect(r.texts()[2]![0]).toBe('K1ABC 001 ');
    expect(r.live.get().step).toBe('exchangeSent');
    r.server({ finished: true, onAir: false });
    r.live.enter();
    expect(r.texts()[4]![0]).toBe('K1ABC TU CQ M9PSY CQ ');
    expect(r.logged).toEqual([{ call: 'K1ABC', sent: '599 001', rcvd: '599 005', timeOn: expect.any(Number) }]);
    expect(r.serial()).toBe(2);
    expect(r.live.get().sentX).toBe('002');
    expect(r.live.get().step).toBe('done');
    // typed text wins over the next macro
    r.server({ finished: true, onAir: false });
    r.live.edit('AGN');
    r.live.enter();
    expect(r.texts().at(-2)![0]).toBe('AGN');
  });

  it('opens the next QSO with TU NOW %Q %E%L', () => {
    const r = rig('Run');
    r.live.setHisCall('K1ABC');
    r.live.setField('nextCall', 'w9xyz');
    r.live.macro(6);
    expect(r.texts()[0]![0]).toBe('TU NOW W9XYZ 002 ');
    expect(r.logged[0]!.call).toBe('K1ABC');
    expect(r.live.get()).toMatchObject({ hisCall: 'W9XYZ', nextCall: '', step: 'exchangeSent' });
  });

  it('S&P says when there is no DX call', () => {
    const r = rig('S&P');
    r.live.enter();
    expect(r.said).toEqual(['Enter a DX Call first.']);
  });
});

describe('the rest', () => {
  it('recalls an earlier over into the unsent part', () => {
    const r = rig('Chat', { prefix: false });
    r.live.edit('FIRST');
    r.live.send();
    r.airAll();
    r.server({ finished: true, onAir: false });
    r.live.edit('dr');
    r.live.recall(-1);
    expect(r.live.get().box).toBe('FIRST');
    r.live.recall(1);
    expect(r.live.get().box).toBe('dr');
  });

  it('prepares text as WSJT-X does, unit for unit', () => {
    expect(prepare('a~b\0c\r\nd£')).toBe('a b c\n\nd#');
    expect(prepare('HELLO <<<<<')).toBe('HELLO <<<<<');
  });

  it('passes a new Tx frequency on while an over is on', () => {
    const r = rig('Run');
    r.live.frequency(1600);
    expect(r.calls.length).toBe(0);
    r.live.setPtt(true);
    r.live.frequency(1600);
    expect(r.calls.at(-1)).toEqual({ op: 'frequency', hz: 1600 });
  });
});

describe('the text on the air', () => {
  it('leaves out a filler block only part way on the air, never text', () => {
    expect(onAirText('CQ <<<<<', 5)).toBe('CQ ');
    expect(onAirText('CQ <<<<<', 8)).toBe('CQ <<<<<');
    expect(onAirText('TES<<<<<5TNX', 5)).toBe('TES');
    expect(onAirText('TES<<<<<<5TNX', 4)).toBe('TES');
    expect(onAirText('A<B', 2)).toBe('A<');
    expect(onAirText('A<<B', 3)).toBe('A<<');
    expect(onAirText('HELLO', 3)).toBe('HEL');
    expect(onAirText('', 0)).toBe('');
  });
});
