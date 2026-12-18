// The Tx box as people use it, on the model server (jttysim.ts): what receivers get, that every over ends, how
// long it lasts, what's left in the box. Then a fuzzer: thousands of random human sessions (typing at human speeds
// with pauses mid-word, pasting, backspacing, F9 at any moment, Send, Esc, the macro keys, text typed before F9 or
// while an over ends), each step checked against the rules no session may break.

import { describe, expect, it } from 'vitest';
import * as J from './jtty';
import { FRAME_MS, LEAD_MS, Sim, framesOf, norm } from './jttysim';

/** The longest an over may take to end after PTT off: its queued text, a frame playing, the lag, a tick or two. */
const endWithin = (frames: number) => (frames + 2) * FRAME_MS + 1000;

describe('Send (PTT off): the box as an over of its own', () => {
  it('a typed message goes whole, ends its message, and the over ends', () => {
    const s = new Sim();
    s.paste('CQ CQ DE M9PSY M9PSY K');
    s.live.send();
    s.settle();
    expect(s.heard()).toBe('CQ CQ DE M9PSY M9PSY K');
    expect(s.fillers()).toBe(0);
    expect(s.log.filter((l) => l.op === 'start')).toHaveLength(1);
    expect(s.log.find((l) => l.op === 'start')!.final).toBe(true);
    expect(s.duration()).toBeLessThan(endWithin(framesOf('CQ CQ DE M9PSY M9PSY K')));
    expect(s.live.get()).toMatchObject({ phase: 'idle', armed: false, box: '', committed: 0 });
    expect(s.live.get().echo).toBe('CQ CQ DE M9PSY M9PSY K');
    expect(s.live.history.overs).toEqual(['CQ CQ DE M9PSY M9PSY K']);
  });

  it('a call alone (one frame) goes and is echoed whole', () => {
    const s = new Sim();
    s.paste('M9PSY');
    s.live.send();
    s.settle();
    expect(s.heard()).toBe('M9PSY');
    expect(s.live.get().echo).toBe('M9PSY');
  });

  it('typing while it ends stays in the box for the next over', () => {
    const s = new Sim();
    s.paste('FIRST OVER');
    s.live.send();
    s.run(500);
    s.type('NEXT');
    s.settle();
    expect(s.heard()).toBe('FIRST OVER');
    expect(s.live.get().box).toBe('NEXT');
    s.live.send();
    s.settle();
    expect(s.overs).toHaveLength(2);
    expect(s.heard()).toBe('NEXT');
  });

  it('Send with an empty box sends nothing', () => {
    const s = new Sim();
    s.live.send();
    s.run(3000);
    expect(s.overs).toHaveLength(0);
  });
});

