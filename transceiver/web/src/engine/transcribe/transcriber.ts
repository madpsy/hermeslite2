// One receiver's transcription: the recogniser (wasm.ts) driven by its engine (host.ts) over the receiver's audio
// (rxtap.ts: played or not, muted or not), and the transcript it builds. The logic is the receiver project's speech-to-text panel's
// (its WhisperExtension.jsx), here in the main window, so it goes on with its own window closed; the window
// (ui/TranscribeWindow.tsx) reads it.
//
// Ours besides: the operator's transmissions on it (txvoice.ts), written down by a recogniser of their own beside the
// receiver's, so the two sides' words are never taken for each other's.

import * as rxtap from '../rxtap';
import { allSegments, applySegments, EMPTY, settleLive, type Line, type Segment, type Transcript } from './frames';
import { Engine, type OnAudio } from './host';
import { closestLanguage, describeError, VOICE_MODES, WATCHDOG_EMPTY, WATCHDOG_SAMPLE_MS, watchdogStep, type Trouble } from './local';
import { models } from './models';
import { planesLevelDb } from './pcm';
import { foldResult, LOCAL_EMPTY, type Utterance } from './segments';
import * as saved from './saved';
import * as settings from './settings';
import { Speaker } from './speaker';
import { txVoice } from './txvoice';
import { WasmStt, wasmSupported, type Stt, type WorkerLike } from './wasm';

/** How long after the dial stops moving the transcript starts afresh: spinning through a band is one reset. */
export const RETUNE_SETTLE_MS = 1200;

export interface SttState {
  on: boolean;
  status: 'idle' | 'starting' | 'running';
  transcript: Transcript;
  /** What can be recognised, or null until the recogniser has said. */
  languages: string[] | null;
  /** The language recognised (the one asked for, or the nearest to it). */
  lang: string;
  /** Why it stopped. */
  failure: string | null;
  /** A complaint from a recogniser still running. */
  note: string | null;
  /** The watchdog: speech-like audio for a while, and no text. */
  silent: boolean;
  /** The model on its way from the server. */
  loading: { received: number; total: number } | null;
  /** When anything was last heard, and when this run began, ms. */
  lastAt: number | null;
  startedAt: number | null;
  speaking: boolean;
  /** The operator's transmissions are being written down too; why they aren't, when they should be. */
  tx: boolean;
  txFailure: string | null;
  /** What it's kept as on the server, and how many lines that has (null: not kept). */
  saved: { id: number; lines: number } | null;
}

export const IDLE: SttState = { on: false, status: 'idle', transcript: EMPTY, languages: null, lang: '', failure: null, note: null, silent: false, loading: null, lastAt: null, startedAt: null, speaking: false, tx: false, txFailure: null, saved: null };

/** A recogniser: what Engine drives, its languages, and its end. */
export type Recogniser = Stt & { languages(): Promise<string[]>; close(): void };

export interface TranscriberEnv {
  dialHz(): number;
  /** The receiver's mode, as its button names it: "USB". */
  mode(): string;
  /** It ended by itself, for good (the failure is in the state). */
  ended(message: string): void;
  /** The receiver's audio silenced while a line is read out, or given back. */
  duck(on: boolean): void;
  /** The station is transmitting, as this receiver's mode has it. */
  keyed(): boolean;
}

/** The receiver's audio a channel at a time, as the engine takes it. */
export function planesOf(rx: number): OnAudio {
  let bufs: Float32Array[] = [];
  return (fn) =>
    rxtap.listen(rx, (data, channels, rate) => {
      const n = Math.floor(data.length / channels);
      if (channels === 1) return fn([data], n, rate);
      if (bufs.length !== channels || bufs[0]!.length < n) bufs = Array.from({ length: channels }, () => new Float32Array(n));
      for (let c = 0; c < channels; c++) for (let i = 0, j = c; i < n; i++, j += channels) bufs[c]![i] = data[j]!;
      fn(bufs, n, rate);
    });
}

const locale = () => (typeof navigator === 'undefined' ? '' : navigator.language);

function recogniser(onLoading: (p: SttState['loading']) => void): Recogniser {
  return new WasmStt({
    worker: () => new Worker(new URL('./worker.ts', import.meta.url), { name: 'speech-recogniser' }) as WorkerLike,
    base: new URL(`${import.meta.env.BASE_URL}whisper/`, location.href).href,
    model: () => settings.get().model,
    models,
    onLoading,
  });
}

interface Run {
  engine: Engine;
  state: Utterance;
  t0: number;
  stopped: boolean;
}

export class Transcriber {
  private st: SttState = IDLE;
  private readonly subs = new Set<() => void>();
  private readonly stt: Recogniser | null;
  private readonly speaker: Speaker;
  private run: Run | null = null;
  private txRun: Run | null = null;
  private txStt: Recogniser | null = null;
  private txWant = false;
  /** Raised at each clearing. */
  private cleared = 0;
  private want = '';
  private heard = false;
  private offWatch: (() => void) | null = null;
  private dial: number;
  private retune: ReturnType<typeof setTimeout> | null = null;
  private readonly audio: OnAudio;
  private closed = false;
  private asking = false;

