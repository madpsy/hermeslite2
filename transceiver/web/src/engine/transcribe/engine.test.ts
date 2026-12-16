// The recogniser's page side and its engine (the receiver project's whisperwasm.test.js and whisperengines.test.js), the models
// from our server, and a receiver's transcriber over them.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as rxtap from '../rxtap';
import { gains } from '../mixer';
import { allSegments, toText, visibleSegments } from './frames';
import { Engine, type EngineEvents } from './host';
import type { Trouble } from './local';
import { Models, type Model, type Status } from './models';
import * as settings from './settings';
import { txTap } from '../monitor';
import { SILENCE_S } from './txvoice';
import { Transcriber, RETUNE_SETTLE_MS, type Recogniser } from './transcriber';
import { MODULE_VERSION, MT_VERSION, sortLanguages, WasmStt, wasmSupported, type SttError, type SttStart, threadsFor, type WorkerLike } from './wasm';
import fetchScript from '../../../scripts/fetch-ft.mjs?raw';

const settle = async (n = 10) => {
  for (let i = 0; i < n; i++) await Promise.resolve();
};

describe('the module', () => {
  it('its version is the fetched .wasm’s', () => {
    expect(fetchScript).toContain(`'whisper-stt.wasm': '${MODULE_VERSION}`);
    expect(fetchScript).toContain(`'whisper-stt-mt.wasm': '${MT_VERSION}`);
  });
  it('has threads only where the page is isolated, and not all the cores', () => {
    const on = (hardwareConcurrency: number, crossOriginIsolated = true) => threadsFor({ crossOriginIsolated, navigator: { hardwareConcurrency } });
    expect([on(10), on(4), on(2), on(1), on(10, false)]).toEqual([4, 2, 1, 1, 1]);
  });
  it('needs workers and WebAssembly SIMD', () => {
    expect(wasmSupported({ Worker: class {}, WebAssembly })).toBe(true);
    expect(wasmSupported({ WebAssembly })).toBe(false);
    expect(wasmSupported({ Worker: class {}, WebAssembly: { validate: () => false } })).toBe(false);
  });
});

const model = (id: string, size = 8): Model => ({ id, label: id, size, installed: true, url: `/m/${id}` });

class FakeWorker implements WorkerLike {
  sent: { m: Record<string, unknown>; transfer: Transferable[] }[] = [];
  terminated = false;
  onmessage: ((e: MessageEvent) => void) | null = null;
  onerror: ((e: ErrorEvent) => void) | null = null;
  postMessage(m: unknown, transfer: Transferable[]): void {
    const msg = m as Record<string, unknown>;
    this.sent.push({ m: msg, transfer });
    if (msg.type === 'call') void Promise.resolve().then(() => this.say({ type: 'reply', id: msg.id, ok: true, value: msg.op === 'languages' ? ['en', 'de', 'jv', 'zh'] : {} }));
  }
  terminate(): void {
    this.terminated = true;
  }
  say(data: object): void {
    this.onmessage?.({ data } as MessageEvent);
  }
  line(epoch: unknown, line: object): void {
    this.say({ type: 'line', epoch, line: JSON.stringify(line) });
  }
  of(type: string): Record<string, unknown>[] {
    return this.sent.filter((s) => s.m.type === type).map((s) => s.m);
  }
  get loads() {
    return this.sent.filter((s) => s.m.op === 'load');
  }
}

function wasm() {
  const workers: FakeWorker[] = [];
  const gate: { open: Promise<void>; asked: string[]; use: string } = { open: Promise.resolve(), asked: [], use: 'base' };
  const stt = new WasmStt({
    worker: () => {
      const w = new FakeWorker();
      workers.push(w);
      return w;
    },
    base: 'http://x/whisper/',
    model: () => gate.use,
    models: {
      ensure: async (id) => {
        gate.asked.push(id);
        await gate.open;
        return { model: model(id), vad: model('vad') };
      },
      read: async (m) => new ArrayBuffer(m.size),
    },
  });
  return { stt, workers, gate };
}