describe('F9: live typing', () => {
  it('text typed before F9, ending mid-word, all goes without another key (the stuck "123")', () => {
    const s = new Sim();
    s.paste('TEST 123');
    s.live.setPtt(true);
    s.run(J.IDLE_FLUSH_MS + 3 * FRAME_MS);
    expect(s.live.get().committed).toBe(8);
    expect(norm(J.stripFiller(s.over!.taken))).toBe('TEST 123');
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('TEST 123');
  });

  it('text typed before F9, whole words, goes at once', () => {
    const s = new Sim();
    s.paste('CQ CQ DE M9PSY ');
    s.live.setPtt(true);
    expect(s.log[0]).toMatchObject({ op: 'start', text: 'CQ CQ DE M9PSY ' });
    s.run(200);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('CQ CQ DE M9PSY');
    expect(s.fillers()).toBe(0);
  });

  it('typing at a human speed: every word goes, and F9 off ends it after the last', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.run(1000);
    s.type('HELLO JOE THANKS FOR THE CALL ', 220);
    s.type('NAME IS NATHAN ', 180);
    s.live.setPtt(false);
    const off = s.now;
    const left = s.live.get().box.slice(s.live.get().sentTo);
    s.settle();
    expect(s.heard()).toBe('HELLO JOE THANKS FOR THE CALL NAME IS NATHAN');
    expect(s.overs[0]!.finishedAt! - off).toBeLessThan(endWithin(framesOf(left)));
  });

  it('a pause mid-word: the half word goes after the pause, the rest when typed', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.run(500);
    s.type('THE WEA', 150);
    s.run(4000);
    expect(norm(J.stripFiller(s.over!.taken))).toBe('THE WEA');
    s.type('THER IS FINE ', 150);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard().replace(/ /g, '')).toBe('THEWEATHERISFINE');
    expect(s.heard().startsWith('THE ')).toBe(true);
  });

  it('a word, a pause (it goes), then the space and the next words typed on without a pause: each goes, no silence', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.run(500);
    s.type('HELLO', 150);
    s.run(4000);
    expect(norm(J.stripFiller(s.over!.taken))).toBe('HELLO');
    s.type(' WORLD HOW ARE YOU TODAY MY FRIEND ', 250);
    expect(norm(J.stripFiller(s.over!.taken))).toMatch(/^HELLO WORLD HOW ARE YOU/);
    expect(s.over!.longestDry).toBeLessThan(48_000);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('HELLO WORLD HOW ARE YOU TODAY MY FRIEND');
  });

  it('pasting a long message while keyed: all of it goes, then F9 off ends it', () => {
    const s = new Sim();
    const text = 'RIG IS A HERMES LITE 2 AT 5 W INTO A DIPOLE AT 10 M WX IS COLD AND WET HERE TODAY ';
    s.live.setPtt(true);
    s.run(300);
    s.paste(text);
    s.run(200);
    s.live.setPtt(false);
    const off = s.now;
    s.settle();
    expect(s.heard()).toBe(norm(text));
    expect(s.overs[0]!.finishedAt! - off).toBeLessThan(endWithin(framesOf(text)));
  });

  it('F9 off with lots still queued: it all goes first, no filler after', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.paste('ONE TWO THREE FOUR FIVE SIX SEVEN EIGHT NINE TEN ');
    s.run(500);
    s.live.setPtt(false);
    const fillersAtOff = s.fillers();
    s.settle();
    expect(s.heard()).toBe('ONE TWO THREE FOUR FIVE SIX SEVEN EIGHT NINE TEN');
    expect(s.fillers()).toBe(fillersAtOff);
  });

  it('F9 with nothing typed: the filler keys it, and it drops itself after 32 frames', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.settle(200_000);
    expect(s.fillers()).toBe(J.MAX_FILLER_FRAMES);
    expect(s.said.at(-1)).toMatch(/^PTT dropped/);
    expect(s.duration()).toBeLessThan((J.MAX_FILLER_FRAMES + 2) * FRAME_MS + 1000);
    expect(s.heard()).toBe('');
  });

  it('F9 and nothing for a while, then typing: the text goes and the filler count starts again', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.run(20 * FRAME_MS);
    s.type('SORRY QRM ', 150);
    s.run(20 * FRAME_MS);
    expect(s.live.get().armed).toBe(true);
    s.type('BACK NOW ', 150);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('SORRY QRM BACK NOW');
  });

  it('F9 off with only filler left stops at once', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.run(3000);
    s.live.setPtt(false);
    expect(s.log.at(-1)!.op).toBe('cancel');
    s.settle();
    expect(s.live.get().phase).toBe('idle');
  });

  it('F9 pressed twice quickly: no over left on', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.live.setPtt(false);
    s.settle(20_000);
    expect(s.live.get()).toMatchObject({ phase: 'idle', armed: false });
    expect(s.over!.done || s.over!.cancelled).toBe(true);
  });

  it('Send while keyed is PTT off', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.type('73 ', 150);
    s.live.send();
    s.settle();
    expect(s.heard()).toBe('73');
    expect(s.live.get().armed).toBe(false);
  });

  it('backspace fixes a typo before it goes; what has gone stays locked', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.run(300);
    s.type('HELLP', 120);
    s.live.backspace();
    s.type('O ', 120);
    s.run(5000);
    const c = s.live.get().committed;
    expect(s.live.edit('X' + s.live.get().box.slice(1))).toBe(false);
    for (let i = 0; i < 10; i++) s.live.backspace();
    expect(s.live.get().committed).toBe(c);
    expect(s.live.get().box.length).toBe(c);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('HELLO');
  });

  it('Esc stops at once, clears the box, and nothing more is sent', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.type('A LONG MESSAGE THAT IS CUT ', 100);
    s.live.abort();
    const n = s.log.length;
    expect(s.log.at(-1)!.op).toBe('cancel');
    s.run(10_000);
    expect(s.log.length).toBe(n);
    expect(s.live.get()).toMatchObject({ phase: 'idle', armed: false, box: '', committed: 0 });
  });

  it('the over after an Esc starts fresh', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.type('CUT ', 100);
    s.live.abort();
    s.run(1000);
    s.paste('AGAIN');
    s.live.send();
    s.settle();
    expect(s.heard()).toBe('AGAIN');
  });

  it('a request the server refuses: its text is open in the box again, and goes with the next key', () => {
    const s = new Sim();
    let refusals = 1;
    s.refuse = (t) => t.includes('BAD') && refusals-- > 0;
    s.live.setPtt(true);
    s.run(300);
    s.type('BAD ', 100);
    s.run(3000);
    expect(s.said.some((m) => /refused/.test(m))).toBe(true);
    expect(s.live.get().committed).toBe(0);
    expect(s.live.get().box).toBe('BAD ');
    s.type('GOOD WORDS ', 150);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('BAD GOOD WORDS');
  });

  it('a request the server never answers holds nothing up for more than 2 s', () => {
    const s = new Sim();
    let lost = 1;
    s.lose = (t) => t.includes('GONE') && lost-- > 0;
    s.live.setPtt(true);
    s.run(300);
    s.type('GONE ', 100);
    s.run(1000);
    s.type('STILL HERE ', 150);
    s.run(6000);
    expect(norm(J.stripFiller(s.over!.taken))).toBe('STILL HERE');
    expect(s.over!.longestDry).toBeLessThan(3 * 48_000);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('STILL HERE');
  });

  it('a start the server refuses (another transmission on, not ready): the text stays in the box', () => {
    const s = new Sim();
    let n = 1;
    s.refuse = () => n-- > 0;
    s.paste('MY CAREFULLY TYPED TEXT');
    s.live.send();
    s.settle();
    expect(s.live.get().box).toBe('MY CAREFULLY TYPED TEXT');
    expect(s.said.length).toBeGreaterThan(0);
    s.live.send();
    s.settle();
    expect(s.heard()).toBe('MY CAREFULLY TYPED TEXT');
    expect(s.live.get().box).toBe('');
  });

  it('text the server always refuses: not sent again and again, the filler goes on, the text stays in the box', () => {
    const s = new Sim();
    s.refuse = (t) => t.includes('BAD');
    s.live.setPtt(true);
    s.run(300);
    s.type('BAD ', 100);
    s.run(20_000);
    expect(s.log.filter((l) => l.text?.includes('BAD'))).toHaveLength(1);
    expect(s.over!.longestDry).toBeLessThan(48_000);
    expect(s.live.get().armed).toBe(true);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('');
    expect(s.live.get().box).toBe('BAD ');
  });
});

