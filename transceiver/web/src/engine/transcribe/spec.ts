// A receiver's transcription, as kept with it (engine/kept.ts): whether it's running, the language spoken there, and
// its window. Apart from the receiver's decoder (decoders/spec.ts): a receiver can have both.

import { cleanWin, type WinGeom } from '../panes';

export interface SttSpec {
  /** Transcribing (it goes on with its window closed). */
  on: boolean;
  /** The language spoken, as Whisper names it ("en"); '' for the nearest to the browser's. */
  lang: string;
  win?: WinGeom;
  shown?: boolean;
}

export const cleanLang = (v: unknown): string => (typeof v === 'string' && /^[a-z]{2,3}$/.test(v) ? v : '');

export function clean(v: unknown): SttSpec | null {
  const s = v as Partial<SttSpec> | null;
  if (!s || typeof s !== 'object' || typeof s.on !== 'boolean') return null;
  const win = cleanWin(s.win);
  return { on: s.on, lang: cleanLang(s.lang), ...(win ? { win } : {}), ...(s.shown === true ? { shown: true } : {}) };
}