describe('the recogniser', () => {
  it('is given the models once, then the session; lines from before a reset are dropped', async () => {
    const { stt, workers } = wasm();
    const got: unknown[] = [];
    await stt.start({ lang: 'en', onResult: (r) => got.push(r) });
    const w = workers[0]!;
    expect(w.of('init')[0]).toMatchObject({ builds: [{ moduleUrl: `http://x/whisper/whisper-stt.js?v=${MODULE_VERSION}`, wasmUrl: `http://x/whisper/whisper-stt.wasm?v=${MODULE_VERSION}`, threads: 1 }] });
    expect(w.loads.length).toBe(1);
    expect(w.loads[0]!.m.vad && w.loads[0]!.m.model).toBeTruthy();
    expect(w.loads[0]!.transfer.length).toBe(2); // (moved, not copied)
    const start = w.of('start')[0]!;
    expect(JSON.parse(start.json as string)).toEqual({ lang: 'en', session: 1 });
    stt.push(new Int16Array(1600));
    expect(w.of('audio')[0]!.epoch).toBe(start.epoch);
    w.line(start.epoch, { type: 'result', session: 1, text: 'heard', final: false });
    stt.reset();
    w.line(start.epoch, { type: 'result', session: 1, text: 'before the retune', final: true });
    w.line(w.of('reset')[0]!.epoch, { type: 'result', session: 1, text: 'after', final: true });
    expect(got).toEqual([{ text: 'heard', final: false }, { text: 'after', final: true }]);
    stt.stop();
    await stt.start({ lang: 'en' });
    expect(w.loads.length).toBe(1);
    expect(JSON.parse(w.of('start')[1]!.json as string).session).toBe(2);
  });
  it('another model is loaded at the next start, the voice-activity one not again', async () => {
    const { stt, workers, gate } = wasm();
    await stt.start({ lang: 'en' });
    stt.stop();
    gate.use = 'tiny';
    await stt.start({ lang: 'en' });
    expect(gate.asked).toEqual(['base', 'tiny']);
    expect(workers[0]!.loads[1]!.m.vad).toBeUndefined();
  });
  it('a module that won’t load ends the session with the reason; the next start tries a new worker', async () => {
    const { stt, workers } = wasm();
    const seen: unknown[] = [];
    await stt.start({ lang: 'en', onError: (e) => seen.push([e.code, e.fatal]), onEnd: () => seen.push('end') });
    workers[0]!.say({ type: 'failed', message: 'HTTP 404' });
    expect(seen).toEqual([['start-failed', true], 'end']);
    expect(workers[0]!.terminated).toBe(true);
    await stt.start({ lang: 'en' });
    expect(workers.length).toBe(2);
  });
  it('a start overtaken while its model was on its way is dropped, and the model fetched once', async () => {
    const { stt, workers, gate } = wasm();
    let open!: () => void;
    gate.open = new Promise((r) => (open = r));
    const first = stt.start({ lang: 'en' }).catch((e: Error) => e.message);
    stt.stop();
    const got: string[] = [];
    const second = stt.start({ lang: 'de', onResult: (r) => got.push(r.text) });
    open();
    expect(await first).toBe('stopped');
    await second;
    const w = workers[0]!;
    expect([gate.asked.length, w.loads.length, w.of('start').length]).toEqual([1, 1, 1]);
    w.line(w.of('start')[0]!.epoch, { type: 'result', session: 1, text: 'guten tag', final: true });
    expect(got).toEqual(['guten tag']);
  });
  it('closed, its worker is gone and no other is made', async () => {
    const { stt, workers } = wasm();
    await stt.start({ lang: 'en' });
    stt.close();
    expect(workers[0]!.terminated).toBe(true);
    await expect(stt.languages()).rejects.toThrow();
    expect(workers.length).toBe(1);
  });
  it('languages are sorted by their English names', async () => {
    expect(await wasm().stt.languages()).toEqual(['zh', 'en', 'de', 'jv']);
    expect(sortLanguages(['en', 'en', 'x!', 4])).toEqual(['en']);
  });
});

// A clock the test drives.
function clock() {
  let now = 0;
  let q: { fn: () => void; at: number }[] = [];
  return {
    now: () => now,
    setTimer: (fn: () => void, ms: number) => {
      const t = { fn, at: now + ms };
      q.push(t);
      return t;
    },
    clearTimer: (t: never) => void (q = q.filter((x) => x !== t)),
    async advance(ms: number) {
      const end = now + ms;
      for (;;) {
        q.sort((a, b) => a.at - b.at);
        const n = q[0];
        if (!n || n.at > end) break;
        q.shift();
        now = n.at;
        n.fn();
        await settle();
      }
      now = end;
    },
  };
}

