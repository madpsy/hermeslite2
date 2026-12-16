// The transcript, its segments and reading it aloud: the receiver project's own tests (whisper.test.js, whisperlocal.test.js).
import { describe, expect, it } from 'vitest';
import { allSegments, applySegments, EMPTY, formatSince, MAX_SEGMENTS, saveFilename, toText, visibleSegments, type Segment } from './frames';
import { finishSentence, flushLocal, foldResult, LOCAL_EMPTY, type Result } from './segments';
import { autoVoice, bufferSpeech, extractSentences, FLUSH_AT, preferredVoice, removeOverlap, voiceForLanguage, voiceGroups } from './speech';

const BASE = 1_000_000;
const seg = (text: string, start: number, completed: boolean): Segment => ({ text, start, end: start + 2, completed });
const texts = (l: { text: string }[]) => l.map((s) => s.text);

/** Results through foldResult and applySegments, as a transcriber does. */
function run(results: [Result, number][], lang = 'en') {
  let local = LOCAL_EMPTY;
  let transcript = EMPTY;
  const settled: string[] = [];
  for (const [r, at] of results) {
    const f = foldResult(local, r, at, { lang });
    local = f.state;
    const a = applySegments(transcript, f.segments, BASE, 0);
    transcript = a.state;
    settled.push(...texts(a.settled));
  }
  return { local, transcript, settled };
}

describe('the transcript', () => {
  it('the live line becomes the settled one, not a second copy of it', () => {
    let s = applySegments(EMPTY, [seg('good evening', 4, false)], BASE).state;
    s = applySegments(s, [seg('good evening all', 4, true)], BASE).state;
    expect(s.live).toBeNull();
    expect(texts(allSegments(s))).toEqual(['good evening all']);
  });
  it('a batch of settled plus provisional keeps both', () => {
    const { state, settled } = applySegments(EMPTY, [seg('this is g4abc', 4, true), seg('calling', 7, false)], BASE);
    expect(texts(state.done)).toEqual(['this is g4abc']);
    expect(state.live?.text).toBe('calling');
    expect(texts(settled)).toEqual(['this is g4abc']);
  });
  it('an empty segment is not a line, and an empty batch changes nothing', () => {
    const { state } = applySegments(EMPTY, [seg('   ', 4, true), seg('', 6, false)], BASE);
    expect([state.done.length, state.live]).toEqual([0, null]);
    expect(applySegments(EMPTY, [], BASE).state).toBe(EMPTY);
  });
  it('a line is stamped with when it was spoken, not when it arrived', () => {
    expect(applySegments(EMPTY, [seg('hello', 12.5, true)], BASE).state.done[0]!.at).toBe(BASE + 12500);
  });
  it('ids are unique, and the transcript is capped, the oldest going', () => {
    let s = EMPTY;
    for (let i = 0; i < MAX_SEGMENTS + 200; i += 100) s = applySegments(s, Array.from({ length: 100 }, (_, j) => seg(`line ${i + j}`, i + j, true)), BASE).state;
    s = applySegments(s, [seg('running', 1, false)], BASE).state;
    expect(s.done.length).toBe(MAX_SEGMENTS);
    expect(s.done.at(-1)!.text).toBe(`line ${MAX_SEGMENTS + 199}`);
    const ids = allSegments(s).map((x) => x.id);
    expect(new Set(ids).size).toBe(ids.length);
  });
  const transcript = (n: number, live: boolean) => applySegments(applySegments(EMPTY, Array.from({ length: n }, (_, i) => seg(`line ${i}`, i, true)), BASE).state, live ? [seg('running', n, false)] : [], BASE).state;
  it('the limit trims the oldest settled lines, never the live one; 0 is all', () => {
    const s = transcript(30, true);
    const rows = visibleSegments(s, 'all', 10);
    expect([rows.length, rows[0]!.text, rows.at(-1)!.text]).toEqual([11, 'line 20', 'running']);
    expect(visibleSegments(s, 'done', 0).length).toBe(30);
    expect(texts(visibleSegments(s, 'live', 10))).toEqual(['running']);
    expect(visibleSegments(transcript(3, false), 'live', 10)).toEqual([]);
  });
  it('exports a line each, with the times if they’re shown', () => {
    const s = transcript(2, true);
    expect(toText(allSegments(s), false)).toBe('line 0\nline 1\nrunning');
    expect(toText(allSegments(s), true).split('\n')[0]).toMatch(/^\[\d\d:\d\d:\d\d\] line 0$/);
  });
  it('a file’s name says who, where, in what mode and when', () => {
    const f = { frequency: 7078500, mode: 'USB', from: Date.UTC(2026, 7, 4, 10, 15, 30), to: Date.UTC(2026, 7, 4, 10, 47, 5) };
    expect(saveFilename({ callsign: 'M9PSY', ...f })).toBe('M9PSY_7.079MHz_USB_2026-08-04T10-15-30_to_2026-08-04T10-47-05.txt');
    expect(saveFilename({ callsign: 'M9PSY/P', ...f })).toMatch(/^M9PSY-P_/);
    expect(saveFilename({ callsign: '', frequency: 0, mode: '', from: NaN, to: NaN })).toMatch(/^UNKNOWN_0\.000MHz_USB_.*\.txt$/);
  });
  it('last heard: seconds, then minutes', () => {
    expect([0, 45000, 65000, 3600000, -5000].map(formatSince)).toEqual(['0s', '45s', '1m05s', '60m00s', '0s']);
  });
});

