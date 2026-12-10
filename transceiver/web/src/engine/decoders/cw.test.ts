import { describe, expect, it, vi } from 'vitest';

// (the worker isn't started: what goes to it is recorded, what comes back is given by hand)
const sent: { key: string; gen: number; rate: number; n: number }[] = [];
let state: { state: string; error?: string } = { state: 'ready' };
const watchers = new Set<() => void>();
vi.mock('./cwpool', () => ({
  open: () => {},
  close: () => {},
  flush: () => {},
  audio: (key: string, gen: number, rate: number, x: Float32Array) => sent.push({ key, gen, rate, n: x.length }),
  poolState: () => state,
  onPoolState: (f: () => void) => (watchers.add(f), () => watchers.delete(f)),
}));

const { CwInstance, grow, READING_MS, SEND_LEAD_MS, BEHIND_MS } = await import('./cw');
const cwsent = await import('../cwsent');
const { wordKind } = await import('../cwwords');

const spec = { kind: 'cw' as const, opts: {}, lossless: true };
const text = (gen: number, settled: string, pending = '', sure = '9'.repeat(settled.length)) => ({
  type: 'text' as const,
  key: 'x',
  gen,
  settled,
  sure,
  pending,
  pendingSure: '9'.repeat(pending.length),
});

describe('the CW decoder', () => {
  it('feeds the reader 12 kHz mono, reads text into a line per frequency, a retune starting a new one', () => {
    let dial = 7_025_000;
    let now = 1_000;
    const c = new CwInstance(1, spec, () => dial, () => now);
    expect(c.get().status).toBe('ready');
    c.feed(new Float32Array(4800 * 2), 2, NaN, false);
    expect(sent.at(-1)).toMatchObject({ gen: 0, rate: 12000, n: 1200 });
    c.take(text(0, 'CQ CQ DE ', 'M0A'));
    expect(c.get().lines).toEqual([{ freqHz: 7_025_000, atMs: 1_000, text: 'CQ CQ DE ', sure: '999999999', gen: 0 }]);
    expect(c.get().pending).toBe('M0A');
    // (a small retune: the same line, its frequency followed)
    dial = 7_025_030;
    c.feed(new Float32Array(480), 1, NaN, false);
    expect(c.get().lines).toHaveLength(1);
    expect(c.get().lines[0]!.freqHz).toBe(7_025_030);
    // A retune: a new line; the old one's last text (the worker settles it under the old gen) on the old line
    dial = 7_030_000;
    now = 2_000;
    c.feed(new Float32Array(480), 1, NaN, false);
    expect(sent.at(-1)!.gen).toBe(1);
    c.take(text(0, 'M0ABC K'));
    c.take(text(1, 'TEST '));
    expect(c.get().lines.map((l) => [l.freqHz, l.text])).toEqual([
      [7_025_030, 'CQ CQ DE M0ABC K'],
      [7_030_000, 'TEST '],
    ]);
    // (two retunes back: dropped)
    dial = 7_040_000;
    c.feed(new Float32Array(480), 1, NaN, false);
    c.take(text(0, 'late'));
    expect(c.get().lines.map((l) => l.text)).toEqual(['CQ CQ DE M0ABC K', 'TEST ', '']);
    c.stop();
  });

  it('the speed: from the keying at the note heard; the note and speed only while text is read', () => {
    let now = 1_000;
    const c = new CwInstance(1, spec, () => 14_025_000, () => now);
    const sig = (pitch: number) => c.take({ type: 'signal', key: 'x', gen: 0, pitch, wpm: 99 });
    sig(600);
    expect(c.get().wpm).toBe(0);
    // 20 WPM at 600 Hz, 48 kHz (the receiver's audio): "CQ TEST DE M0ABC" (the reader's own 99 isn't used)
    const M: Record<string, string> = { C: '-.-.', Q: '--.-', T: '-', E: '.', S: '...', D: '-..', M: '--', '0': '-----', A: '.-', B: '-...' };
    const runs: [number, number][] = [[0, 10]];
    for (const ch of 'CQ TEST DE M0ABC') {
      if (ch === ' ') runs.push([0, 4]);
      else for (const e of M[ch]!) runs.push([1, e === '.' ? 1 : 3], [0, 1]);
      runs.push([0, 2]);
    }
    const x = new Float32Array(Math.round(runs.reduce((a, r) => a + r[1], 0) * 0.06 * 48000));
    let i = 0;
    for (const [on, d] of runs) for (let k = 0, len = Math.round(d * 0.06 * 48000); k < len && i < x.length; k++, i++) x[i] = on ? 0.3 * Math.min(1, k / 240, (len - k) / 240) * Math.sin((2 * Math.PI * 600 * i) / 48000) : 0;
    for (let o = 0; o < x.length; o += 4800) c.feed(x.subarray(o, o + 4800), 1, NaN, false);
    sig(600);
    expect(Math.abs(c.get().wpm - 20)).toBeLessThan(1.5);
    expect(c.get().reading).toBe(false);
    c.take(text(0, 'CQ '));
    expect(c.get().reading).toBe(true);
    now += READING_MS + 1;
    sig(610);
    expect(c.get().reading).toBe(false);
    c.stop();
  });

  it('what we send: its own line, filled in as it goes; read text placed by when it was heard; stop drops the rest', () => {
    vi.useFakeTimers();
    let now = 10_000;
    const c = new CwInstance(1, spec, () => 7_025_000, () => now);
    c.take(text(0, 'CQ DE M0ABC '));
    // (another receiver's sending isn't this decoder's)
    cwsent.emit({ type: 'text', sent: { rx: 2, text: 'X', wpm: 20, atMs: now } });
    expect(c.get().lines).toHaveLength(1);
    // "EE " at 20 wpm: E a dit and three up (240 ms), E again, the space four more dits (240 ms).
    cwsent.emit({ type: 'text', sent: { rx: 1, text: 'EE ', wpm: 20, atMs: now } });
    const tx = () => c.get().lines.at(-1)!;
    expect(tx().tx).toMatchObject({ wpm: 20, sent: 0, ends: [10_340, 10_580, 10_820].map((t) => t + SEND_LEAD_MS - 100) });
    now += SEND_LEAD_MS + 300;
    vi.advanceTimersByTime(SEND_LEAD_MS + 300);
    expect(tx().tx!.sent).toBe(1);
    // (more given within the over: the same line, after what's queued)
    cwsent.emit({ type: 'text', sent: { rx: 1, text: 'T', wpm: 20, atMs: now } });
    expect(tx().text).toBe('EE T');
    expect(tx().tx!.ends[3]).toBe(10_820 + SEND_LEAD_MS - 100 + 360);
    // text read while we send is of what was heard before: it goes on the line before ours
    c.take(text(0, 'K '));
    expect(c.get().lines.map((l) => l.text)).toEqual(['CQ DE M0ABC K ', 'EE T']);
    // stopped: what hadn't gone out is dropped
    now += 500;
    cwsent.emit({ type: 'stop', atMs: now });
    expect(tx()).toMatchObject({ text: 'EE ', tx: { sent: 3, stopped: true } });
    // read after: a line of its own
    now += BEHIND_MS + 1;
    c.take(text(0, 'R R '));
    expect(c.get().lines.map((l) => l.text)).toEqual(['CQ DE M0ABC K ', 'EE ', 'R R ']);
    c.stop();
    vi.useRealTimers();
  });

  it('charEnds: each character keyed as the server keys it, a prosign as one', () => {
    expect(cwsent.charEnds('E T', 20)).toEqual([240, 480, 840]);
    expect(cwsent.charEnds('<AR>', 20)).toEqual(Array(4).fill((1 + 1 + 3 + 1 + 1 + 1 + 3 + 1 + 1 + 3) * 60));
    expect(cwsent.charEnds('E', 40)).toEqual([120]);
  });

  it('a failing reader or worker says so', () => {
    const c = new CwInstance(1, spec, () => 0);
    c.take({ type: 'failed', key: 'x', gen: 0, message: 'no model' });
    expect(c.get()).toMatchObject({ status: 'error', error: 'no model' });
    c.stop();
    state = { state: 'loading' };
    const d = new CwInstance(2, spec, () => 0);
    expect(d.get().status).toBe('loading');
    state = { state: 'error', error: 'the model: HTTP 404' };
    for (const f of watchers) f();
    expect(d.get()).toMatchObject({ status: 'error', error: 'the model: HTTP 404' });
    d.stop();
    state = { state: 'ready' };
  });

  it('grow keeps a digit a character, and cuts long lines at a word', () => {
    expect(grow('AB', '99', 'CD', '3')).toEqual(['ABCD', '9939']);
    const [t, s] = grow('', '', `${'ABCDE '.repeat(800)}`, '');
    expect(t.length).toBeLessThanOrEqual(4000);
    expect(t.startsWith('ABCDE')).toBe(true);
    expect(s.length).toBe(t.length);
  });

  it('word kinds: calls, CQ / DE, reports, abbreviations', () => {
    expect(wordKind('M0ABC')).toBe('call');
    expect(wordKind('DL1ABC/P')).toBe('call');
    expect(wordKind('CQ')).toBe('key');
    expect(wordKind('5NN')).toBe('report');
    expect(wordKind('599')).toBe('report');
    expect(wordKind('TU')).toBe('abbr');
    expect(wordKind('HELLO')).toBe('word');
  });
});