class FakeStt implements Recogniser {
  starts: SttStart[] = [];
  pushed: Int16Array[] = [];
  resets = 0;
  stops = 0;
  closed = false;
  reject: Error | null = null;
  langs: () => Promise<string[]> = async () => ['en', 'de', 'fr'];
  start(o: SttStart): Promise<void> {
    this.starts.push(o);
    return this.reject ? Promise.reject(this.reject) : Promise.resolve();
  }
  push(pcm: Int16Array): void {
    this.pushed.push(pcm);
  }
  reset(): void {
    this.resets++;
  }
  stop(): void {
    this.stops++;
  }
  close(): void {
    this.closed = true;
  }
  languages(): Promise<string[]> {
    return this.langs();
  }
  get last(): Required<SttStart> {
    return this.starts.at(-1) as Required<SttStart>;
  }
}

function engine(stt = new FakeStt()) {
  const taps = new Set<(p: Float32Array[], n: number, r: number) => void>();
  const c = clock();
  const e = new Engine({ stt, onAudio: (fn) => (taps.add(fn), () => void taps.delete(fn)), ...c });
  const s = { results: [] as unknown[], errors: [] as Trouble[], ends: 0 };
  const cb: EngineEvents = { onResult: (r) => s.results.push(r), onError: (x) => s.errors.push(x), onEnd: () => s.ends++ };
  return { stt, c, e, s, cb, taps, play: (p: Float32Array[], n: number, r: number) => taps.forEach((f) => f(p, n, r)) };
}

describe('the engine', () => {
  it('feeds 100 ms pieces once it has started, and not before', async () => {
    const h = engine();
    let ready!: () => void;
    h.stt.start = (o) => (h.stt.starts.push(o), new Promise((r) => (ready = r)));
    const p = h.e.start('de', h.cb);
    h.play([new Float32Array(1600)], 1600, 16000);
    expect(h.stt.pushed.length).toBe(0);
    ready();
    await p;
    h.play([new Float32Array(1600)], 1600, 16000);
    expect([h.stt.pushed.length, h.stt.pushed[0]!.length, h.stt.starts[0]!.lang]).toEqual([1, 1600, 'de']);
    h.e.reset();
    h.e.stop();
    h.e.stop();
    expect([h.stt.resets, h.stt.stops, h.taps.size, h.s.ends]).toEqual([1, 1, 0, 1]);
  });
  it('a start refused is "couldn’t start", with the reason', async () => {
    const h = engine();
    h.stt.reject = new Error('no model');
    await h.e.start('en', h.cb);
    expect(h.s.errors[0]!.message).toBe('Transcription couldn’t start: no model');
    expect([h.s.ends, h.taps.size]).toEqual([1, 0]);
  });
  it('errors: fatal stops, retryable is kept quiet, the rest is said', async () => {
    const h = engine();
    await h.e.start('en', h.cb);
    const on = h.stt.last.onError as (e: SttError) => void;
    on({ code: 'no-speech', retryable: true });
    expect(h.s.errors.length).toBe(0);
    on({ code: 'falling-behind', message: 'Falling behind', fatal: false });
    expect(h.s.errors[0]).toMatchObject({ message: 'Falling behind', fatal: false });
    expect(h.s.ends).toBe(0);
    on({ code: 'broken', message: 'It broke', fatal: true });
    expect([h.s.errors[1]!.message, h.s.ends]).toEqual(['It broke', 1]);
    h.stt.last.onResult({ text: 'late', final: true });
    expect(h.s.results).toEqual([]);
  });
  it('an unasked end is restarted; ending on every start gives up; a settled line forgives', async () => {
    const h = engine();
    await h.e.start('en', h.cb);
    await h.c.advance(60000);
    const old = h.stt.last;
    old.onEnd();
    await h.c.advance(1000);
    old.onEnd();
    await h.c.advance(1000);
    expect(h.stt.starts.length).toBe(2);
    for (let i = 0; i < 20; i++) {
      h.stt.last.onResult({ text: 'over', final: true });
      h.stt.last.onEnd();
      await h.c.advance(1000);
    }
    expect(h.s.ends).toBe(0);
    for (let i = 0; i < 50 && !h.s.ends; i++) {
      h.stt.last.onEnd();
      await h.c.advance(8000);
      if (h.stt.starts.length > 100) break;
      await h.c.advance(0);
      h.stt.last.onError({ code: 'network', retryable: true });
    }
    expect([h.s.ends, h.s.errors[0]!.code]).toEqual([1, 'keeps-stopping']);
  });
});

