// Settled lines read aloud, ported from the receiver project's speech-to-text (its useSpeech.js): the browser's synthesiser, given
// whole sentences (speech.ts), whatever queued up while it spoke as one utterance: it leaves a gap between utterances.

import { autoVoice, bufferSpeech } from './speech';

export const supported = (): boolean => typeof window !== 'undefined' && 'speechSynthesis' in window;

export function voices(): SpeechSynthesisVoice[] {
  try {
    return supported() ? window.speechSynthesis.getVoices() : [];
  } catch {
    return [];
  }
}
/** The voices arrive after the page does. */
export function onVoices(fn: () => void): () => void {
  if (!supported()) return () => {};
  window.speechSynthesis.addEventListener('voiceschanged', fn);
  return () => window.speechSynthesis.removeEventListener('voiceschanged', fn);
}

export class Speaker {
  private buffer = '';
  private queue: string[] = [];
  private busy = false;
  /** Held while it's spoken: let go of, Chrome cuts it short. */
  private utterance: SpeechSynthesisUtterance | null = null;

  constructor(
    private readonly cfg: () => { voice: string; rate: number; lang: string },
    private readonly onSpeaking: (on: boolean) => void,
  ) {}

  speak(text: string): void {
    if (!supported() || !text) return;
    const { buffer, sentences } = bufferSpeech(this.buffer, text);
    this.buffer = buffer;
    if (!sentences.length) return;
    this.queue.push(...sentences);
    this.drain();
  }

  private drain(): void {
    if (this.busy || !this.queue.length) return;
    this.busy = true;
    this.onSpeaking(true);
    const u = new SpeechSynthesisUtterance(this.queue.join(' '));
    this.queue = [];
    const { voice, rate, lang } = this.cfg();
    u.rate = rate;
    if (lang) u.lang = lang;
    const list = voices();
    const v = (voice && list.find((x) => x.name === voice)) || autoVoice(list, lang);
    if (v) u.voice = v;
    const finish = () => {
      // (one stopped: what came after it isn't its to end)
      if (this.utterance !== u) return;
      this.busy = false;
      this.utterance = null;
      if (this.queue.length) this.drain();
      else this.onSpeaking(false);
    };
    u.onend = finish;
    u.onerror = finish;
    this.utterance = u;
    try {
      window.speechSynthesis.speak(u);
    } catch {
      finish();
    }
  }

  stop(): void {
    this.buffer = '';
    this.queue = [];
    const was = this.busy;
    this.busy = false;
    this.utterance = null;
    if (!was) return;
    this.onSpeaking(false);
    try {
      window.speechSynthesis.cancel();
    } catch {
      // (nothing to cancel)
    }
  }
}