describe('during the tail of an over (Tx → Rx)', () => {
  const tail = () => {
    const s = new Sim();
    s.paste('A LONGER MESSAGE GOING OUT NOW ');
    s.live.send();
    s.run(3000);
    expect(s.live.get().phase).toBe('ending');
    return s;
  };

  it('F9 keys again as soon as it has gone, and what\'s typed meanwhile goes in the new over', () => {
    const s = tail();
    s.live.setPtt(true);
    s.type('MORE TO SAY ', 150);
    expect(s.overs).toHaveLength(1);
    s.run(30_000);
    expect(s.overs).toHaveLength(2);
    expect(s.live.get().armed).toBe(true);
    expect(s.heard(0)).toBe('A LONGER MESSAGE GOING OUT NOW');
    s.live.setPtt(false);
    s.settle();
    expect(s.heard(1)).toBe('MORE TO SAY');
    expect(s.overs.every((o) => o.late === 0)).toBe(true);
  });

  it('F9 on and off again in the tail: no new over, what\'s typed stays in the box... or goes, if typed', () => {
    const s = tail();
    s.live.setPtt(true);
    s.live.setPtt(false);
    s.settle();
    expect(s.overs).toHaveLength(1);
    const t = tail();
    t.live.setPtt(true);
    t.type('AND THIS ', 120);
    t.live.setPtt(false);
    t.settle();
    expect(t.overs).toHaveLength(2);
    expect(t.heard(1)).toBe('AND THIS');
  });

  it('Send in the tail sends the box as the next over', () => {
    const s = tail();
    s.paste('NEXT ONE');
    s.live.send();
    s.settle();
    s.settle();
    expect(s.overs.map((_, i) => s.heard(i))).toEqual(['A LONGER MESSAGE GOING OUT NOW', 'NEXT ONE']);
    expect(s.overs.every((o) => o.late === 0)).toBe(true);
  });

  it('an F-key in the tail (its own PTT on and off) sends next', () => {
    const s = tail();
    s.live.macro(1);
    s.settle();
    s.settle();
    expect(s.overs.map((_, i) => s.heard(i))).toEqual(['A LONGER MESSAGE GOING OUT NOW', 'CQ M9PSY CQ']);
  });

  it('F9 just after Esc, before the server has stopped: nothing joins the stopping over, it keys again after', () => {
    const s = new Sim({ statusMs: 400, cmdDelayMs: 300 });
    s.live.setPtt(true);
    s.type('CUT HERE ', 100);
    s.live.abort();
    s.live.setPtt(true);
    s.type('AGAIN ', 100);
    s.run(10_000);
    expect(s.overs).toHaveLength(2);
    expect(s.overs[0]!.cancelled).toBe(true);
    expect(s.overs[0]!.late).toBe(0);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard(1)).toBe('AGAIN');
  });

  it('Esc in the tail forgets what was asked for', () => {
    const s = tail();
    s.live.setPtt(true);
    s.live.abort();
    s.run(30_000);
    expect(s.overs).toHaveLength(1);
    expect(s.live.get()).toMatchObject({ phase: 'idle', armed: false });
  });
});

