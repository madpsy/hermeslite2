// The decisions and the audio: the receiver project's own tests (whisperlocal.test.js).
import { describe, expect, it } from 'vitest';
import * as L from './local';
import { downmix, floatToInt16, Pcm16Batcher, planesLevelDb, STT_RATE } from './pcm';

describe('errors', () => {
  it('silence and interruptions are retried quietly; what nobody knows is fatal, as it was put', () => {
    for (const c of ['no-speech', 'aborted', 'audio-capture']) expect(L.describeError(c)).toMatchObject({ retryable: true, fatal: false });
    expect(L.describeError('weird', 'It crashed')).toEqual({ code: 'weird', message: 'It crashed', retryable: false, fatal: true });
    expect(L.describeError('start-failed', 'no disk')).toMatchObject({ fatal: true, message: 'Transcription couldn’t start: no disk' });
    expect(L.describeError('silent')).toMatchObject({ retryable: false, fatal: false });
  });
});

describe('restarting', () => {
  it('one that ran a while is restarted at once, and forgiven', () => {
    expect(L.restartPlan(3, 60000)).toEqual({ strikes: 0, delayMs: L.RESTART.baseMs, giveUp: false });
  });
  it('quick deaths back off and then give up', () => {
    let strikes = 0;
    const delays: number[] = [];
    let plan = L.restartPlan(strikes, 100);
    while (!plan.giveUp) {
      delays.push(plan.delayMs);
      strikes = plan.strikes;
      plan = L.restartPlan(strikes, 100);
    }
    expect(delays.length).toBe(L.RESTART.maxStrikes);
    for (let i = 1; i < delays.length; i++) expect(delays[i]).toBeGreaterThanOrEqual(delays[i - 1]!);
    expect(Math.max(...delays)).toBeLessThanOrEqual(L.RESTART.maxMs);
  });
  it('an error ending every session counts, however long each ran; a settled line forgives anything', () => {
    expect(L.restartPlan(5, 4000, { error: 'network' }).giveUp).toBe(true);
    expect(L.restartPlan(4, 100, { error: 'network', settled: true }).strikes).toBe(0);
    expect(L.restartPlan(4, 8000, { error: 'no-speech' }).strikes).toBe(0);
    expect(L.restartPlan(4, 500, { error: 'no-speech' }).strikes).toBe(5);
  });
});

describe('the watchdog', () => {
  function watch(ms: number, level: (i: number) => number, { heardAt = -1, armed = true, step = 100 } = {}) {
    let s = L.WATCHDOG_EMPTY;
    let first: number | null = null;
    for (let i = 0, now = 0; now <= ms; i++, now += step) {
      s = L.watchdogStep(s, { levelDb: level(i), now, heard: i === heardAt, armed });
      if (s.warn) first ??= now;
    }
    return { state: s, first };
  }
  const speech = (i: number) => (i % 3 === 0 ? -40 : -25);
  it('about 25 s of speech with no text warns', () => {
    expect(Math.abs(watch(40000, speech).first! - L.WATCHDOG.afterMs)).toBeLessThanOrEqual(500);
  });
  it('steady hiss, quiet audio and a disarmed one never do', () => {
    expect(watch(120000, (i) => -30 + (i % 2)).first).toBeNull();
    expect(watch(120000, (i) => (i % 3 === 0 ? -90 : -70)).first).toBeNull();
    expect(watch(60000, speech, { armed: false }).first).toBeNull();
  });
  it('a result starts the count again and takes the warning down', () => {
    expect(watch(60000, speech, { heardAt: 200 }).first).toBeGreaterThanOrEqual(20000 + L.WATCHDOG.afterMs - 500);
    const warned = watch(30000, speech).state;
    expect(warned.warn).toBe(true);
    expect(L.watchdogStep(warned, { levelDb: -25, now: 30100, heard: true, armed: true }).warn).toBe(false);
  });
  it('a long gap between readings is one step, not a minute of audio', () => {
    const { first } = watch(20 * 60000, speech, { step: 60000 });
    expect(first === null || first >= 25 * 60000).toBe(true);
  });
});