describe('results to segments', () => {
  it('interims rewrite one live line; the final settles it', () => {
    const a = run([[{ text: 'hello', final: false }, 1], [{ text: 'hello world', final: false }, 2]]);
    expect([a.transcript.done.length, a.transcript.live?.text, a.settled.length]).toEqual([0, 'hello world', 0]);
    const b = run([[{ text: 'hello', final: false }, 1], [{ text: 'hello world', final: true }, 2.5]]);
    expect([texts(b.transcript.done), b.transcript.live, b.settled]).toEqual([['hello world.'], null, ['hello world.']]);
  });
  it('an utterance is timed from its first interim to its final', () => {
    let f = foldResult(LOCAL_EMPTY, { text: 'one', final: false }, 3);
    f = foldResult(f.state, { text: 'one two', final: false }, 4.5);
    expect(f.segments[0]!.start).toBe(3);
    f = foldResult(f.state, { text: 'one two three', final: true }, 6);
    expect(f).toEqual({ state: LOCAL_EMPTY, segments: [{ text: 'one two three.', start: 3, end: 6, completed: true }] });
  });
  it('an empty interim leaves the live line; an empty final settles it', () => {
    const a = run([[{ text: 'still talking', final: false }, 1], [{ text: '  ', final: false }, 1.2]]);
    expect(a.transcript.live?.text).toBe('still talking');
    const b = run([[{ text: 'this is the news', final: false }, 1], [{ text: '', final: true }, 2]]);
    expect([b.settled, b.transcript.live]).toEqual([['this is the news.'], null]);
    expect(foldResult(LOCAL_EMPTY, { text: '', final: true }, 1).segments).toEqual([]);
  });
  it('flushLocal settles what was never finished', () => {
    const f = foldResult(LOCAL_EMPTY, { text: 'cut off mid', final: false }, 1);
    expect(flushLocal(f.state, 4, { lang: 'en' })).toEqual({ state: LOCAL_EMPTY, segments: [{ text: 'cut off mid.', start: 1, end: 4, completed: true }] });
    expect(flushLocal(LOCAL_EMPTY, 4).segments).toEqual([]);
  });
  it('a final gets a sentence’s end, in its own script', () => {
    const cases: [string, string, string][] = [
      ['good evening', 'en', 'good evening.'], ['good evening.', 'en', 'good evening.'], ['are you there?', 'en', 'are you there?'],
      ['你好', 'zh', '你好。'], ['नमस्ते', 'hi', 'नमस्ते।'], ['สวัสดี', 'th', 'สวัสดี'], ['', 'en', ''], ['he said "stop."', 'en', 'he said "stop."'],
    ]; // prettier-ignore
    for (const [a, lang, b] of cases) expect(finishSentence(a, lang)).toBe(b);
  });
});

describe('reading aloud', () => {
  it('words repeated at a boundary are said once: up to three, whatever their case', () => {
    expect(removeOverlap('the station has been', 'has been detained')).toBe('detained');
    expect(removeOverlap('one two three', 'one two three four')).toBe('four');
    expect(removeOverlap('This Is', 'this is g4abc')).toBe('g4abc');
    expect(removeOverlap('one two three four', 'one two three four five')).toBe('one two three four five');
    expect(removeOverlap('good evening', 'this is g4abc')).toBe('this is g4abc');
    expect(removeOverlap('', 'first line')).toBe('first line');
  });
  it('only whole sentences, their ends with them, in any script', () => {
    expect(extractSentences('This is a test. And another one! A third')).toEqual({ sentences: ['This is a test.', 'And another one!'], remainder: 'A third' });
    expect(extractSentences('这是一个测试。').sentences).toEqual(['这是一个测试。']);
    expect(extractSentences('One. Two.')).toEqual(extractSentences('One. Two.'));
  });
  it('a part sentence waits for its end, but not for ever', () => {
    let b = bufferSpeech('', 'This is g4abc');
    expect(b).toEqual({ buffer: 'This is g4abc', sentences: [] });
    b = bufferSpeech(b.buffer, 'g4abc calling cq.');
    expect(b).toEqual({ buffer: '', sentences: ['This is g4abc calling cq.'] });
    expect(bufferSpeech('', 'Done. Starting')).toEqual({ buffer: 'Starting', sentences: ['Done.'] });
    expect(bufferSpeech('good evening', 'good evening')).toEqual({ buffer: 'good evening', sentences: [] });
    b = { buffer: '', sentences: [] };
    for (let i = 0; i < 40 && !b.sentences.length; i++) b = bufferSpeech(b.buffer, `word${i} and more text here`);
    expect(b.sentences[0]!.length).toBeGreaterThanOrEqual(FLUSH_AT);
  });
  it('voices: the best English one, the language’s own, none rather than a wrong one', () => {
    const v = (name: string, lang: string) => ({ name, lang });
    const list = [v('Microsoft David - English (United States)', 'en-US'), v('Microsoft Sonia Online (Natural)', 'en-GB'), v('Google UK English Female', 'en-GB'), v('Anna', 'de-DE')];
    expect(preferredVoice(list)?.name).toBe('Google UK English Female');
    expect(preferredVoice(list.slice(0, 2))?.name).toContain('Sonia');
    expect(voiceForLanguage(list, 'de')?.name).toBe('Anna');
    expect(voiceForLanguage(list, 'fr')).toBeNull();
    expect(autoVoice([v('Samantha', 'en-US')], 'en')?.name).toBe('Samantha');
    expect(voiceGroups(list).map((g) => [g.label, g.options.length])).toEqual([['English', 3], ['Other languages', 1]]);
  });
});