describe('the models', () => {
  const st = (p: Partial<Status>): Status => ({ models: [{ ...model('base'), installed: false }], vad: { ...model('vad'), installed: false }, job: null, error: null, dir: '/x', ...p });
  const here = st({ models: [model('base')], vad: model('vad') });
  function server(answers: (Status | { status: number; error: string })[]) {
    const asked: string[] = [];
    const m = new Models(
      async (url, init) => {
        asked.push(`${init?.method ?? 'GET'} ${url}`);
        const a = answers.length > 1 ? answers.shift()! : answers[0]!;
        return 'status' in a ? new Response(JSON.stringify({ error: a.error }), { status: a.status }) : new Response(JSON.stringify(a));
      },
      async () => {},
    );
    return { m, asked };
  }
  it('here already: nothing is downloaded', async () => {
    const { m, asked } = server([here]);
    expect((await m.ensure('base')).model.id).toBe('base');
    expect(asked).toEqual(['GET /api/whisper']);
  });
  it('not here: the server is asked to download it, and its progress followed until it is', async () => {
    const job = (received: number) => ({ id: 'base', received, total: 100 });
    const { m, asked } = server([st({}), st({ job: job(0) }), st({ job: job(50) }), here]);
    const seen: (number | undefined)[] = [];
    m.subscribe(() => seen.push(m.get().job?.received));
    await m.ensure('base');
    expect(asked).toEqual(['GET /api/whisper', 'POST /api/whisper/download', 'GET /api/whisper', 'GET /api/whisper']);
    expect(seen).toEqual([undefined, 0, 50, undefined]);
  });
  it('a download that fails, is refused or is cancelled says so', async () => {
    const job = { id: 'base', received: 1, total: 100 };
    await expect(server([st({}), st({ job }), st({ error: 'HTTP 404' })]).m.ensure('base')).rejects.toThrow('HTTP 404');
    await expect(server([st({}), { status: 409, error: 'another is downloading' }]).m.ensure('base')).rejects.toThrow('another is downloading');
    await expect(server([st({}), st({ job }), st({})]).m.ensure('base')).rejects.toThrow('cancelled');
  });
  it('a model read short is refused', async () => {
    const m = new Models(async () => new Response(new Uint8Array(5)));
    await expect(m.read(model('base', 8))).rejects.toThrow('cut short (5 of 8');
    const told: number[] = [];
    expect((await new Models(async () => new Response(new Uint8Array(8))).read(model('base', 8), (n) => told.push(n))).byteLength).toBe(8);
    expect(told.at(-1)).toBe(8);
  });
});

