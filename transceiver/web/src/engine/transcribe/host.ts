// What drives the recogniser, ported from the receiver project's speech-to-text (its engines/host.js): its session started and fed
// the receiver's audio, its errors sorted into those that end it, those to say, and those to keep quiet about, and a
// session that ends unasked started again, on the bounded plan of local.ts.

import { describeError, restartPlan, type Trouble } from './local';
import { Pcm16Batcher } from './pcm';
import type { Stt, SttError } from './wasm';

/** A receiver's audio, as planes, until the returned stop. */
export type OnAudio = (fn: (planes: Float32Array[], frames: number, rate: number) => void) => () => void;

export interface EngineEvents {
  onResult: (r: { text: string; final: boolean }) => void;
  onError: (e: Trouble) => void;
  /** It ended: after stop(), or after a fatal error. */
  onEnd: () => void;
}

export class Engine {
  private opts: EngineEvents | null = null;
  private running = false;
  /** Raised at each start of the recogniser: what comes from an older one is ignored. */
  private session = 0;
  /** It's ready for audio. */
  private live = false;
  private strikes = 0;
  private startedAt = 0;
  // How the session in progress is going, for restartPlan.
  private sessionError = '';
  private settled = false;
  private timer: unknown = null;
  private offAudio: (() => void) | null = null;
  private lang = '';
  private readonly batcher: Pcm16Batcher;

  constructor(
    private readonly d: {
      stt: Stt;
      onAudio: OnAudio;
      setTimer?: (fn: () => void, ms: number) => unknown;
      clearTimer?: (id: never) => void;
      now?: () => number;
    },
  ) {
    this.batcher = new Pcm16Batcher({
      onChunk: (pcm) => {
        if (this.live && this.running) this.d.stt.push(pcm);
      },
    });
  }

  private now(): number {
    return (this.d.now ?? Date.now)();
  }

  private teardown(): void {
    this.running = false;
    this.live = false;
    this.session += 1;
    if (this.timer !== null) (this.d.clearTimer ?? ((id) => clearTimeout(id)))(this.timer as never);
    this.timer = null;
    this.offAudio?.();
    this.offAudio = null;
    this.batcher.reset();
    this.d.stt.stop();
  }

  private finish(error: Trouble | null): void {
    if (!this.running) return;
    const o = this.opts!;
    this.teardown();
    this.opts = null;
    if (error) o.onError(error);
    o.onEnd();
  }

  private failed(id: number, e: SttError): void {
    if (id !== this.session || !this.running) return;
    const d = describeError(e.code, e.message);
    // (its own word on whether it's the end wins; the table decides only where it didn't say)
    const fatal = e.fatal === true || (e.fatal === undefined && !e.retryable && d.fatal);
    if (fatal) {
      this.finish({ ...d, fatal: true, retryable: false });
      return;
    }
    // (quiet, but remembered: if the session ends on it, it counts)
    if (e.retryable || d.retryable) {
      this.sessionError = String(e.code || 'error');
      return;
    }
    this.opts!.onError({ ...d, fatal: false });
  }

  private ended(id: number): void {
    if (id !== this.session || !this.running) return;
    this.live = false;
    const plan = restartPlan(this.strikes, this.now() - this.startedAt, { error: this.sessionError, settled: this.settled });
    this.strikes = plan.strikes;
    if (plan.giveUp) {
      this.finish(describeError('keeps-stopping'));
      return;
    }
    this.timer = (this.d.setTimer ?? setTimeout)(() => {
      this.timer = null;
      void this.launch(false);
    }, plan.delayMs);
  }

  private async launch(first: boolean): Promise<void> {
    if (!this.running) return;
    this.session += 1;
    const id = this.session;
    this.startedAt = this.now();
    this.sessionError = '';
    this.settled = false;
    this.batcher.reset();
    try {
      await this.d.stt.start({
        lang: this.lang,
        onResult: (r) => {
          if (id !== this.session || !this.running) return;
          // (a settled line clears the count, an interim doesn't)
          if (r.final && r.text.trim()) this.settled = true;
          this.opts!.onResult(r);
        },
        onError: (e) => this.failed(id, e),
        onEnd: () => this.ended(id),
      });
    } catch (e) {
      if (id !== this.session || !this.running) return;
      if (first) {
        this.finish(describeError('start-failed', (e as Error)?.message || String(e)));
        return;
      }
      // (a restart that wouldn't start counts as one that died at once)
      this.ended(id);
      return;
    }
    // (stopped while it was starting: teardown's stop() has already called it off, wasm.ts)
    if (id !== this.session || !this.running) return;
    this.live = true;
  }

  async start(lang: string, opts: EngineEvents): Promise<void> {
    if (this.running) return;
    this.opts = opts;
    this.running = true;
    this.strikes = 0;
    this.lang = lang;
    this.offAudio = this.d.onAudio((planes, frames, rate) => this.batcher.push(planes, frames, rate));
    await this.launch(true);
  }

  /** The utterance in progress forgotten (a retune). */
  reset(): void {
    if (!this.running) return;
    this.batcher.reset();
    this.d.stt.reset();
  }

  stop(): void {
    this.finish(null);
  }
}