describe('languages and models', () => {
  it('the closest language: exact, the user’s region, any variety, English, the first', () => {
    const list = ['de-DE', 'en-US', 'en-GB', 'fr-FR'];
    expect(L.closestLanguage(list, 'fr-FR')).toBe('fr-FR');
    expect(L.closestLanguage(list, 'en', 'en-GB')).toBe('en-GB');
    expect(L.closestLanguage(list, 'en', 'de-DE')).toBe('en-US');
    expect(L.closestLanguage(list, 'ja', 'en-GB')).toBe('en-GB');
    expect(L.closestLanguage(['en', 'de'], '', 'en-GB')).toBe('en');
    expect(L.closestLanguage(['ja', 'ko'], 'en')).toBe('ja');
    expect(L.closestLanguage(['de-AT', 'de-CH', 'de-DE'], 'de')).toBe('de-DE');
    expect(L.closestLanguage([], 'en')).toBeNull();
  });
  it('are named, and a model says what it would cost', () => {
    expect(L.spokenName('de')).toBe('German');
    expect(L.spokenName('ba')).toBe('Bashkir');
    expect(L.spokenName('bo')).toBe('Tibetan');
    expect(L.modelLabel({ label: 'Base', size: 59707625, installed: true })).toBe('Base');
    expect(L.modelLabel({ label: 'Tiny', size: 32152673, installed: false })).toBe('Tiny — 32 MB, downloaded on first use');
    expect([0, 499, 1000, 2000].map((received) => L.downloadPercent({ received, total: 1000 }))).toEqual([0, 49, 100, 100]);
    expect(L.downloadPercent(null)).toBe(0);
  });
});

describe('the audio', () => {
  it('downmix averages the channels; 16-bit is clamped, asymmetric and NaN-proof; level is dBFS', () => {
    expect([...downmix([Float32Array.from([1, 0.5, -1]), Float32Array.from([0, 0.5, 1])], 3)]).toEqual([0.5, 0.5, 0]);
    expect([...floatToInt16(Float32Array.from([1, -1, 0, 2, -2, NaN, 0.5]))]).toEqual([32767, -32768, 0, 32767, -32768, 0, 16384]);
    expect(planesLevelDb([new Float32Array(480).fill(0.1)], 480)).toBeCloseTo(-20, 4);
    expect(planesLevelDb([new Float32Array(10)], 10)).toBe(-Infinity);
  });
  const sine = (rate: number, hz: number, n: number, from = 0) => Float32Array.from({ length: n }, (_, i) => 0.5 * Math.sin((2 * Math.PI * hz * (i + from)) / rate));
  it.each([12000, 16000, 24000, 44100, 48000])('%i Hz in: 100 ms pieces at 16 kHz, the right pitch and level', (rate) => {
    const out: Int16Array[] = [];
    const b = new Pcm16Batcher({ onChunk: (c) => out.push(c) });
    const packet = Math.round(rate * 0.02);
    for (let k = 0; k < 100; k++) {
      const s = sine(rate, 1000, packet, k * packet);
      b.push([s, s], packet, rate);
    }
    expect(out.every((c) => c.length === STT_RATE / 10)).toBe(true);
    expect(out.length === 19 || out.length === 20).toBe(true);
    expect(out[0]!.buffer).not.toBe(out[1]!.buffer);
    const tail = out.slice(4).flatMap((c) => [...c]);
    expect(Math.abs(Math.sqrt(tail.reduce((s, v) => s + v * v, 0) / tail.length) - (0.5 * 32767) / Math.SQRT2)).toBeLessThan(600);
    let ups = 0;
    for (let i = 1; i < tail.length; i++) if (tail[i - 1]! < 0 && tail[i]! >= 0) ups++;
    expect(Math.abs(ups / (tail.length / STT_RATE) - 1000)).toBeLessThan(10);
  });
  it('what’s above 8 kHz doesn’t fold down into the speech', () => {
    const out: Int16Array[] = [];
    const b = new Pcm16Batcher({ onChunk: (c) => out.push(c) });
    b.push([sine(48000, 11000, 48000)], 48000, 48000);
    const tail = out.slice(2).flatMap((c) => [...c]);
    expect(Math.max(...tail.map(Math.abs))).toBeLessThan(100);
  });
  it('a change of rate starts afresh', () => {
    const out: Int16Array[] = [];
    const b = new Pcm16Batcher({ onChunk: (c) => out.push(c) });
    b.push([sine(48000, 500, 2400)], 2400, 48000);
    expect([out.length, b.fill]).toEqual([0, 800]);
    b.push([sine(12000, 500, 1200)], 1200, 12000);
    expect([out.length, b.fill]).toEqual([1, 0]);
  });
});
