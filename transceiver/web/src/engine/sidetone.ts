// The CW sidetone: a tone gated by the key (5 ms raised edges, so it doesn't click), made in the browser so it
// follows the key at once; text plays through the same keyer timing as the server's (PARIS: a dit is 1.2 / wpm s).

import { sinkTo } from './devices';

const CODES: Record<string, string> = {
  A: '.-', B: '-...', C: '-.-.', D: '-..', E: '.', F: '..-.', G: '--.', H: '....', I: '..', J: '.---', K: '-.-',
  L: '.-..', M: '--', N: '-.', O: '---', P: '.--.', Q: '--.-', R: '.-.', S: '...', T: '-', U: '..-', V: '...-',
  W: '.--', X: '-..-', Y: '-.--', Z: '--..', '0': '-----', '1': '.----', '2': '..---', '3': '...--', '4': '....-',
  '5': '.....', '6': '-....', '7': '--...', '8': '---..', '9': '----.', '.': '.-.-.-', ',': '--..--', '?': '..--..',
  '/': '-..-.', '=': '-...-', '+': '.-.-.', '-': '-....-', '(': '-.--.', ')': '-.--.-', "'": '.----.', '!': '-.-.--',
  ':': '---...', ';': '-.-.-.', '"': '.-..-.', '@': '.--.-.', '&': '.-...',
};

/** Key runs for text, in dits: [down, length] pairs, as the server's keyer (`engine::cw`). */
export function runs(text: string): [boolean, number][] {
  const out: [boolean, number][] = [];
  const t = [...text.toUpperCase()];
  for (let i = 0; i < t.length; i++) {
    const c = t[i]!;
    if (c === ' ' || c === '\n') {
      out.push([false, 4]);
      continue;
    }
    let letters = [c];
    if (c === '<') {
      const e = t.indexOf('>', i);
      letters = e > i ? t.slice(i + 1, e) : [];
      i = e > i ? e : i;
    }
    const els = letters.flatMap((l) => [...(CODES[l!] ?? '')]);
    if (!els.length) continue;
    for (const e of els) out.push([true, e === '-' ? 3 : 1], [false, 1]);
    out[out.length - 1]![1] = 3;
  }
  return out;
}

export class Sidetone {
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  private osc: OscillatorNode | null = null;
  private textEnd = 0;
  pitch = 600;
  volume = 0.3;

  private sink = '';
  /** The output device ('' the default), as the receivers'. */
  async setSink(id: string): Promise<void> {
    this.sink = id;
    await sinkTo(this.ctx, id);
  }

  private ensure(): { ctx: AudioContext; g: GainNode } {
    if (!this.ctx) {
      this.ctx = new AudioContext();
      this.gain = this.ctx.createGain();
      this.gain.gain.value = 0;
      this.gain.connect(this.ctx.destination);
      this.osc = this.ctx.createOscillator();
      this.osc.frequency.value = this.pitch;
      this.osc.connect(this.gain);
      this.osc.start();
      if (this.sink) void sinkTo(this.ctx, this.sink).catch(() => undefined);
    }
    void this.ctx.resume();
    this.osc!.frequency.value = this.pitch;
    return { ctx: this.ctx, g: this.gain! };
  }

  private edge(g: GainNode, at: number, down: boolean): void {
    g.gain.setTargetAtTime(down ? this.volume : 0, at, 0.0015);
  }

  /** The straight key, now. */
  key(down: boolean): void {
    if (this.volume <= 0) return;
    const { ctx, g } = this.ensure();
    const t = Math.max(ctx.currentTime, this.textEnd);
    g.gain.cancelScheduledValues(t);
    this.edge(g, t, down);
  }

  /** A key edge at `atMs` on performance.now()'s clock (the paddle keyer's: now, or ahead). */
  keyAt(down: boolean, atMs: number): void {
    if (this.volume <= 0) return;
    const { ctx, g } = this.ensure();
    const t = ctx.currentTime + Math.max(0, (atMs - performance.now()) / 1000);
    g.gain.cancelScheduledValues(t);
    this.edge(g, t, down);
  }

  /** Text at `wpm`, after whatever text is still playing. */
  text(text: string, wpm: number): void {
    if (this.volume <= 0) return;
    const { ctx, g } = this.ensure();
    const dit = 1.2 / wpm;
    let t = Math.max(ctx.currentTime + 0.02, this.textEnd);
    for (const [down, n] of runs(text)) {
      this.edge(g, t, down);
      t += n * dit;
    }
    this.edge(g, t, false);
    this.textEnd = t;
  }

  /** Silence now, dropping queued text. */
  stop(): void {
    if (!this.ctx || !this.gain) return;
    this.gain.gain.cancelScheduledValues(0);
    this.gain.gain.setTargetAtTime(0, this.ctx.currentTime, 0.0015);
    this.textEnd = 0;
  }

  close(): void {
    void this.ctx?.close();
    this.ctx = null;
  }
}