describe('a receiver’s transcription', () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => {
    vi.useRealTimers();
    settings.set({ speak: false });
    vi.unstubAllGlobals();
  });
  const speech = (i: number) => new Float32Array(1920).fill(i % 3 === 0 ? 0.01 : 0.06);
  async function make(rx = 5) {
    const stt = new FakeStt();
    const txStt = new FakeStt();
    const made: FakeStt[] = [];
    const env = { hz: 7.1e6, mode: 'LSB', keyed: false, ended: [] as string[], ducks: [] as boolean[] };
    const t = new Transcriber(rx, { dialHz: () => env.hz, mode: () => env.mode, ended: (m) => env.ended.push(m), duck: (d) => env.ducks.push(d), keyed: () => env.keyed }, () => (made.push(stt), made.length === 1 ? stt : txStt));
    t.setLang('en');
    await settle();
    return { t, stt, txStt, env, rx };
  }
  it('hears the receiver whatever its level, muted or ducked, stereo mixed to one', async () => {
    const { t, stt, rx } = await make();
    expect(rxtap.wanted(rx)).toBe(false);
    t.start();
    await settle();
    // (the mix silences it; its audio still comes, and is decoded for it: rxtap.wanted)
    expect(gains({ [rx]: { level: 0, pan: 0, mute: true, solo: false } }, [rx], 0).get(rx)!.gain).toBe(0);
    expect(rxtap.wanted(rx)).toBe(true);
    const st = new Float32Array(9600);
    for (let i = 0; i < st.length; i += 2) st[i] = 0.5;
    rxtap.emit(rx, st, 2, false);
    rxtap.emit(rx, st, 2, false);
    expect(stt.pushed.length).toBeGreaterThan(0);
    expect(stt.pushed[0]![1500]).toBeGreaterThan(8000); // (0.25: the two averaged)
    t.close();
    expect([rxtap.wanted(rx), stt.closed]).toEqual([false, true]);
  });
  it('waits for the languages, then starts once, in the one asked for', async () => {
    const stt = new FakeStt();
    let say!: (l: string[]) => void;
    stt.langs = () => new Promise((r) => (say = r));
    const t = new Transcriber(5, { dialHz: () => 0, mode: () => 'USB', ended: () => {}, duck: () => {}, keyed: () => false }, () => stt);
    t.setLang('de');
    t.start();
    await settle();
    expect([stt.starts.length, t.get().status]).toEqual([0, 'starting']);
    say(['en', 'de']);
    await settle();
    expect(stt.starts.map((s) => s.lang)).toEqual(['de']);
    expect(t.get().status).toBe('running');
    t.setLang('en');
    await settle();
    expect(stt.starts.map((s) => s.lang)).toEqual(['de', 'en']);
    t.close();
  });
  it('writes the lines; Stop keeps them, settling the one being said', async () => {
    const { t, stt } = await make();
    t.start();
    await settle();
    stt.last.onResult({ text: 'cq cq', final: false });
    expect(t.get().transcript.live?.text).toBe('cq cq');
    stt.last.onResult({ text: 'cq cq from g4abc', final: true });
    stt.last.onResult({ text: 'standing', final: false });
    t.stop();
    expect(t.get().transcript.done.map((l) => l.text)).toEqual(['cq cq from g4abc.', 'standing']);
    expect([t.get().transcript.live, t.get().on, t.get().status]).toEqual([null, false, 'idle']);
    t.close();
  });
  it('a retune starts afresh once the dial has settled, and the recogniser drops what it was hearing', async () => {
    const { t, stt } = await make();
    t.start();
    await settle();
    stt.last.onResult({ text: 'the old station', final: true });
    t.tuned(7.1e6);
    vi.advanceTimersByTime(5000);
    expect(t.any()).toBe(true);
    for (let i = 1; i <= 5; i++) {
      t.tuned(7.1e6 + i * 100);
      vi.advanceTimersByTime(RETUNE_SETTLE_MS - 1);
    }
    expect([t.any(), stt.resets]).toEqual([true, 0]);
    vi.advanceTimersByTime(1);
    expect([t.any(), stt.resets]).toEqual([false, 1]);
    t.close();
  });
  it('a fatal error ends it, with the reason, and Start tries again', async () => {
    const { t, stt, env } = await make();
    t.start();
    await settle();
    stt.last.onError({ code: 'broken', message: 'It broke', fatal: true });
    expect([t.get().on, t.get().failure, env.ended]).toEqual([false, 'It broke', ['It broke']]);
    t.start();
    await settle();
    expect([t.get().on, t.get().failure, stt.starts.length]).toEqual([true, null, 2]);
    t.close();
  });
  it('no recogniser here: said, not waited for', () => {
    const ended: string[] = [];
    const t = new Transcriber(5, { dialHz: () => 0, mode: () => 'USB', ended: (m) => ended.push(m), duck: () => {}, keyed: () => false }, null);
    t.start();
    expect(ended[0]).toContain('WebAssembly');
    expect(t.get().on).toBe(false);
  });
  it('speech for a while with no text is warned of, not in a mode that carries none', async () => {
    for (const mode of ['LSB', 'CWU']) {
      const { t, env, rx } = await make();
      env.mode = mode;
      t.start();
      await settle();
      for (let i = 0; i < 300; i++) {
        vi.advanceTimersByTime(100);
        rxtap.emit(rx, speech(i), 1, false);
      }
      expect(t.get().silent, mode).toBe(mode === 'LSB');
      t.close();
    }
  });
  it('ducked receivers are silent in the mix, and only they', () => {
    const g = gains({}, [1, 2], 1, undefined, new Set([2]));
    expect([g.get(1)!.gain, g.get(2)!.gain]).toEqual([1, 0]);
  });

  // (the transmit chain's audio, 48 kHz, 20 ms)
  const say = (v = 0.3) => txTap.push(new Float32Array(960).fill(v));
  const total = (s: FakeStt) => s.pushed.reduce((n, p) => n + p.length, 0);
  it('transmissions: only when asked for, by a recogniser of their own, only while on the air in a voice mode', async () => {
    const { t, stt, txStt, env } = await make();
    t.start();
    await settle();
    expect(txTap.wanted()).toBe(false);
    t.setTx(true);
    await settle();
    expect([txTap.wanted(), t.get().tx, txStt.starts.length]).toEqual([true, true, 1]);
    for (let i = 0; i < 50; i++) (vi.advanceTimersByTime(20), say()); // (rehearsing)
    expect(txStt.pushed.length).toBe(0);
    env.keyed = true;
    for (let i = 0; i < 50; i++) (vi.advanceTimersByTime(20), say());
    // (a second, and the moment before the page knew of the key; then the pause that ends the over)
    expect(total(txStt) / 16000).toBeGreaterThanOrEqual(1.2);
    expect(total(txStt) / 16000).toBeLessThan(1.5);
    env.keyed = false;
    vi.advanceTimersByTime(1000);
    expect(total(txStt) / 16000).toBeGreaterThan(1.2 + SILENCE_S);
    expect(txStt.pushed.at(-1)!.every((v) => v === 0)).toBe(true);
    expect(stt.pushed.length).toBe(0);
    const had = txStt.pushed.length;
    env.mode = 'CWU';
    env.keyed = true;
    for (let i = 0; i < 50; i++) (vi.advanceTimersByTime(20), say());
    expect(txStt.pushed.length).toBe(had);
    t.setTx(false);
    expect([txTap.wanted(), txStt.closed, t.get().tx, t.get().on]).toEqual([false, true, false, true]);
    t.close();
  });
  it('each side’s line is its own, in the order they were said, and marked in the text', async () => {
    const { t, stt, txStt } = await make();
    t.setTx(true);
    t.start();
    await settle();
    vi.setSystemTime(Date.now() + 1000);
    stt.last.onResult({ text: 'g4abc', final: false });
    vi.setSystemTime(Date.now() + 1000);
    txStt.last.onResult({ text: 'm9psy', final: false });
    expect(visibleSegments(t.get().transcript, 'live', 0).map((l) => [l.text, !!l.tx])).toEqual([['g4abc', false], ['m9psy', true]]);
    txStt.last.onResult({ text: 'm9psy five nine', final: true });
    stt.last.onResult({ text: 'g4abc', final: true }); // (settled last, said first)
    stt.last.onResult({ text: 'thanks', final: false });
    expect(toText(allSegments(t.get().transcript), false)).toBe('RX: g4abc.\nTX: m9psy five nine.\nRX: thanks');
    txStt.last.onResult({ text: 'seventy three', final: false });
    t.stop();
    expect(t.get().transcript.done.map((l) => [l.text, !!l.tx])).toEqual([['g4abc.', false], ['m9psy five nine.', true], ['thanks', false], ['seventy three', true]]);
    expect(new Set(t.get().transcript.done.map((l) => l.id)).size).toBe(4);
    t.close();
  });
  it('the transmissions’ recogniser failing is said, and the receiver’s goes on', async () => {
    const { t, txStt } = await make();
    t.setTx(true);
    t.start();
    await settle();
    txStt.last.onError({ code: 'broken', message: 'It broke', fatal: true });
    expect([t.get().on, t.get().tx, t.get().txFailure]).toEqual([true, false, 'It broke']);
    t.close();
  });
  it('is kept on the server: again in place as it goes on, anew once cleared or deleted there', async () => {
    const asked: [string, string, { lines: object[] }][] = [];
    let gone = false;
    let id = 6;
    vi.stubGlobal('fetch', async (url: string, i: RequestInit) => {
      asked.push([i.method!, url, JSON.parse(i.body as string) as { lines: object[] }]);
      if (i.method === 'PUT' && gone) return new Response('{"error":"no such transcript"}', { status: 404 });
      return new Response(JSON.stringify({ id: i.method === 'PUT' ? id : ++id }));
    });
    const about = { call: 'M9PSY', radio: 'HL2', freq_hz: 7100000.4, mode: 'LSB' };
    const { t, stt } = await make();
    t.start();
    await settle();
    stt.last.onResult({ text: 'one', final: true });
    await t.save(about);
    expect(t.get().saved).toEqual({ id: 7, lines: 1 });
    stt.last.onResult({ text: 'two', final: true });
    await t.save(about);
    expect(asked.map((a) => a.slice(0, 2))).toEqual([['POST', '/api/transcripts'], ['PUT', '/api/transcripts/7']]);
    expect(asked[1]![2]).toMatchObject({ call: 'M9PSY', freq_hz: 7100000, lang: 'en', lines: [{ text: 'one.' }, { text: 'two.' }] });
    gone = true;
    await t.save(about);
    expect(t.get().saved!.id).toBe(8);
    t.clear();
    expect(t.get().saved).toBeNull();
    t.close();
  });
});