describe('the macro keys', () => {
  it('Run F1 sends the CQ as an over', () => {
    const s = new Sim();
    s.live.macro(1);
    s.settle();
    expect(s.heard()).toBe('CQ M9PSY CQ');
  });

  it('a Run QSO by Enter: CQ, the exchange, TU (logged)', () => {
    const s = new Sim();
    s.live.enter();
    s.settle();
    s.live.setHisCall('K1ABC');
    s.live.addReceived('599');
    s.live.addReceived('005');
    s.live.enter();
    s.settle();
    s.live.enter();
    s.settle();
    expect(s.overs.map((_, i) => s.heard(i))).toEqual(['CQ M9PSY CQ', 'K1ABC 001', 'K1ABC TU CQ M9PSY CQ']);
    expect(s.logged).toHaveLength(1);
  });

  it('a key pressed while keyed adds its text to the over', () => {
    const s = new Sim();
    s.live.setPtt(true);
    s.run(300);
    s.live.setHisCall('K1ABC');
    s.live.macro(5);
    s.run(3000);
    s.live.setPtt(false);
    s.settle();
    expect(s.heard()).toBe('K1ABC');
  });

  it('Chat: the prefix on the over\'s first text', () => {
    const s = new Sim({ set: 'Chat', prefix: true });
    s.paste('HELLO');
    s.live.send();
    s.settle();
    expect(s.heard()).toBe('M9PSY: HELLO');
  });

  it('two overs back to back from the keys, each whole', () => {
    const s = new Sim();
    s.live.macro(1);
    s.settle();
    s.live.macro(1);
    s.settle();
    expect(s.overs.map((_, i) => s.heard(i))).toEqual(['CQ M9PSY CQ', 'CQ M9PSY CQ']);
  });
});

// ---------------------------------------------------------------------------------------------------------------
// The fuzzer