  constructor(
    rx: number,
    private readonly env: TranscriberEnv,
    private readonly make: ((onLoading: (p: SttState['loading']) => void) => Recogniser) | null = wasmSupported() ? recogniser : null,
  ) {
    this.audio = planesOf(rx);
    this.dial = env.dialHz();
    this.speaker = new Speaker(
      () => ({ voice: settings.get().voice, rate: settings.get().rate, lang: this.st.lang }),
      (speaking) => {
        this.set({ speaking });
        env.duck(speaking && settings.get().duck);
      },
    );
    this.stt = make ? make((loading) => this.set({ loading })) : null;
    if (this.stt) void this.ask(this.stt);
  }

  readonly get = (): SttState => this.st;
  readonly subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => void this.subs.delete(fn);
  };

  private set(p: Partial<SttState>): void {
    if (this.closed) return;
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }

  /** What it can recognise: asked first, and waited for before starting, so it starts once, in the right one. */
  private async ask(stt: Recogniser): Promise<void> {
    if (this.asking) return;
    this.asking = true;
    try {
      const languages = await stt.languages();
      if (this.closed) return;
      this.set({ languages, lang: closestLanguage(languages, this.want, locale()) ?? '' });
      if (this.st.on) this.launch();
    } catch (e) {
      if (!this.closed && this.st.on) this.fail(describeError('start-failed', (e as Error)?.message || String(e)));
    } finally {
      this.asking = false;
    }
  }

  /** The language asked for ('' the nearest to the browser's): changing it starts the recogniser again. */
  setLang(want: string): void {
    this.want = want;
    if (!this.st.languages) return;
    const lang = closestLanguage(this.st.languages, want, locale()) ?? '';
    if (lang === this.st.lang) return;
    this.set({ lang });
    if (this.st.on) this.launch();
  }

  start(): void {
    if (this.st.on) return;
    this.set({ on: true, status: 'starting', failure: null, note: null, silent: false });
    if (!this.stt) return this.fail(describeError('unsupported'));
    this.watch();
    if (this.st.languages) this.launch();
    // (asked already, and no answer: a page that couldn't reach the server then may now)
    else void this.ask(this.stt);
  }

  stop(): void {
    if (!this.st.on) return;
    this.halt();
    this.offWatch?.();
    this.offWatch = null;
    if (this.retune) clearTimeout(this.retune);
    this.retune = null;
    this.speaker.stop();
    // (a warning about the run that ended goes with it; why it ended stays, and so does the transcript)
    this.set({ on: false, status: 'idle', note: null, silent: false, lastAt: null, transcript: settleLive(this.st.transcript) });
  }

  private halt(): void {
    this.haltTx();
    const r = this.run;
    this.run = null;
    if (!r) return;
    r.stopped = true;
    r.engine.stop();
  }

  private haltTx(): void {
    const r = this.txRun;
    this.txRun = null;
    if (!r) return;
    r.stopped = true;
    r.engine.stop();
    this.set({ tx: false });
  }

  /** The operator's transmissions written down too (asked for, and this is the receiver they're made on). */
  setTx(on: boolean): void {
    if (on === this.txWant) return;
    this.txWant = on;
    if (on) return this.launchTx();
    this.haltTx();
    this.txStt?.close();
    this.txStt = null;
    const { liveTx } = this.st.transcript;
    this.set({ txFailure: null, ...(liveTx ? { transcript: { ...settleLive({ ...this.st.transcript, live: null }), live: this.st.transcript.live } } : {}) });
  }

  /** The recogniser of the transmissions: once the receiver's is running (the model is on the server by then). Its
   * troubles don't end the receiver's. */
  private launchTx(): void {
    if (!this.txWant || this.txRun || !this.run || this.st.status !== 'running' || !this.make) return;
    this.txStt ??= this.make(() => {});
    const lang = this.st.lang;
    const run: Run = { engine: new Engine({ stt: this.txStt, onAudio: txVoice(() => this.env.keyed() && VOICE_MODES.includes(this.env.mode())) }), state: LOCAL_EMPTY, t0: Date.now(), stopped: false };
    this.txRun = run;
    this.set({ tx: true, txFailure: null });
    let failed: Trouble | null = null;
    void run.engine.start(lang, {
      onResult: (r) => {
        if (run.stopped) return;
        const { state, segments } = foldResult(run.state, r, (Date.now() - run.t0) / 1000, { lang });
        run.state = state;
        const { state: transcript } = applySegments(this.st.transcript, segments, run.t0, Date.now(), true);
        this.set({ transcript });
      },
      onError: (e) => {
        if (run.stopped) return;
        if (e.fatal) failed = e;
        else this.set({ txFailure: e.message });
      },
      onEnd: () => {
        if (run.stopped) return;
        run.stopped = true;
        if (this.txRun === run) this.txRun = null;
        this.set({ tx: false, txFailure: (failed ?? describeError('ended')).message });
      },
    });
  }

  private fail(e: Trouble): void {
    this.set({ failure: e.message });
    this.stop();
    this.env.ended(e.message);
  }

  /** A session of the recogniser, in the language now (in place of any running). */
  private launch(): void {
    this.halt();
    if (!this.st.lang) return this.fail(describeError('no-languages'));
    const lang = this.st.lang;
    const run = { engine: new Engine({ stt: this.stt!, onAudio: this.audio }), state: LOCAL_EMPTY, t0: Date.now(), stopped: false };
    this.run = run;
    this.heard = false;
    this.set({ status: 'starting', note: null, startedAt: this.st.startedAt ?? run.t0 });
    let failed: Trouble | null = null;
    void run.engine
      .start(lang, {
        onResult: (r) => {
          if (run.stopped) return;
          this.heard = true;
          const { state, segments } = foldResult(run.state, r, (Date.now() - run.t0) / 1000, { lang });
          run.state = state;
          this.running();
          this.deliver(segments, run.t0);
        },
        onError: (e) => {
          if (run.stopped) return;
          if (e.fatal) failed = e;
          else this.set({ note: e.message });
        },
        onEnd: () => {
          if (run.stopped) return;
          run.stopped = true;
          if (this.run === run) this.run = null;
          this.fail(failed ?? describeError('ended'));
        },
      })
      .then(() => {
        if (!run.stopped) this.running();
      });
  }

  private running(): void {
    if (this.st.status === 'running') return;
    this.set({ status: 'running' });
    this.launchTx();
  }

  private readonly settledSubs = new Set<(lines: readonly Line[]) => void>();
  /** Told each line as it settles (what was heard; not the operator's own). */
  onSettled(fn: (lines: readonly Line[]) => void): () => void {
    this.settledSubs.add(fn);
    return () => void this.settledSubs.delete(fn);
  }

  private deliver(segments: Segment[], t0: number): void {
    const { state, settled } = applySegments(this.st.transcript, segments, t0);
    if (settled.length) for (const f of [...this.settledSubs]) f(settled);
    // (only what has settled is read out: the live line is rewritten as it's heard)
    if (settings.get().speak) for (const s of settled) this.speaker.speak(s.text);
    this.set({ transcript: state, lastAt: Date.now() });
  }

  private watch(): void {
    let wd = WATCHDOG_EMPTY;
    let last = -Infinity;
    this.heard = false;
    this.offWatch = this.audio((planes, frames) => {
      const now = performance.now();
      if (now - last < WATCHDOG_SAMPLE_MS) return;
      last = now;
      // (not while the model is still on its way: nothing is listening yet)
      const armed = this.st.status === 'running' && VOICE_MODES.includes(this.env.mode());
      wd = watchdogStep(wd, { levelDb: planesLevelDb(planes, frames), now, heard: this.heard, armed });
      this.heard = false;
      if (wd.warn !== this.st.silent) this.set({ silent: wd.warn });
    });
  }

  /** The receiver's dial moved: another station, so the transcript starts afresh once it has settled. */
  tuned(hz: number): void {
    if (hz === this.dial) return;
    this.dial = hz;
    if (this.retune) clearTimeout(this.retune);
    this.retune = null;
    if (!this.st.on) return;
    this.retune = setTimeout(() => {
      this.retune = null;
      this.clear(true);
    }, RETUNE_SETTLE_MS);
  }

  /** The transcript emptied; after a retune, what the recogniser was hearing dropped too. */
  clear(retuned = false): void {
    this.cleared += 1;
    this.speaker.stop();
    if (this.run) {
      this.run.state = LOCAL_EMPTY;
      if (retuned) this.run.engine.reset();
    }
    if (this.txRun) {
      this.txRun.state = LOCAL_EMPTY;
      if (retuned) this.txRun.engine.reset();
    }
    this.set({ saved: null, transcript: EMPTY, startedAt: this.st.on ? Date.now() : null });
  }

  /** Reading aloud switched off: what's being said stops. */
  hush(): void {
    this.speaker.stop();
  }

  /** Kept on the server (under the one it was kept as before, as it goes on). */
  async save(about: { call: string; radio: string; freq_hz: number; mode: string }): Promise<void> {
    const n = this.cleared;
    const { done } = this.st.transcript;
    const lines = allSegments(this.st.transcript);
    const id = await saved.save({ ...about, lang: this.st.lang, lines }, this.st.saved?.id ?? null);
    // (cleared while it was being kept: what's here now is another)
    if (n === this.cleared) this.set({ saved: { id, lines: done.length } });
  }

  /** Whether there's anything in the transcript. */
  any(): boolean {
    return allSegments(this.st.transcript).length > 0;
  }

  close(): void {
    this.stop();
    this.env.duck(false);
    this.closed = true;
    this.subs.clear();
    this.stt?.close();
    this.txStt?.close();
  }
}