/** A small PRNG (mulberry32), so a failing seed can be run again. */
function rng(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const WORDS = ['CQ', 'DE', 'M9PSY', 'K1ABC', 'TNX', 'FER', 'CALL', 'UR', 'RST', '599', 'NAME', 'NATHAN', 'QTH', 'GLASGOW', 'RIG', 'HL2', 'ANT', 'DIPOLE', 'WX', 'COLD', 'HW', 'CPY', 'BK', 'TU', '73', 'SK', '123', 'TEST', 'HELLO', 'GOOD', 'EVENING'];

/** What receivers got is what was sent: the same characters in order, nothing lost or added, no two words run
 * together; a word split only where a pause sent its first part on its own (`splitOk`: its first part's end). */
function sameText(heard: string, sent: string, splitOk: Set<string>): boolean {
  // (a "<" typed is what the filler's made of: next to it, receivers can't tell them apart)
  heard = norm(heard.replace(/</g, ' '));
  sent = norm(sent.replace(/</g, ' '));
  if (heard.replace(/ /g, '') !== sent.replace(/ /g, '')) return false;
  const bounds = (t: string) => {
    const b = new Set<number>();
    let n = 0;
    for (const w of t.split(' ').filter(Boolean)) b.add((n += w.length));
    return b;
  };
  const h = bounds(heard);
  const x = bounds(sent);
  for (const b of x) if (!h.has(b)) return false;
  // (an extra split: only after a part a pause sent on its own)
  let n = 0;
  for (const w of heard.split(' ').filter(Boolean)) {
    n += w.length;
    if (!x.has(n) && !splitOk.has(w)) return false;
  }
  return true;
}

interface Watch {
  /** Text in the box (all of it) when PTT went off or Send was pressed: the over must carry exactly this. */
  expect: string | null;
  cancelled: boolean;
  offAt: number | null;
  queuedFramesAtOff: number;
}

function session(seed: number, opts: ConstructorParameters<typeof Sim>[0] = {}): void {
  const r = rng(seed);
  const trace: string[] = [];
  const s = new Sim({ ...opts, set: opts.set ?? (r() < 0.25 ? 'Chat' : r() < 0.5 ? 'S&P' : 'Run'), prefix: r() < 0.5 });
  if ((globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env.JTTY_DUMP) {
    let was = '';
    s.live.subscribe(() => {
      const g = s.live.get();
      const k = `${g.phase} armed=${g.armed} c=${g.committed} box=${JSON.stringify(g.box)}`;
      if (k !== was) trace.push(`${s.now} ${(was = k)}`);
    });
  }
  // (now and then a request the server refuses: what a refused one carried is in the box again, never heard)
  const refusing = r() < 0.3;
  s.refuse = (t) => refusing && !J.isFiller(t) && r() < 0.05;
  const pick = <T,>(xs: T[]) => xs[Math.floor(r() * xs.length)]!;
  const watch = new Map<number, Watch>();
  let lastKey = -1e9;
  let keyedAt = Infinity;
  const checked = new Set<number>();
  const fail = (why: string) => {
    if ((globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env.JTTY_DUMP) console.error(JSON.stringify(s.log.slice(-45)) + '\nTRACE\n' + trace.slice(-25).join('\n'));
    throw new Error(`seed ${seed} at ${s.now} ms: ${why}\n${JSON.stringify(s.log.slice(-8))} refusedAt ${s.refusedAt} said ${JSON.stringify(s.said.slice(-3))}\nqueued ${JSON.stringify(s.overs.map((o) => o.reqs.map((q) => q.text)))}\nbox ${JSON.stringify(s.live.get().box)} committed ${s.live.get().committed} phase ${s.live.get().phase}`);
  };
  const overIndex = () => s.overs.length - 1;
  // (an over no longer keyed, however that came about: what it must carry is what has been committed to it)
  const record = () => {
    const i = overIndex();
    const o = s.overs[i];
    const st = s.live.get();
    if (!o || watch.has(i) || st.armed || o.cancelled) return;
    if (st.phase !== 'ending' && o.endedAt === null && !o.done) return;
    watch.set(i, { expect: norm(st.box.slice(0, st.committed)), cancelled: false, offAt: s.now, queuedFramesAtOff: framesOf(st.box.slice(st.sentTo)) + 1 });
  };
  const check = () => {
    record();
    const st = s.live.get();
    // the locked part never runs past the box
    if (st.committed > st.box.length || st.sentTo > st.committed) fail('committed past the box');
    // no stranded text: keyed, a pause long enough, nothing left uncommitted
    // (from the last key, PTT on, or a refusal, whose text waits for an edit)
    if (!st.armed) keyedAt = Infinity;
    else if (keyedAt === Infinity) keyedAt = s.now;
    const since = Math.max(lastKey, keyedAt, s.over?.startedAt ?? 0, s.refusalToldAt + 1e9 * Number(s.refusalToldAt >= lastKey));
    if (st.armed && st.phase === 'on' && J.trimmed(st.box.slice(st.committed)) && s.now - since > J.IDLE_FLUSH_MS + 2 * FRAME_MS + 600 + (opts.cmdDelayMs ?? 0) + (opts.statusMs ?? 100)) fail('text left uncommitted while keyed');
    // never two overs at once, never a request to one that's ending (its text would be lost)
    if (s.log.some((l) => l.op === 'refused')) fail('an over started while one was on');
    s.overs.forEach((o, i) => o.late && fail(`over ${i}: ${o.late} request(s) after its end`));
    // keyed, the transmitter never goes silent (receivers lose the over): the filler keeps it going
    const o = s.over;
    if (o && st.armed && !o.ended && !o.done && !o.cancelled && o.dry > (opts.cmdDelayMs ?? 0) * 48 + 1.2 * 48_000) fail(`silent ${(o.dry / 48_000).toFixed(1)} s while keyed`);
    // a finished over: what receivers got is the text the page took out of the box for it, nothing lost or added
    s.overs.forEach((o, i) => {
      if (o.pageText === null || checked.has(i)) return;
      if (watch.get(i)?.cancelled) return void checked.add(i); // (Esc: the box cleared, the over cut short)
      checked.add(i);
      // (a refused request's text, said so to the operator, is all that may be missing)
      let want = o.pageText;
      for (const t of o.refused) if (!sameText(s.heard(i), norm(want), o.splitOk) && want.includes(t)) want = want.replace(t, ' ');
      if (!sameText(s.heard(i), norm(want), o.splitOk)) fail(`over ${i} heard ${JSON.stringify(s.heard(i))}, the box gave it ${JSON.stringify(norm(o.pageText))}`);
    });
    // every over ends: after PTT off within its queued text; keyed with nothing, within 32 filler frames
    s.overs.forEach((o, i) => {
      if (o.done || o.cancelled || o.error) return;
      const w = watch.get(i);
      if (w?.offAt != null && s.now - w.offAt > endWithin(w.queuedFramesAtOff)) fail(`over ${i} not ended ${s.now - w.offAt} ms after PTT off`);
      if (s.now - o.onAirAt > 10 * 60_000) fail(`over ${i} on for ten minutes`);
    });
    // PTT dropped for the filler only after its 32 frames in a row (never with text still going)
    for (const run of s.dropRuns.splice(0)) if (run < J.MAX_FILLER_FRAMES) fail(`PTT dropped after ${run} filler frames`);
    // the filler is bounded
    s.overs.forEach((o, i) => {
      let run = 0;
      for (const q of o.reqs) {
        run = J.isFiller(q.text) ? run + 1 : 0;
        if (run > J.MAX_FILLER_FRAMES) fail(`over ${i}: ${run} filler frames in a row`);
      }
    });
  };
  const step = (ms: number) => {
    const end = s.now + ms;
    while (s.now < end) {
      s.run(Math.min(100, end - s.now));
      check();
    }
  };
  const key = (text: string, gap: number) => {
    for (const ch of text) {
      s.live.appendText(ch);
      lastKey = s.now;
      step(gap);
    }
  };

  const actions = 25 + Math.floor(r() * 30);
  for (let n = 0; n < actions; n++) {
    const x = r();
    const st = s.live.get();
    const boxBefore = st.box;
    const keyBefore = lastKey;
    if (x < 0.45) {
      // a word or two at a human speed (fast typist to hunt-and-peck), maybe stopping mid-word
      const w = pick(WORDS) + (r() < 0.5 ? ' ' + pick(WORDS) : '');
      const cut = r() < 0.2 ? Math.max(1, Math.floor(r() * w.length)) : w.length;
      // (the space now and then before the word, as after a pause, and now and then doubled)
      const lead = r() < 0.15 ? ' ' : r() < 0.05 ? '  ' : '';
      key(lead + w.slice(0, cut) + (cut === w.length && r() < 0.8 ? (r() < 0.05 ? '  ' : ' ') : ''), 60 + Math.floor(r() * 400));
    } else if (x < 0.5) {
      s.live.appendText(pick(WORDS) + ' ' + pick(WORDS) + (r() < 0.5 ? ' ' : ''));
      lastKey = s.now;
    } else if (x < 0.6) {
      s.live.setPtt(!st.armed);
      record();
      lastKey = s.now;
    } else if (x < 0.65) {
      s.live.send();
      record();
    } else if (x < 0.68) {
      const i = overIndex();
      if (i >= 0) watch.set(i, { ...(watch.get(i) ?? { expect: null, offAt: s.now, queuedFramesAtOff: 0 }), cancelled: true });
      s.live.abort();
    } else if (x < 0.71) {
      for (let k = Math.floor(r() * 4); k >= 0; k--) s.live.backspace();
      lastKey = s.now;
    } else if (x < 0.75) {
      // a function key, any of them, Shift too (some key PTT, some end the over, some log)
      s.live.macro(1 + Math.floor(r() * J.MACRO_KEYS));
      record();
      lastKey = s.now;
    } else if (x < 0.78) {
      s.live.enter();
      record();
      lastKey = s.now;
    } else if (x < 0.8) {
      // a click in the panes: a DX call, a word into the received exchange, Call next
      const y = r();
      if (y < 0.5) s.live.setHisCall(pick(['K1ABC', 'DL1XYZ', 'G4ABC', 'JA1QRZ']), Math.round(r() * 30 - 20));
      else if (y < 0.8) s.live.addReceived(pick(['599', '001', '5NN', 'MA', '3A']));
      else s.live.setField('nextCall', pick(['W1AW', 'EA8XX', '']));
    } else if (x < 0.82) {
      s.live.recall(r() < 0.5 ? 1 : -1);
      lastKey = s.now;
    } else if (x < 0.84) {
      s.live.frequency(500 + Math.floor(r() * 2000));
    } else if (x < 0.85) {
      key(pick(WORDS).toLowerCase() + ' ', 120);
    } else {
      // a pause: reading, thinking, listening (up to half a minute), now and then away from the keyboard for longer
      const y = r();
      step(y < 0.04 ? 70_000 + Math.floor(r() * 50_000) : 200 + Math.floor(r() * (y < 0.2 ? 30_000 : 5_000)));
    }
    // (a key that changed nothing in the box isn't one: Ctrl+Up with no history, a macro that only says why not)
    if (lastKey !== keyBefore && s.live.get().box === boxBefore && x >= 0.5) lastKey = keyBefore;
  }
  // the session ends: PTT off, everything settles, every over ended
  if (s.live.get().armed) {
    s.live.setPtt(false);
    record();
  }
  step(200_000);
  check();
  const st = s.live.get();
  if (st.phase !== 'idle' || st.armed) fail('an over still on at the end');
  s.overs.forEach((o, i) => (o.done || o.error) && !checked.has(i) && fail(`over ${i} never checked`));
  STATS.sessions++;
  STATS.simMs += s.now;
  STATS.overs += s.overs.length;
  STATS.checked += checked.size;
  STATS.chars += s.overs.reduce((n, _, i) => n + s.heard(i).length, 0);
  STATS.fillerDrops += s.said.filter((m) => /^PTT dropped/.test(m)).length;
}

/** What the sessions did, checked at the end so the fuzzer can't quietly stop exercising a path. */
const STATS = { sessions: 0, simMs: 0, overs: 0, checked: 0, chars: 0, fillerDrops: 0 };

/** More sessions: JTTY_FUZZ=50000 npx vitest run src/engine/jttylive.human.test.ts (the coverage floor is for 2,000). */
const RUNS = Number((globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env.JTTY_FUZZ ?? 2000);

describe('random human sessions', () => {
  it(`break none of the rules (${RUNS} sessions)`, () => {
    for (let seed = 1; seed <= RUNS; seed++) session(seed);
  }, 3_600_000);

  it('nor over a slow link (state each 400 ms, commands 300 ms late; 500 sessions)', () => {
    for (let seed = 10_001; seed <= 10_500; seed++) session(seed, { statusMs: 400, cmdDelayMs: 300 });
  }, 600_000);

  it('and covered what they should', () => {
    expect(STATS.sessions).toBe(RUNS + 500);
    expect(STATS.overs).toBeGreaterThan(5000);
    expect(STATS.checked).toBeGreaterThan(3500);
    expect(STATS.chars).toBeGreaterThan(150_000);
    expect(STATS.fillerDrops).toBeGreaterThan(20);
  });
});

// (LEAD_MS: the engine's lead, part of the model's timing)
void LEAD_MS;
